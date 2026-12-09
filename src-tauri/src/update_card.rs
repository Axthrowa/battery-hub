// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The update card: a small window in the bottom-right corner of the screen
//! that says a new version exists, shows its notes and installs it on a
//! click. It opens from the check at launch, whether or not the dashboard is
//! open, and replaces the toast that used to say the same thing.

use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub(crate) const LABEL: &str = "update-card";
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
    if let Some(window) = app.get_webview_window(LABEL) {
        let _ = window.show();
        return true;
    }
    let mut builder = WebviewWindowBuilder::new(app, LABEL, WebviewUrl::App("index.html#update".into()))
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
