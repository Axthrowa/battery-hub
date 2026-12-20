// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Settings backup: settings, card logos and pictures, and taught devices in
//! one JSON file. Secrets live in Credential Manager and never go in it.

use crate::devices::learned::{self, LearnedDevice};
use crate::Shared;
use serde_json::{Map, Value};
use std::sync::Arc;
use tauri::{AppHandle, Manager, State};
use tauri_plugin_store::StoreExt;

const FORMAT: &str = "battery-hub-backup";
const VERSION: u64 = 1;
/// The four stores' own limit is 16 MB each.
const MAX_BACKUP_BYTES: usize = 64 * 1024 * 1024;
/// Keys older versions kept in the settings file; dropped on the way out and in.
const SECRET_KEYS: [&str; 2] = ["apiToken", "webhookUrl"];
/// (backup field, store file, store key)
const STORES: [(&str, &str, &str); 4] = [
    ("settings", "settings.json", "settings"),
    ("backgrounds", "backgrounds.json", "backgrounds"),
    ("logos", "logos.json", "logos"),
    ("cardImages", "card-images.json", "cardImages"),
];

fn without_secrets(mut settings: Value) -> Value {
    if let Some(object) = settings.as_object_mut() {
        for key in SECRET_KEYS {
            object.remove(key);
        }
    }
    settings
}

/// What an imported file may change, after its shape is checked.
#[derive(Debug)]
struct Parsed {
    stores: Vec<(&'static str, &'static str, Value)>,
    devices: Vec<LearnedDevice>,
}

fn parse(content: &str) -> Result<Parsed, String> {
    if content.len() > MAX_BACKUP_BYTES {
        return Err("The backup file is too large.".into());
    }
    let value: Value = serde_json::from_str(content).map_err(|_| "Not a Battery Hub backup.".to_string())?;
    if value.get("format").and_then(Value::as_str) != Some(FORMAT) {
        return Err("Not a Battery Hub backup.".into());
    }
    if value.get("version").and_then(Value::as_u64).is_none_or(|v| v > VERSION) {
        return Err("This backup is from a newer Battery Hub; update first.".into());
    }
    let mut stores = Vec::new();
    for (field, file, key) in STORES {
        match value.get(field) {
            Some(Value::Object(_)) => {
                let item = value[field].clone();
                let item = if field == "settings" { without_secrets(item) } else { item };
                stores.push((file, key, item));
            }
            None | Some(Value::Null) => {}
            Some(_) => return Err(format!("The backup's {field} is damaged.")),
        }
    }
    let devices: Vec<LearnedDevice> = match value.get("learnedDevices") {
        Some(list) => serde_json::from_value(list.clone()).map_err(|_| "The backup's taught devices are damaged.".to_string())?,
        None => Vec::new(),
    };
    // Checked before anything is written, so a bad device leaves this PC as it was.
    for device in &devices {
        device.validate().map_err(|err| format!("The backup's taught device \"{}\" is damaged: {err}", device.name))?;
    }
    Ok(Parsed { stores, devices })
}

/// Writes the backup to the desktop and returns its path.
#[tauri::command]
pub(crate) fn export_backup(app: AppHandle) -> Result<String, String> {
    let mut out = Map::new();
    out.insert("format".into(), FORMAT.into());
    out.insert("version".into(), VERSION.into());
    out.insert("app".into(), app.package_info().version.to_string().into());
    for (field, file, key) in STORES {
        let stored = app.store(file).ok().and_then(|store| store.get(key)).unwrap_or(Value::Null);
        let stored = if field == "settings" { without_secrets(stored) } else { stored };
        out.insert(field.into(), stored);
    }
    out.insert(
        "learnedDevices".into(),
        serde_json::to_value(learned::all()).map_err(|e| e.to_string())?,
    );
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let stamp = crate::now_ms() / 1000;
    let path = dir.join(format!("battery-hub-backup-{stamp}.json"));
    let text = serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())?;
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    Ok(path.display().to_string())
}

/// Restores a backup's contents; the caller reloads the window afterwards.
/// Taught devices are added to the ones already here, each checked as if
/// taught again.
#[tauri::command]
pub(crate) fn import_backup(app: AppHandle, state: State<'_, Arc<Shared>>, content: String) -> Result<(), String> {
    let parsed = parse(&content)?;
    for (file, key, value) in parsed.stores {
        let store = app.store(file).map_err(|e| e.to_string())?;
        store.set(key, value);
        store.save().map_err(|e| e.to_string())?;
        // The HUD keeps its own copy of the settings and the card pictures.
        crate::hud::store_changed(&app, file);
    }
    for device in parsed.devices {
        learned::add(device)?;
    }
    crate::store::load_settings_from_store(&app, &state);
    // The window only sends what it has loaded, which is no change by then.
    state.game_signal(crate::game_profile::Signal::Settings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn a_backup_never_carries_secrets_and_strangers_are_refused() {
        let parsed = parse(r#"{"format":"battery-hub-backup","version":1,"settings":{"apiToken":"x","webhookUrl":"y","locale":"tr"},"logos":null}"#)
            .unwrap();
        assert_eq!(parsed.stores.len(), 1);
        assert_eq!(parsed.stores[0].2, serde_json::json!({"locale": "tr"}));
        assert!(parsed.devices.is_empty());

        assert!(parse("{}").is_err());
        assert!(parse("not json").is_err());
        assert!(parse(r#"{"format":"battery-hub-backup","version":2}"#).is_err());
        assert!(parse(r#"{"format":"battery-hub-backup","version":1,"settings":"x"}"#).is_err());
        assert!(parse(r#"{"format":"battery-hub-backup","version":1,"learnedDevices":[{"id":1}]}"#).is_err());

        // A device with a sound shape but an impossible location fails before any write.
        let device = |offset: u32| {
            format!(
                r#"{{"format":"battery-hub-backup","version":1,"settings":{{"locale":"tr"}},"learnedDevices":[{{"id":"046D:C54D:FF00:11:{offset}","name":"Mouse","vendorId":1133,"productId":50509,"usagePage":65280,"reportId":17,"byteOffset":{offset}}}]}}"#
            )
        };
        assert_eq!(parse(&device(4)).map(|p| p.devices.len()), Ok(1));
        assert!(parse(&device(20)).is_err());
    }
}
