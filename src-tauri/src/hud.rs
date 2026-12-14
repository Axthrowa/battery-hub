// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The mini HUD: a small always-on-top window with every device's level, to
//! glance at while playing (borderless window games) or working. It can be
//! dragged anywhere and remembers where; its opacity is a setting.

use std::sync::atomic::{AtomicU32, AtomicU8, Ordering};
use std::sync::Mutex;

use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder};

pub(crate) const HUD_LABEL: &str = "hud";
const EVENT_HUD_CONFIG: &str = "hud://config";
const POSITION_KEY: &str = "hudPosition";
const WIDTH: f64 = 210.0;
const START_HEIGHT: f64 = 120.0;
const MARGIN: f64 = 24.0;

/// Opacity in percent, 30–100.
static OPACITY: AtomicU8 = AtomicU8::new(85);
/// The HUD's background, 0xRRGGBB.
pub(crate) const DEFAULT_COLOR: u32 = 0x08_0d_14;
static COLOR: AtomicU32 = AtomicU32::new(DEFAULT_COLOR);
/// Where the HUD was last dragged, not yet written down. A drag fires dozens
/// of moves a second; the spot is saved once, when the HUD or the app closes.
static MOVED_TO: Mutex<Option<PhysicalPosition<i32>>> = Mutex::new(None);

#[derive(Debug, Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct HudConfig {
    pub(crate) enabled: bool,
    pub(crate) opacity: u8,
    /// Background colour, 0xRRGGBB.
    #[serde(default = "default_color")]
    pub(crate) color: u32,
}

fn default_color() -> u32 {
    DEFAULT_COLOR
}

pub(crate) fn clamp_opacity(opacity: u8) -> u8 {
    opacity.clamp(30, 100)
}

/// A saved spot is used only while some screen still contains it.
fn saved_position(app: &AppHandle) -> Option<PhysicalPosition<i32>> {
    let value = crate::store::session_value(app, POSITION_KEY)?;
    let (x, y) = (value.get("x")?.as_i64()? as i32, value.get("y")?.as_i64()? as i32);
    let on_screen = app.available_monitors().ok()?.iter().any(|monitor| {
        let (at, size) = (monitor.position(), monitor.size());
        x >= at.x && y >= at.y && x < at.x + size.width as i32 && y < at.y + size.height as i32
    });
    on_screen.then_some(PhysicalPosition::new(x, y))
}

/// The top-right corner of the primary screen.
fn default_position(app: &AppHandle) -> Option<PhysicalPosition<i32>> {
    let monitor = app.primary_monitor().ok().flatten()?;
    let scale = monitor.scale_factor();
    let (at, size) = (monitor.position(), monitor.size());
    let x = at.x + size.width as i32 - ((WIDTH + MARGIN) * scale) as i32;
    Some(PhysicalPosition::new(x, at.y + (MARGIN * scale) as i32))
}

/// Open or close the HUD to match the setting.
pub(crate) fn apply(app: &AppHandle, config: HudConfig) {
    OPACITY.store(clamp_opacity(config.opacity), Ordering::Relaxed);
    COLOR.store(config.color & 0xff_ff_ff, Ordering::Relaxed);
    let existing = app.get_webview_window(HUD_LABEL);
    match (config.enabled, existing) {
        (true, Some(window)) => {
            let _ = window.emit(EVENT_HUD_CONFIG, current());
        }
        (true, None) => {
            let place = saved_position(app).or_else(|| default_position(app));
            let mut builder = WebviewWindowBuilder::new(app, HUD_LABEL, WebviewUrl::App("index.html#hud".into()))
                .additional_browser_args(&crate::browser_args())
                .title("Battery Hub HUD")
                .inner_size(WIDTH, START_HEIGHT)
                .decorations(false)
                .transparent(true)
                .shadow(false)
                .always_on_top(true)
                .skip_taskbar(true)
                .resizable(false)
                .focused(false)
                .visible(true);
            if let Some(place) = place {
                builder = builder.position(f64::from(place.x), f64::from(place.y));
            }
            match builder.build() {
                Ok(window) => ask_for_little_memory(&window),
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[hud] could not open: {err}")),
            }
        }
        (false, Some(window)) => {
            save_position(app);
            let _ = window.close();
        }
        (false, None) => {}
    }
}

pub(crate) fn current() -> HudConfig {
    HudConfig { enabled: true, opacity: OPACITY.load(Ordering::Relaxed), color: COLOR.load(Ordering::Relaxed) }
}

/// Remember where the HUD was dragged to; `save_position` writes it.
pub(crate) fn moved(position: PhysicalPosition<i32>) {
    *MOVED_TO.lock().unwrap_or_else(|e| e.into_inner()) = Some(position);
}

/// Write down a spot the HUD was dragged to since the last write.
pub(crate) fn save_position(app: &AppHandle) {
    let Some(position) = MOVED_TO.lock().unwrap_or_else(|e| e.into_inner()).take() else { return };
    crate::store::session_set(app, POSITION_KEY, serde_json::json!({ "x": position.x, "y": position.y }));
}

/// Settings → Appearance: the switch and the opacity. Async: on Windows a
/// window built inside a synchronous command deadlocks the app (tauri#4121).
#[tauri::command(async)]
pub(crate) fn set_hud(app: AppHandle, config: HudConfig) {
    apply(&app, config);
}

/// The HUD asks its opacity when it opens.
#[tauri::command]
pub(crate) fn hud_config() -> HudConfig {
    current()
}

/// The HUD stays on screen for hours and only redraws a few rows: WebView2's
/// low memory target lets it drop caches a busy page would keep.
#[cfg(windows)]
pub(crate) fn ask_for_little_memory(window: &tauri::WebviewWindow) {
    use webview2_com::Microsoft::Web::WebView2::Win32::{ICoreWebView2_19, COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW};
    use windows_core_62::Interface;
    let _ = window.with_webview(|webview| {
        // SAFETY: COM calls on the controller wry created, made on its own
        // thread (with_webview runs there); a runtime without the interface
        // (before WebView2 1.0.1774) just keeps its default.
        unsafe {
            let Ok(core) = webview.controller().CoreWebView2() else { return };
            if let Ok(core) = core.cast::<ICoreWebView2_19>() {
                let _ = core.SetMemoryUsageTargetLevel(COREWEBVIEW2_MEMORY_USAGE_TARGET_LEVEL_LOW);
            }
        }
    });
}

#[cfg(not(windows))]
pub(crate) fn ask_for_little_memory(_window: &tauri::WebviewWindow) {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn opacity_stays_readable() {
        assert_eq!(clamp_opacity(0), 30);
        assert_eq!(clamp_opacity(85), 85);
        assert_eq!(clamp_opacity(255), 100);
    }
}
