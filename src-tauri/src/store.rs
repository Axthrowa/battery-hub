// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The settings and session stores, and the narrow door the WebView gets to them.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::Duration;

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
/// The settings are written once they have been left alone this long: a slider
/// or a colour picker changes them many times a second.
const SETTINGS_REST: Duration = Duration::from_secs(1);

/// What every poll adds to (history, learned bytes) is written this often at
/// most, and on exit, so the app all but leaves the disk alone. A crash or a
/// power cut loses what came after the last write.
const RECORDS_EVERY_MS: u64 = 6 * 60 * 60 * 1000;

pub(crate) fn records_due(last_write_ms: u64, now_ms: u64) -> bool {
    crate::ms_since(last_write_ms, now_ms) >= RECORDS_EVERY_MS
}

/// Opened before anything else opens it: the first to open a store sets how it saves.
pub(crate) fn open_settings(app: &AppHandle) {
    if let Err(err) = app.store_builder(SETTINGS_STORE_FILE).auto_save(SETTINGS_REST).build() {
        devices::diagnostics::emit_line(&format!("[store] settings unavailable: {err}"));
    }
}

/// The folder of the files the store plugin does not keep, made if missing.
pub(crate) fn data_folder() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").or_else(|| std::env::var_os("APPDATA"))?;
    let folder = PathBuf::from(base).join("Battery Hub");
    let _ = std::fs::create_dir_all(&folder);
    Some(folder)
}

/// Writes a file whole or not at all: a crash or a power cut in the middle
/// leaves the old one.
pub(crate) fn write_whole(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let mut name = path.as_os_str().to_owned();
    name.push(".tmp");
    let mut file = std::fs::File::create(&name)?;
    file.write_all(bytes)?;
    // The rename can reach the disk before the bytes do.
    file.sync_all()?;
    drop(file);
    std::fs::rename(&name, path)
}

/// The store plugin writes over its file in place, and reads a damaged one as
/// empty, so an interrupted save would lose every setting at the next one.
/// Called at start: a store that reads is copied to `.bak`, and one that does
/// not is put back from there.
///
/// shortcut: what is put back is as old as the last start; copy after each
/// save if that ever loses something that matters.
pub(crate) fn guard_files(folder: &Path) {
    let readable = |bytes: &[u8]| serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(bytes).is_ok();
    for file in std::fs::read_dir(folder).into_iter().flatten().flatten().map(|entry| entry.path()) {
        if file.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let Ok(now) = std::fs::read(&file) else { continue };
        let copy = file.with_extension("json.bak");
        let kept = std::fs::read(&copy).ok();
        let name = file.file_name().unwrap_or_default().to_string_lossy();
        if readable(&now) {
            if kept.as_ref() != Some(&now) {
                if let Err(err) = write_whole(&copy, &now) {
                    devices::diagnostics::emit_line(&format!("[store] no copy of {name}: {err}"));
                }
            }
        } else {
            let outcome = match kept.filter(|kept| readable(kept)) {
                Some(kept) => write_whole(&file, &kept).map_or_else(|err| err.to_string(), |()| "put back from its copy".into()),
                None => "no copy to put back".into(),
            };
            devices::diagnostics::emit_line(&format!("[store] {name} is damaged: {outcome}"));
        }
    }
}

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
    // The settings save themselves, see `SETTINGS_REST`.
    if file != SETTINGS_STORE_FILE {
        store.save().map_err(|err| err.to_string())?;
    }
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

/// Whether the dashboard has ever saved its settings.
pub(crate) fn has_settings(app: &AppHandle) -> bool {
    app.store(SETTINGS_STORE_FILE).is_ok_and(|store| store.has(SETTINGS_KEY))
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
        } else if let Ok(folder) = app.path().app_data_dir() {
            // The copy `guard_files` made at this start still has them.
            let _ = std::fs::remove_file(folder.join(SETTINGS_STORE_FILE).with_extension("json.bak"));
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
    // An update ends the process without the plugin's own save at exit.
    if let Err(err) = app.store(SETTINGS_STORE_FILE).and_then(|settings| settings.save()) {
        devices::diagnostics::emit_line(&format!("[store] settings not saved: {err}"));
    }
    crate::samples::save(app, &shared, now_ms(), true);
    crate::history::flush_charge_history(app, &shared);
    devices::autolearn::flush();
    crate::hud::save_position(app);
    devices::diagnostics::flush();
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

    #[test]
    fn records_are_written_a_few_times_a_day() {
        assert!(records_due(0, RECORDS_EVERY_MS), "never written yet");
        assert!(!records_due(1_000, 1_000 + 5 * 3_600_000));
        assert!(records_due(1_000, 1_000 + RECORDS_EVERY_MS));
        assert!(records_due(3_600_000, 1_000), "the clock was set back since");
    }

    #[test]
    fn a_damaged_store_is_put_back_and_a_good_one_is_copied() {
        let folder = std::env::temp_dir().join(format!("battery-hub-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        std::fs::create_dir_all(&folder).unwrap();
        let file = folder.join("settings.json");
        let text = || std::fs::read_to_string(&file).unwrap();
        // Damaged before there is a copy: left as it is.
        std::fs::write(&file, "{\"settings\":").unwrap();
        guard_files(&folder);
        assert_eq!(text(), "{\"settings\":");
        assert!(!folder.join("settings.json.bak").exists());
        std::fs::write(&file, r#"{"settings":1}"#).unwrap();
        guard_files(&folder);
        // Cut short, emptied, or full of zeros after a power cut.
        for damaged in [&b"{\"settings\":"[..], b"", b"\0\0\0\0"] {
            std::fs::write(&file, damaged).unwrap();
            guard_files(&folder);
            assert_eq!(text(), r#"{"settings":1}"#);
        }
        // The copy follows the store, and nothing else is left behind.
        std::fs::write(&file, r#"{"settings":2}"#).unwrap();
        guard_files(&folder);
        assert_eq!(std::fs::read_to_string(folder.join("settings.json.bak")).unwrap(), r#"{"settings":2}"#);
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 2);
        // A folder that is not there yet: the first start.
        std::fs::remove_dir_all(&folder).unwrap();
        guard_files(&folder);
    }
}
