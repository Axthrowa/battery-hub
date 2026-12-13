// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The tray icon, its tooltip and right-click card, and the main window's
//! close-to-tray life cycle.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

use std::sync::Mutex;

use tauri::tray::{MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager, PhysicalPosition, State, WebviewUrl, WebviewWindowBuilder, Window};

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
const TRAY_CARD_LINGER: Duration = Duration::from_secs(120);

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
        // With the HUD or the dashboard open, WebView2 runs anyway and the
        // card shares its renderer: kept hidden it costs little, and the next
        // right-click opens it at once instead of building a webview again.
        if app.get_webview_window(crate::hud::HUD_LABEL).is_some() || app.get_webview_window("main").is_some() {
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
        // SAFETY: no preconditions.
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
            // SAFETY: no preconditions.
            let foreground = unsafe { GetForegroundWindow() }.0 as isize;
            let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                .iter()
                // SAFETY: no preconditions.
                .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } as u16 & 0x8000 != 0);
            let outside = pressed && {
                let mut point = POINT::default();
                let frame = window.outer_position().ok().zip(window.outer_size().ok());
                // SAFETY: `point` is a valid out-pointer.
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
    .additional_browser_args(&crate::browser_args())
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
    if let Ok(window) = built {
        crate::hud::ask_for_little_memory(&window);
        watch_tray_card(app);
    }
}

/// Clicks on the app icon and on every device icon do the same: right opens
/// the card, left opens the dashboard.
pub(crate) fn on_tray_event(tray: &TrayIcon, event: TrayIconEvent) {
    match event {
        TrayIconEvent::Click {
            button: MouseButton::Right,
            button_state: MouseButtonState::Up,
            position,
            ..
        } => show_tray_card(tray.app_handle(), position),
        TrayIconEvent::DoubleClick { button: MouseButton::Left, .. }
        | TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } => {
            hide_tray_card(tray.app_handle());
            show_main_window(tray.app_handle());
        }
        _ => {}
    }
}

/// Settings → General → Tray icons: "single" (the app icon only, the
/// default), "pinned" (plus one icon per pinned device) or "all".
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct DeviceIcon {
    pub(crate) key: String,
    pub(crate) tooltip: String,
    /// Level, tone and charging; `None` for a device that is not connected
    /// (shown only when "keep disconnected devices" is on).
    pub(crate) level: Option<(u8, tray_battery::Tone, bool)>,
}

/// History keys of the pinned devices, sent by the dashboard.
static PINNED_KEYS: Mutex<Vec<String>> = Mutex::new(Vec::new());
/// The device icons in the tray now: tray id and what they were drawn from.
static DEVICE_ICONS: Mutex<Vec<(String, String)>> = Mutex::new(Vec::new());
const DEVICE_ICON_PREFIX: &str = "battery-hub-device:";
/// Windows hides icons past a handful anyway; more is clutter.
const MAX_DEVICE_ICONS: usize = 8;

pub(crate) fn device_icons(mode: &str, keep_offline: bool, pinned: &[String], snapshot: &DeviceSnapshot) -> Vec<DeviceIcon> {
    if mode != "pinned" && mode != "all" {
        return Vec::new();
    }
    let mut out: Vec<DeviceIcon> = Vec::new();
    for device in &snapshot.devices {
        let key = device
            .history_key
            .clone()
            .unwrap_or_else(|| crate::history::charge_history_key(device, &snapshot.devices));
        if out.iter().any(|icon| icon.key == key) || (mode == "pinned" && !pinned.contains(&key)) {
            continue;
        }
        let online = snapshot
            .online
            .iter()
            .find(|seen| seen.history_key.is_some() && seen.history_key == device.history_key)
            .unwrap_or(device);
        let level = match (online.ok && !online.unverified, online.percent) {
            (true, Some(percent)) => Some((
                percent,
                tray_battery::device_tone(percent, online.low_threshold.unwrap_or(20)),
                online.charging && !online.full,
            )),
            // A reading without a number (asleep, unverified) draws nothing new.
            _ if !keep_offline => continue,
            _ => None,
        };
        let tooltip = match level {
            Some(_) => online.tray_line(),
            None => format!("{}: —", device.display_name()),
        };
        out.push(DeviceIcon { key, tooltip, level });
        if out.len() == MAX_DEVICE_ICONS {
            break;
        }
    }
    out
}

/// The dashboard tells the tray which devices are pinned (by history key).
#[tauri::command]
pub(crate) fn set_tray_devices(app: AppHandle, state: State<'_, std::sync::Arc<Shared>>, keys: Vec<String>) {
    *PINNED_KEYS.locked() = keys.into_iter().filter(|key| key.len() <= 200).take(64).collect();
    let snapshot = state.last_snapshot.locked().clone().map(|snapshot| crate::notify::shown(&state, &snapshot));
    if let Some(snapshot) = snapshot {
        apply_device_icons(&app, &state, &snapshot);
    }
}

fn apply_device_icons(app: &AppHandle, shared: &Shared, snapshot: &DeviceSnapshot) {
    let (mode, keep) = {
        let alerts = shared.alerts.locked();
        (alerts.tray_icons.clone(), alerts.tray_keep_offline)
    };
    let pinned = PINNED_KEYS.locked().clone();
    let size = tray_battery::shell_icon_size();
    let wanted = device_icons(&mode, keep, &pinned, snapshot);
    let mut current = DEVICE_ICONS.locked();
    let mut next = Vec::with_capacity(wanted.len());
    for icon in &wanted {
        let id = format!("{DEVICE_ICON_PREFIX}{}", icon.key);
        let drawn = format!("{}|{:?}|{size}", icon.tooltip, icon.level);
        if current.iter().any(|(was, fp)| *was == id && *fp == drawn) {
            next.push((id, drawn));
            continue;
        }
        let image = match icon.level {
            Some((percent, tone, charging)) => tray_battery::icon(percent, tone, charging, size),
            None => match tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png")) {
                Ok(image) => image,
                Err(_) => continue,
            },
        };
        if let Some(tray) = app.tray_by_id(&id) {
            let _ = tray.set_icon(Some(image));
            let _ = tray.set_tooltip(Some(&icon.tooltip));
        } else if let Err(err) = TrayIconBuilder::with_id(&id)
            .icon(image)
            .tooltip(&icon.tooltip)
            .show_menu_on_left_click(false)
            .on_tray_icon_event(on_tray_event)
            .build(app)
        {
            crate::devices::diagnostics::emit_line(&format!("[tray] device icon failed: {err}"));
            continue;
        }
        next.push((id, drawn));
    }
    for (id, _) in current.iter() {
        if !next.iter().any(|(kept, _)| kept == id) {
            let _ = app.remove_tray_by_id(id);
        }
    }
    *current = next;
}

pub(crate) fn apply_tray(app: &AppHandle, shared: &Shared) {
    let snapshot = shared
        .last_snapshot
        .locked()
        .clone()
        .map(|snapshot| crate::notify::shown(shared, &snapshot));
    if let Some(snapshot) = &snapshot {
        apply_device_icons(app, shared, snapshot);
    }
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

    fn device(model: &str, key: &str, percent: u8) -> DeviceReading {
        let mut d = DeviceReading::ok(crate::devices::Brand::new("Razer"), model, "2.4 GHz", percent, false);
        d.history_key = Some(key.into());
        d
    }

    #[test]
    fn one_icon_per_device_only_when_asked() {
        let mouse = device("Viper", "model:razer:viper", 15);
        let mut headset = device("BlackShark", "model:razer:blackshark", 80);
        let snapshot = DeviceSnapshot {
            devices: vec![mouse.clone(), headset.clone()],
            online: vec![mouse.clone(), headset.clone()],
            updated_at_ms: 1,
            primary: (&mouse).into(),
        };
        assert!(device_icons("single", false, &[], &snapshot).is_empty(), "the default is the app icon alone");
        let all = device_icons("all", false, &[], &snapshot);
        assert_eq!(all.len(), 2);
        assert_eq!(all[0].level.map(|(p, t, _)| (p, t)), Some((15, tray_battery::Tone::Low)), "15 < 20 for a mouse");
        let pinned = device_icons("pinned", false, &["model:razer:blackshark".into()], &snapshot);
        assert_eq!(pinned.iter().map(|i| i.key.as_str()).collect::<Vec<_>>(), ["model:razer:blackshark"]);

        // Disconnected: gone, unless kept (then drawn without a number).
        headset.ok = false;
        headset.percent = None;
        let snapshot = DeviceSnapshot { devices: vec![mouse.clone(), headset], online: vec![mouse.clone()], updated_at_ms: 2, primary: (&mouse).into() };
        assert_eq!(device_icons("all", false, &[], &snapshot).len(), 1);
        let kept = device_icons("all", true, &[], &snapshot);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[1].level, None, "no made-up level for a device that is away");
    }

    #[test]
    fn the_tray_card_grows_with_its_list_up_to_a_limit() {
        assert_eq!(tray_card_height(0), tray_card_height(1), "room for the empty message");
        assert!(tray_card_height(5) > tray_card_height(4));
        assert_eq!(tray_card_height(50), TRAY_CARD_MAX_HEIGHT, "a long list scrolls");
    }
}
