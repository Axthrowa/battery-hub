// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The settings and session stores, and the narrow door the WebView gets to them.

use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{AppHandle, Manager};
use tauri_plugin_store::StoreExt;

use crate::poll::MIN_POLL_SECONDS;
use crate::{devices, now_ms, updater, LockExt, Shared};

const SETTINGS_STORE_FILE: &str = "settings.json";
const SETTINGS_KEY: &str = "settings";
const SESSION_STORE_FILE: &str = "session.json";
const SESSION_KEY: &str = "lastSession";
/// Only these four user-facing stores may cross the WebView/Rust boundary.
/// Session state is written by Rust alone.
const LOGOS_STORE_FILE: &str = "logos.json";
const CARD_IMAGES_STORE_FILE: &str = "card-images.json";
const BACKGROUNDS_STORE_FILE: &str = "backgrounds.json";
const APP_STORE_MAX_BYTES: usize = 16 * 1024 * 1024;

fn allowed_app_store(file: &str, key: &str) -> bool {
    matches!(
        (file, key),
        (SETTINGS_STORE_FILE, SETTINGS_KEY)
            | (LOGOS_STORE_FILE, "logos")
            | (CARD_IMAGES_STORE_FILE, "cardImages")
            | (BACKGROUNDS_STORE_FILE, "backgrounds")
    )
}

#[tauri::command]
pub(crate) fn app_store_get(
    app: AppHandle,
    file: String,
    key: String,
) -> Result<Option<serde_json::Value>, String> {
    if !allowed_app_store(&file, &key) {
        return Err("Store access denied".into());
    }
    let store = app.store(file).map_err(|err| err.to_string())?;
    Ok(store.get(&key))
}

#[tauri::command]
pub(crate) fn app_store_set(
    app: AppHandle,
    file: String,
    key: String,
    value: serde_json::Value,
) -> Result<(), String> {
    if !allowed_app_store(&file, &key) {
        return Err("Store access denied".into());
    }
    if serde_json::to_vec(&value)
        .map_err(|err| err.to_string())?
        .len()
        > APP_STORE_MAX_BYTES
    {
        return Err("Store value exceeds the 16 MB limit".into());
    }
    let store = app.store(&file).map_err(|err| err.to_string())?;
    store.set(&key, value);
    store.save().map_err(|err| err.to_string())?;
    crate::hud::store_changed(&app, &file);
    Ok(())
}

/// One value from the session store, which only Rust writes.
pub(crate) fn session_value(app: &AppHandle, key: &str) -> Option<serde_json::Value> {
    app.store(SESSION_STORE_FILE).ok()?.get(key).filter(|value| !value.is_null())
}

pub(crate) fn session_set(app: &AppHandle, key: &str, value: serde_json::Value) {
    store_write(app, key, value);
}

fn store_write(app: &AppHandle, key: &str, value: serde_json::Value) {
    match app.store(SESSION_STORE_FILE) {
        Ok(store) => {
            store.set(key, value);
            if let Err(err) = store.save() {
                eprintln!("session store save failed: {err}");
            }
        }
        Err(err) => eprintln!("session store unavailable: {err}"),
    }
}

/// One string from the stored settings, as the WebView last saved them.
pub(crate) fn stored_setting(app: &AppHandle, key: &str) -> Option<String> {
    app.store(SETTINGS_STORE_FILE)
        .ok()?
        .get(SETTINGS_KEY)?
        .get(key)?
        .as_str()
        .map(str::to_string)
}

/// One switch from the stored settings, `default` while the WebView has not
/// saved it.
pub(crate) fn stored_flag(app: &AppHandle, key: &str, default: bool) -> bool {
    app.store(SETTINGS_STORE_FILE)
        .ok()
        .and_then(|store| store.get(SETTINGS_KEY))
        .and_then(|settings| settings.get(key).and_then(|value| value.as_bool()))
        .unwrap_or(default)
}

/// The mini HUD as stored: off unless switched on.
pub(crate) fn stored_hud_config(app: &AppHandle) -> crate::hud::HudConfig {
    let value = app.store(SETTINGS_STORE_FILE).ok().and_then(|s| s.get(SETTINGS_KEY));
    crate::hud::HudConfig {
        enabled: value.as_ref().and_then(|v| v.get("hudEnabled")).and_then(|v| v.as_bool()).unwrap_or(false),
        opacity: value
            .as_ref()
            .and_then(|v| v.get("hudOpacity"))
            .and_then(|v| v.as_u64())
            .map(|o| crate::hud::clamp_opacity(o.min(255) as u8))
            .unwrap_or(85),
        color: value
            .as_ref()
            .and_then(|v| v.get("hudColor"))
            .and_then(|v| v.as_str())
            .and_then(|hex| u32::from_str_radix(hex.trim_start_matches('#'), 16).ok())
            .unwrap_or(crate::hud::DEFAULT_COLOR),
    }
}

/// The local API's settings as stored: off unless switched on.
pub(crate) fn stored_api_config(app: &AppHandle) -> crate::api::ApiConfig {
    let Some(value) = app.store(SETTINGS_STORE_FILE).ok().and_then(|s| s.get(SETTINGS_KEY)) else {
        return crate::api::ApiConfig::default();
    };
    crate::api::ApiConfig {
        enabled: value.get("apiEnabled").and_then(|v| v.as_bool()).unwrap_or(false),
        port: value
            .get("apiPort")
            .and_then(|v| v.as_u64())
            .and_then(|p| u16::try_from(p).ok())
            .unwrap_or(crate::api::DEFAULT_PORT),
        token: crate::push::read_secret(crate::push::Secret::ApiToken).filter(|t| !t.is_empty()),
    }
}

/// The keys `migrate_secrets` moves, and where to. A backup drops the same
/// ones (`backup`), so neither side can know a key the other does not.
pub(crate) const OLD_SECRETS: [(&str, crate::push::Secret); 2] = [
    ("apiToken", crate::push::Secret::ApiToken),
    ("webhookUrl", crate::push::Secret::WebhookUrl),
];

/// Up to 0.3.x the API token and the webhook address sat in settings.json in
/// plain text. Move them into Credential Manager once and drop them from the
/// file; a value already stored there wins.
pub(crate) fn migrate_secrets(app: &AppHandle) {
    use crate::push::{read_secret, write_secret};
    let Ok(store) = app.store(SETTINGS_STORE_FILE) else {
        return;
    };
    let Some(mut value) = store.get(SETTINGS_KEY) else {
        return;
    };
    let Some(object) = value.as_object_mut() else {
        return;
    };
    let mut changed = false;
    for (key, secret) in OLD_SECRETS {
        let Some(old) = object.get(key).and_then(|v| v.as_str()).map(|v| v.trim().to_string()) else {
            continue;
        };
        if !old.is_empty() && read_secret(secret).is_none() {
            if let Err(err) = write_secret(secret, Some(&old)) {
                crate::devices::diagnostics::emit_line(&format!("[settings] could not move {key}: {err}"));
                continue;
            }
        }
        object.remove(key);
        changed = true;
    }
    if changed {
        store.set(SETTINGS_KEY, value);
        if let Err(err) = store.save() {
            crate::devices::diagnostics::emit_line(&format!("[settings] save after moving secrets: {err}"));
        }
    }
}

pub(crate) fn load_settings_from_store(app: &AppHandle, shared: &Shared) {
    let Ok(store) = app.store(SETTINGS_STORE_FILE) else {
        return;
    };
    let Some(value) = store.get(SETTINGS_KEY) else {
        return;
    };
    // Before anything can reach the network: the update check, a picture.
    crate::net::set_offline(value.get("offline").and_then(|v| v.as_bool()).unwrap_or(false));
    if let Some(locale) = value.get("locale").and_then(|v| v.as_str()) {
        *shared.locale.locked() = locale.to_string();
    }
    if let Some(seconds) = value.get("pollSeconds").and_then(|v| v.as_u64()) {
        shared
            .poll_seconds
            .store(seconds.clamp(MIN_POLL_SECONDS, 3600), Ordering::Relaxed);
    }
    if let Some(on) = value.get("notificationSound").and_then(|v| v.as_bool()) {
        shared.notify_sound.store(on, Ordering::Relaxed);
    }
    shared.audio.locked().settings = crate::audio::AudioSettings {
        enabled: value.get("audioSwitch").and_then(|v| v.as_bool()).unwrap_or(false),
        overrides: value
            .get("audioOverrides")
            .and_then(|v| serde_json::from_value(v.clone()).ok())
            .unwrap_or_default(),
        fallback: value
            .pointer("/audioFallback/id")
            .and_then(|v| v.as_str())
            .filter(|id| !id.is_empty())
            .map(str::to_string),
    };
    if let Some(profiles) = value.get("gameProfiles") {
        match serde_json::from_value::<crate::game_profile::GameProfileSettings>(profiles.clone()) {
            Ok(profiles) => *shared.game_profiles.locked() = profiles.sanitized(),
            Err(err) => devices::diagnostics::emit_line(&format!("[settings] game profiles unreadable: {err}")),
        }
    }
    match serde_json::from_value::<crate::notify::AlertSettings>(value.clone()) {
        Ok(alerts) => *shared.alerts.locked() = alerts,
        Err(err) => devices::diagnostics::emit_line(&format!("[settings] alert settings unreadable: {err}")),
    }
    devices::set_experimental(
        value
            .get("experimentalDevices")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );
    devices::set_read_only(
        value
            .get("deviceReadOnly")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );
    if let Some(updates) = app.try_state::<Arc<updater::UpdateState>>() {
        updates.set_auto_check(
            value
                .get("autoUpdateCheck")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        );
    }
}

/// Windows keeps the login entry as a full path to the executable, and it is
/// written once — when the switch is flipped. Anything that moves the binary
/// (an install over a portable copy, a version that lands in a new folder, a
/// build that was toggled on from `target\debug`) leaves the entry pointing at
/// a path that no longer exists, and Windows then skips it without a word: the
/// switch still reads "on" while nothing starts. Re-asserting the stored
/// preference on every launch keeps the entry pointing at the running binary.
#[cfg(desktop)]
pub(crate) fn reconcile_autostart(app: &AppHandle) {
    use tauri_plugin_autostart::ManagerExt;

    let Some(wanted) = app
        .store(SETTINGS_STORE_FILE)
        .ok()
        .and_then(|store| store.get(SETTINGS_KEY))
        .and_then(|value| value.get("autostart").and_then(|flag| flag.as_bool()))
    else {
        return;
    };

    let manager = app.autolaunch();
    let outcome = if wanted {
        manager.enable()
    } else if manager.is_enabled().unwrap_or(false) {
        manager.disable()
    } else {
        Ok(())
    };
    if let Err(err) = outcome {
        eprintln!("autostart reconcile failed: {err}");
    }
}

pub(crate) fn flush_state(app: &AppHandle, reason: &str) -> bool {
    let Some(shared) = app.try_state::<Arc<Shared>>().map(|s| s.inner().clone()) else {
        return false;
    };
    if shared.shutting_down.swap(true, Ordering::AcqRel) {
        return false;
    }
    crate::firmware::withdraw_question();

    // Device thumbnails are recoverable Windows metadata, not session state.
    // Keeping base64 images here would make every graceful shutdown rewrite a
    // potentially multi-megabyte JSON store.
    let mut last_snapshot = shared.last_snapshot.locked().clone();
    if let Some(snapshot) = &mut last_snapshot {
        for device in snapshot
            .devices
            .iter_mut()
            .chain(snapshot.online.iter_mut())
        {
            device.image = None;
        }
    }
    let payload = serde_json::json!({
        "reason": reason,
        "exitedAtMs": now_ms(),
        "lastReading": shared.last.locked().clone(),
        "lastSnapshot": last_snapshot,
    });

    store_write(app, SESSION_KEY, payload);
    crate::samples::save(app, &shared, now_ms(), true);
    crate::history::flush_charge_history(app, &shared);
    crate::hud::save_position(app);
    // A quit mid-match must not leave the mouse at the game's rate. Last,
    // because it can wait on a busy mouse while Windows is shutting down.
    crate::game_profile::restore_now(app, &shared);
    true
}

pub(crate) fn graceful_shutdown(app: &AppHandle, reason: &str) {
    flush_state(app, reason);
    app.exit(0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn webview_store_access_is_limited_to_known_file_key_pairs() {
        assert!(allowed_app_store("settings.json", "settings"));
        assert!(allowed_app_store("logos.json", "logos"));
        assert!(allowed_app_store("card-images.json", "cardImages"));
        assert!(!allowed_app_store("session.json", "lastSession"));
        assert!(!allowed_app_store("../../other.json", "settings"));
        assert!(!allowed_app_store("settings.json", "other"));
    }
}
