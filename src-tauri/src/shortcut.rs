// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A global shortcut (Ctrl+Alt+B unless the user picks another) that opens
//! the tray card from anywhere, and closes it again.

use std::str::FromStr;
use std::sync::Arc;

use tauri::plugin::TauriPlugin;
use tauri::{AppHandle, Manager, PhysicalPosition, State, Wry};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

use crate::tray::{hide_tray_card, show_tray_card, TRAY_CARD_LABEL, TRAY_ID};
use crate::{devices, LockExt, Shared};

pub(crate) const DEFAULT_SHORTCUT: &str = "Ctrl+Alt+B";

pub(crate) fn plugin() -> TauriPlugin<Wry> {
    tauri_plugin_global_shortcut::Builder::new()
        .with_handler(|app, _shortcut, event| {
            if event.state == ShortcutState::Pressed {
                toggle_card(app);
            }
        })
        .build()
}

fn toggle_card(app: &AppHandle) {
    let open = app
        .get_webview_window(TRAY_CARD_LABEL)
        .is_some_and(|card| card.is_visible().unwrap_or(false));
    if open {
        hide_tray_card(app);
    } else {
        show_tray_card(app, anchor(app));
    }
}

/// Where the card should rise from: the tray icon, as a click on it would,
/// or the corner of the main screen when the shell does not say where it is.
fn anchor(app: &AppHandle) -> PhysicalPosition<f64> {
    let monitor = app.primary_monitor().ok().flatten();
    let scale = monitor.as_ref().map_or(1.0, |m| m.scale_factor());
    if let Some(rect) = app.tray_by_id(TRAY_ID).and_then(|tray| tray.rect().ok().flatten()) {
        let at = rect.position.to_physical::<f64>(scale);
        let size = rect.size.to_physical::<f64>(scale);
        return PhysicalPosition::new(at.x + size.width / 2.0, at.y);
    }
    match monitor {
        Some(m) => PhysicalPosition::new(
            f64::from(m.position().x) + f64::from(m.size().width) - 120.0 * scale,
            f64::from(m.position().y) + f64::from(m.size().height) - 48.0 * scale,
        ),
        None => PhysicalPosition::new(0.0, 0.0),
    }
}

/// The shortcut a setting names, `None` for "off", or why it cannot be one.
/// A key with no modifier would fire on every press of it, in every app.
pub(crate) fn parse(text: &str) -> Result<Option<Shortcut>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let shortcut = Shortcut::from_str(text).map_err(|err| err.to_string())?;
    if shortcut.mods.is_empty() {
        return Err("A shortcut needs Ctrl, Alt, Shift or Win with the key.".into());
    }
    Ok(Some(shortcut))
}

/// Put `text` in place of the current shortcut. If Windows will not take it
/// (another app holds it), the previous one is registered again and the
/// reason comes back, so a failed change never leaves no shortcut at all.
pub(crate) fn apply(app: &AppHandle, shared: &Shared, text: &str) -> Result<(), String> {
    let next = parse(text)?;
    let shortcuts = app.global_shortcut();
    let previous = *shared.shortcut.locked();
    if next == previous {
        return Ok(());
    }
    if let Some(old) = previous {
        let _ = shortcuts.unregister(old);
    }
    if let Some(new) = next {
        if let Err(err) = shortcuts.register(new) {
            if let Some(old) = previous {
                let _ = shortcuts.register(old);
            }
            return Err(format!("{text}: {err}"));
        }
    }
    *shared.shortcut.locked() = next;
    Ok(())
}

/// The shortcut stored in settings, registered at launch.
pub(crate) fn apply_stored(app: &AppHandle, shared: &Shared, stored: Option<&str>) {
    let text = stored.unwrap_or(DEFAULT_SHORTCUT);
    if let Err(err) = apply(app, shared, text) {
        devices::diagnostics::emit_line(&format!("[shortcut] not registered: {err}"));
    }
}

/// Settings → General: a new shortcut, or "" to turn it off.
#[tauri::command]
pub(crate) fn set_global_shortcut(app: AppHandle, state: State<'_, Arc<Shared>>, shortcut: String) -> Result<(), String> {
    apply(&app, &state, &shortcut)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_need_a_modifier_and_a_real_key() {
        assert!(parse(DEFAULT_SHORTCUT).unwrap().is_some());
        assert!(parse("Shift+F9").unwrap().is_some());
        assert_eq!(parse("  ").unwrap(), None, "empty turns it off");
        assert!(parse("B").is_err(), "a bare key would fire everywhere");
        assert!(parse("Ctrl+Alt+NotAKey").is_err());
    }
}
