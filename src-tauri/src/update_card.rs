// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The update card: a small window in the bottom-right corner of the screen
//! that says a new version exists, shows its notes and installs it on a
//! click. It opens from the check at launch, whether or not the dashboard is
//! open, and replaces the toast that used to say the same thing.
//! After an update the same corner shows once what the new version brought.

use std::sync::Arc;
use std::time::Duration;

use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

const LABEL: &str = "update-card";
const NOTES_LABEL: &str = "whats-new";
/// The version that ran last, in the session store.
const VERSION_KEY: &str = "lastVersion";
const WIDTH: f64 = 360.0;
const HEIGHT: f64 = 320.0;
/// Clear of the screen edge and the taskbar, in logical pixels.
const MARGIN: f64 = 16.0;

/// Where the card goes: the bottom-right corner of the primary screen's work
/// area, which leaves the taskbar uncovered.
fn corner(app: &AppHandle) -> Option<PhysicalPosition<i32>> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor();
    let area = monitor.work_area();
    Some(corner_of(
        (area.position.x, area.position.y),
        (area.size.width, area.size.height),
        scale,
    ))
}

fn corner_of(origin: (i32, i32), size: (u32, u32), scale: f64) -> PhysicalPosition<i32> {
    let x = f64::from(origin.0) + f64::from(size.0) - (WIDTH + MARGIN) * scale;
    let y = f64::from(origin.1) + f64::from(size.1) - (HEIGHT + MARGIN) * scale;
    PhysicalPosition::new(x.round() as i32, y.round() as i32)
}

/// Open the card, or bring it forward. False when the window could not be
/// built, so the caller can fall back to a toast.
pub(crate) fn show(app: &AppHandle) -> bool {
    open(app, LABEL, "index.html#update")
}

/// The notes of this version, once after an update. Called at start, before
/// the dashboard can save any settings.
pub(crate) fn greet_after_update(app: &AppHandle) {
    let current = env!("CARGO_PKG_VERSION");
    let seen = crate::store::session_value(app, VERSION_KEY).and_then(|value| value.as_str().map(str::to_string));
    if seen.as_deref() == Some(current) {
        return;
    }
    if !crate::updater::just_updated(seen.as_deref(), crate::store::has_settings(app), current) {
        crate::store::session_set(app, VERSION_KEY, current.into());
        return;
    }
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(Duration::from_secs(3));
        while app.try_state::<Arc<crate::Shared>>().is_some_and(|shared| crate::notify::gaming(&shared)) {
            std::thread::sleep(Duration::from_secs(60));
        }
        let page = format!("index.html#updated={}", seen.unwrap_or_default());
        // Noted only once shown: a quit during a game leaves it for the next start.
        if open(&app, NOTES_LABEL, &page) {
            crate::store::session_set(&app, VERSION_KEY, current.into());
        }
    });
}

fn open(app: &AppHandle, label: &str, page: &str) -> bool {
    if let Some(window) = app.get_webview_window(label) {
        let _ = window.show();
        return true;
    }
    let mut builder = WebviewWindowBuilder::new(app, label, WebviewUrl::App(page.into()))
        .additional_browser_args(&crate::browser_args())
        .title("Battery Hub")
        .inner_size(WIDTH, HEIGHT)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        // Not focused: it must not take the keyboard from a game or a document.
        .focused(false)
        .visible(true);
    if let Some(place) = corner(app) {
        let scale = app
            .primary_monitor()
            .ok()
            .flatten()
            .map_or(1.0, |monitor| monitor.scale_factor());
        builder = builder.position(f64::from(place.x) / scale, f64::from(place.y) / scale);
    }
    match builder.build() {
        Ok(_) => true,
        Err(err) => {
            crate::devices::diagnostics::emit_line(&format!("[update] card could not open: {err}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_card_sits_in_the_bottom_right_corner_of_the_work_area() {
        // 1920x1040 work area above a 40 px taskbar, at 100% and 150%.
        assert_eq!(corner_of((0, 0), (1920, 1040), 1.0), PhysicalPosition::new(1544, 704));
        assert_eq!(corner_of((0, 0), (2880, 1560), 1.5), PhysicalPosition::new(2316, 1056));
        // A second screen to the right keeps its own origin.
        assert_eq!(corner_of((1920, 0), (1920, 1040), 1.0), PhysicalPosition::new(3464, 704));
    }
}
