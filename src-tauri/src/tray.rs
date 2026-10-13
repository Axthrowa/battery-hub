// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The tray icon, its tooltip and right-click card, and the main window's
//! close-to-tray life cycle.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager, PhysicalPosition, WebviewUrl, WebviewWindowBuilder, Window};

use crate::devices::{DeviceReading, DeviceSnapshot};
use crate::{tray_battery, LockExt, Shared};

/// Window creation itself emits resize events; only resizes while ready count as minimize.
pub(crate) static WINDOW_READY: AtomicBool = AtomicBool::new(false);

pub(crate) const TRAY_ID: &str = "battery-hub-tray";

fn tooltip_for(snapshot: Option<&DeviceSnapshot>, locale: &str) -> String {
    let Some(snap) = snapshot else {
        return "Battery Hub".to_string();
    };
    let lang = crate::i18n::Lang::of(locale);
    if snap.online.is_empty() {
        return lang.tooltip_offline().to_string();
    }
    let lines = snap
        .online
        .iter()
        .map(DeviceReading::tray_line)
        .collect::<Vec<_>>()
        .join(" | ");
    let tip = match tray_battery::lowest_percent(snap) {
        Some(lowest) => format!("{} | {lines}", lang.tooltip_lowest(lowest)),
        None => lines,
    };
    // Windows notification-area tooltips are short. Keep the update valid even
    // with many long product names; the tray menu keeps per-device entries.
    if tip.chars().count() > 110 {
        format!("{}…", tip.chars().take(109).collect::<String>())
    } else {
        tip
    }
}

/// Everything the tray icon is drawn from: a change in any of it redraws.
/// The warning levels colour it and the shell's icon size shapes it, so a
/// new level in Statistics or a new display scale shows without a new reading.
fn tray_fingerprint(snapshot: &DeviceSnapshot) -> String {
    let devices = snapshot
        .devices
        .iter()
        .map(|d| format!("{}:{}:{:?}:{}:{:?}", d.product, d.ok, d.percent, d.charging, d.low_threshold))
        .collect::<Vec<_>>()
        .join(";");
    format!("{}|{devices}", tray_battery::shell_icon_size())
}

pub(crate) const TRAY_CARD_LABEL: &str = "tray-card";
/// Logical pixels; the click that opens the card arrives in physical ones.
const TRAY_CARD_WIDTH: f64 = 360.0;
/// Header, the update line, the two rows of buttons and the padding.
const TRAY_CARD_CHROME: f64 = 196.0;
/// One device row and the gap after it.
const TRAY_CARD_ROW: f64 = 68.0;
const TRAY_CARD_MAX_HEIGHT: f64 = 600.0;

/// Tall enough for every device the card lists, up to a screen-friendly
/// limit past which the list scrolls. A fixed size cut a long list short.
pub(crate) fn tray_card_height(devices: usize) -> f64 {
    (TRAY_CARD_CHROME + TRAY_CARD_ROW * devices.max(1) as f64).min(TRAY_CARD_MAX_HEIGHT)
}

fn listed_devices(app: &AppHandle) -> usize {
    let Some(shared) = app.try_state::<std::sync::Arc<Shared>>() else { return 0 };
    let snapshot = shared.last_snapshot.locked().clone();
    snapshot
        .map(|snapshot| crate::notify::shown(&shared, &snapshot))
        .map(|shown| shown.devices.iter().filter(|device| device.ok || device.present).count())
        .unwrap_or(0)
}
pub(crate) static TRAY_CARD_ARMED: AtomicBool = AtomicBool::new(false);
/// How long a hidden card is kept so a second right-click opens instantly.
const TRAY_CARD_LINGER: Duration = Duration::from_secs(15);

/// Hide the card, then destroy it once it has stayed hidden a while. A hidden
/// webview keeps the whole WebView2 process tree (a few hundred MB) resident,
/// which is exactly what closing the main window avoids.
pub(crate) fn hide_tray_card(app: &AppHandle) {
    TRAY_CARD_ARMED.store(false, Ordering::Release);
    let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) else {
        return;
    };
    let _ = window.hide();
    // Showing the card again bumps the generation and cancels this release.
    let generation = TRAY_CARD_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(TRAY_CARD_LINGER);
        if TRAY_CARD_GENERATION.load(Ordering::Acquire) != generation {
            return;
        }
        if let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) {
            if !window.is_visible().unwrap_or(true) {
                let _ = window.destroy();
            }
        }
    });
}

static TRAY_CARD_GENERATION: AtomicU64 = AtomicU64::new(0);

/// A window raised from the tray is not always given the foreground, and one
/// that never had it is never told it lost it: the card sat on the desktop
/// through every click elsewhere. So while it is up, the card watches for
/// itself — a press outside it, or another window coming forward, puts it away.
#[cfg(windows)]
fn watch_tray_card(app: &AppHandle) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

    let generation = TRAY_CARD_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        let opened_over = unsafe { GetForegroundWindow() }.0 as isize;
        let started = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if TRAY_CARD_GENERATION.load(Ordering::Acquire) != generation {
                return;
            }
            let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) else {
                return;
            };
            if !window.is_visible().unwrap_or(false) {
                return;
            }
            // The press that opened the card must not be what closes it.
            if started.elapsed() < Duration::from_millis(250) {
                continue;
            }
            let card = window.hwnd().map(|hwnd| hwnd.0 as isize).unwrap_or(0);
            let foreground = unsafe { GetForegroundWindow() }.0 as isize;
            let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                .iter()
                .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } as u16 & 0x8000 != 0);
            let outside = pressed && {
                let mut point = POINT::default();
                let frame = window.outer_position().ok().zip(window.outer_size().ok());
                unsafe { GetCursorPos(&mut point) }.is_ok()
                    && frame.is_some_and(|(at, size)| {
                        point.x < at.x
                            || point.y < at.y
                            || point.x >= at.x + size.width as i32
                            || point.y >= at.y + size.height as i32
                    })
            };
            let moved_on = foreground != 0 && foreground != card && foreground != opened_over;
            if outside || moved_on {
                hide_tray_card(&app);
                return;
            }
        }
    });
}

#[cfg(not(windows))]
fn watch_tray_card(_app: &AppHandle) {}

pub(crate) fn show_tray_card(app: &AppHandle, position: PhysicalPosition<f64>) {
    TRAY_CARD_ARMED.store(false, Ordering::Release);
    let monitor = app.monitor_from_point(position.x, position.y).ok().flatten();
    let scale = monitor.as_ref().map(|monitor| monitor.scale_factor()).unwrap_or(1.0);
    // Centred on the icon, but kept on the icon's own screen: an icon near the
    // right edge put half the card past it.
    let (left, top, right, bottom) = monitor
        .as_ref()
        .map(|monitor| {
            let at = monitor.position();
            let size = monitor.size();
            (
                at.x as f64,
                at.y as f64,
                at.x as f64 + size.width as f64,
                at.y as f64 + size.height as f64,
            )
        })
        .unwrap_or((f64::MIN, f64::MIN, f64::MAX, f64::MAX));
    let margin = 8.0 * scale;
    let card_height = tray_card_height(listed_devices(app));
    let width = (TRAY_CARD_WIDTH + 16.0) * scale;
    let height = (card_height + 16.0) * scale;
    let x = (position.x - width / 2.0)
        .min(right - width - margin)
        .max(left + margin) as i32;
    let y = (position.y - height)
        .min(bottom - height - margin)
        .max(top + margin) as i32;
    let place = PhysicalPosition::new(x, y);
    if let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) {
        // Set in physical pixels for this screen: a card first opened on a
        // screen at another scale kept that screen's size and clipped.
        let _ = window.set_size(tauri::PhysicalSize::new(
            (TRAY_CARD_WIDTH * scale).round() as u32,
            (card_height * scale).round() as u32,
        ));
        let _ = window.set_position(place);
        let _ = window.show();
        let _ = window.set_focus();
        watch_tray_card(app);
        return;
    }
    let built = WebviewWindowBuilder::new(
        app,
        TRAY_CARD_LABEL,
        WebviewUrl::App("index.html#tray".into()),
    )
    .title("Battery Hub")
    .inner_size(TRAY_CARD_WIDTH, card_height)
    .position(x as f64 / scale, y as f64 / scale)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .visible(true)
    .focused(true)
    .build();
    if built.is_ok() {
        watch_tray_card(app);
    }
}

pub(crate) fn apply_tray(app: &AppHandle, shared: &Shared) {
    let snapshot = shared
        .last_snapshot
        .locked()
        .clone()
        .map(|snapshot| crate::notify::shown(shared, &snapshot));
    let locale = shared.locale.locked().clone();
    let tip = tooltip_for(snapshot.as_ref(), &locale);
    let fingerprint = snapshot.as_ref().map(tray_fingerprint).unwrap_or_default();

    {
        let mut cached_tip = shared.last_tooltip.locked();
        let mut cached_fp = shared.last_tray_fingerprint.locked();
        if *cached_tip == tip && *cached_fp == fingerprint {
            return;
        }
        cached_tip.clone_from(&tip);
        cached_fp.clone_from(&fingerprint);
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(&tip));
        let charging = snapshot.as_ref().is_some_and(tray_battery::any_charging);
        let size = tray_battery::shell_icon_size();
        if let Some((percent, tone)) = snapshot.as_ref().and_then(tray_battery::tray_tone) {
            let _ = tray.set_icon(Some(tray_battery::icon(percent, tone, charging, size)));
        } else if charging {
            let _ = tray.set_icon(Some(tray_battery::charging_icon(size)));
        } else if let Ok(icon) =
            tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
        {
            let _ = tray.set_icon(Some(icon));
        }
    }
}

/// Whether any webview is around to hear a device update. The tray card
/// outlives the main window, which is destroyed on close; gating on the main
/// window alone left the card showing a sleeping device until the app opened.
pub(crate) fn listener_alive(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some() || app.get_webview_window(TRAY_CARD_LABEL).is_some()
}

/// Close & Recreate: focus existing webview, otherwise rebuild from tauri.conf.json.
pub(crate) fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        WINDOW_READY.store(true, Ordering::Release);
        return;
    }

    let Some(config) = app.config().app.windows.first().cloned() else {
        return;
    };
    let built = WebviewWindowBuilder::from_config(app, &config)
        .and_then(|builder| builder.visible(true).focused(true).build());
    match built {
        Ok(window) => {
            let _ = window.set_focus();
            WINDOW_READY.store(true, Ordering::Release);
        }
        Err(err) => eprintln!("failed to recreate main window: {err}"),
    }
}

/// Destroys WebView2 via `close()` — never `hide()`. Host + poll stay in tray.
pub(crate) fn close_window_to_tray(window: &Window) {
    WINDOW_READY.store(false, Ordering::Release);
    let _ = window.close();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_tray_card_grows_with_its_list_up_to_a_limit() {
        assert_eq!(tray_card_height(0), tray_card_height(1), "room for the empty message");
        assert!(tray_card_height(5) > tray_card_height(4));
        assert_eq!(tray_card_height(50), TRAY_CARD_MAX_HEIGHT, "a long list scrolls");
    }
}
