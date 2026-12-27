// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Settings backup: settings, card logos and pictures, and taught devices in
//! one JSON file. Secrets live in Credential Manager and never go in it.

use crate::devices::learned::{self, LearnedDevice};
use crate::game_profile::GameProfileSettings;
use crate::notify::AlertSettings;
use crate::store::OLD_SECRETS;
use crate::Shared;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::sync::Arc;
use tauri::{AppHandle, State};
use tauri_plugin_store::StoreExt;

const FORMAT: &str = "battery-hub-backup";
const VERSION: u64 = 1;
/// The four stores' own limit is 16 MB each.
const MAX_BACKUP_BYTES: usize = 64 * 1024 * 1024;
/// Settings an import leaves as they are on this PC: where it sends and what
/// it answers on the network, and the switches over the devices, the start
/// with Windows and the global shortcut.
pub(crate) const KEPT: &[&str] = &[
    "ntfyServer",
    "pushChannel",
    "mqttHost",
    "mqttPort",
    "mqttTls",
    "mqttUser",
    "apiEnabled",
    "apiPort",
    "webhookTrigger",
    "webhookEvents",
    "offline",
    "autoUpdateCheck",
    "deviceReadOnly",
    "experimentalDevices",
    "autostart",
    "globalShortcut",
];
/// The two pictures the backgrounds store holds.
const BACKGROUND_PICTURES: &[&str] = &["backgroundImage", "devicesImage"];
const GAMES: &str = "gameProfiles";
/// The two switches inside `GAMES` that decide whether a game changes the
/// mouse: they stay as they are here, while the list itself is imported.
const GAME_SWITCHES: &[&str] = &["enabled", "autoDetect"];
/// (backup field, store file, store key)
const STORES: [(&str, &str, &str); 4] = [
    ("settings", "settings.json", "settings"),
    ("backgrounds", "backgrounds.json", "backgrounds"),
    ("logos", "logos.json", "logos"),
    ("cardImages", "card-images.json", "cardImages"),
];

/// Keys older versions kept in the settings file; dropped on the way out and in.
fn without_secrets(mut settings: Value) -> Value {
    if let Some(object) = settings.as_object_mut() {
        for (key, _) in OLD_SECRETS {
            object.remove(key);
        }
    }
    settings
}

/// This PC's settings with the imported ones over them, except the `KEPT`
/// keys. What the file does not have stays: an older version did not know it.
pub(crate) fn merged(current: &Value, imported: Value) -> Value {
    let Value::Object(file) = imported else {
        return current.clone();
    };
    let mut settings = current.as_object().cloned().unwrap_or_default();
    for (key, value) in file {
        if key == GAMES {
            if let Some(games) = game_profiles(&value) {
                settings.insert(key, merged_games(current.get(GAMES), games));
            }
        } else if !KEPT.contains(&key.as_str()) {
            settings.insert(key, value);
        }
    }
    Value::Object(settings)
}

/// Imported game profiles, unless the tray could not read them: it would then
/// run without the ones this PC has.
fn game_profiles(value: &Value) -> Option<&Map<String, Value>> {
    value.as_object().filter(|_| GameProfileSettings::deserialize(value).is_ok())
}

fn merged_games(current: Option<&Value>, file: &Map<String, Value>) -> Value {
    let mut games = current.and_then(Value::as_object).cloned().unwrap_or_default();
    // The tray runs on defaults, off, when it cannot read them: the import must not turn them on.
    if current.is_some_and(|here| GameProfileSettings::deserialize(here).is_err()) {
        games.insert("enabled".into(), Value::Bool(false));
    }
    for (key, value) in file {
        if !GAME_SWITCHES.contains(&key.as_str()) {
            games.insert(key.clone(), value.clone());
        }
    }
    // A missing `autoDetect` is on by default, here as before the import.
    games.entry("enabled").or_insert(Value::Bool(false));
    for key in GAME_SWITCHES {
        if let Some(switch) = games.get_mut(*key).filter(|switch| !switch.is_boolean()) {
            *switch = Value::Bool(false);
        }
    }
    Value::Object(games)
}

/// The pictures here with the file's laid over them, per store like the
/// settings. Only text comes in, and a null changes nothing; the backgrounds
/// store holds two pictures and nothing else.
fn merged_images(store: &str, current: &Value, file: &Value) -> Value {
    let mut images = current.as_object().cloned().unwrap_or_default();
    for (key, value) in file.as_object().into_iter().flatten().filter(|(_, value)| value.is_string()) {
        if store != "backgrounds" || BACKGROUND_PICTURES.contains(&key.as_str()) {
            images.insert(key.clone(), value.clone());
        }
    }
    Value::Object(images)
}

/// How many pictures importing `file` over `current` would add or replace:
/// counted on the merge itself, so the preview cannot drift from the import.
fn new_images(store: &str, current: &Value, file: &Value) -> usize {
    let merged = merged_images(store, current, file);
    merged.as_object().map_or(0, |all| all.iter().filter(|(key, value)| current.get(key.as_str()) != Some(*value)).count())
}

/// The file's keys, without the `skipped` ones, whose value is another one
/// than here. An unset choice is null here and missing in older files.
fn changes(current: Option<&Value>, file: &Map<String, Value>, skipped: &[&str]) -> Vec<String> {
    file.iter()
        .filter(|(key, value)| {
            !skipped.contains(&key.as_str()) && current.and_then(|here| here.get(key.as_str())).unwrap_or(&Value::Null) != *value
        })
        .map(|(key, _)| key.clone())
        .collect()
}

/// What an imported file may change, after its shape is checked.
#[derive(Debug)]
pub(crate) struct Parsed {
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
                // The tray reads these as one block and falls back to the
                // defaults for all of them, the kept ones too, if one is unreadable.
                if field == "settings" && AlertSettings::deserialize(&item).is_err() {
                    return Err(format!("The backup's {field} is damaged."));
                }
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

/// What an import would do, by name only: the values stay out of it.
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Summary {
    /// Settings the import would give another value.
    changed: Vec<String>,
    /// `KEPT` settings the file has another value for.
    kept: Vec<String>,
    /// Taught devices in the file, named as the file names them.
    devices: Vec<String>,
    /// Logos, card pictures and backgrounds in the file that differ from the ones here.
    images: usize,
}

/// `stored` gives the pictures kept here for a store key (`backgrounds`, `logos`, `cardImages`).
pub(crate) fn summary(current: &Value, stored: impl Fn(&str) -> Value, parsed: &Parsed) -> Summary {
    let mut out = Summary::default();
    for (_, key, value) in &parsed.stores {
        let Some(imported) = value.as_object() else {
            continue;
        };
        if *key != "settings" {
            out.images += new_images(key, &stored(key), value);
            continue;
        }
        out.changed = changes(Some(current), imported, KEPT);
        out.changed.retain(|key| {
            key != GAMES || game_profiles(&imported[GAMES]).is_some_and(|games| !changes(current.get(GAMES), games, GAME_SWITCHES).is_empty())
        });
        out.kept = KEPT
            .iter()
            .filter(|key| imported.get(**key).is_some_and(|value| current.get(key).unwrap_or(&Value::Null) != value))
            .map(|key| key.to_string())
            .collect();
    }
    // `validate` measures the name without the spaces around it.
    out.devices = parsed.devices.iter().map(|device| device.name.trim().to_string()).collect();
    out
}

/// What importing `content` would change, for the window to show first.
/// Writes nothing, and `import_backup` reads the content again by itself.
#[tauri::command]
pub(crate) fn preview_backup(app: AppHandle, content: String) -> Result<Summary, String> {
    let parsed = parse(&content)?;
    let store = app.store("settings.json").map_err(|e| e.to_string())?;
    let stored = |key: &str| {
        STORES
            .iter()
            .find(|(_, _, store_key)| *store_key == key)
            .and_then(|(_, file, _)| app.store(*file).ok())
            .and_then(|store| store.get(key))
            .unwrap_or(Value::Null)
    };
    Ok(summary(&store.get("settings").unwrap_or(Value::Null), stored, &parsed))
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
    let text = serde_json::to_string_pretty(&Value::Object(out)).map_err(|e| e.to_string())?;
    let path = crate::export::to_desktop(&app, "battery-hub-backup", "json", &text)?;
    crate::export::show_in_explorer(&path);
    Ok(path)
}

/// Does every write and then `last`. When one fails, the writes begun are
/// undone, so an import never leaves half of a backup here.
fn all_or_none<W>(
    writes: &[W],
    mut write: impl FnMut(&W) -> Result<(), String>,
    undo: impl FnMut(&W),
    last: impl FnOnce() -> Result<(), String>,
) -> Result<(), String> {
    let mut begun = 0;
    let outcome = writes
        .iter()
        .try_for_each(|item| {
            begun += 1;
            write(item)
        })
        .and_then(|()| last());
    if outcome.is_err() {
        writes[..begun].iter().rev().for_each(undo);
    }
    outcome
}

/// Restores a backup's contents, laid over what is here, except the `KEPT` settings and the
/// `GAME_SWITCHES`; the caller reloads the window afterwards.
/// Taught devices are added to the ones already here, each checked as if
/// taught again.
#[tauri::command]
pub(crate) fn import_backup(app: AppHandle, state: State<'_, Arc<Shared>>, content: String) -> Result<(), String> {
    let parsed = parse(&content)?;
    let mut writes = Vec::new();
    for (file, key, value) in parsed.stores {
        let old = app.store(file).map_err(|e| e.to_string())?.get(key);
        let here = old.as_ref().unwrap_or(&Value::Null);
        let new = if key == "settings" { merged(here, value) } else { merged_images(key, here, &value) };
        writes.push((file, key, old, new));
    }
    let put = |file: &str, key: &str, value: Option<&Value>| {
        let store = app.store(file).map_err(|e| e.to_string())?;
        match value {
            Some(value) => store.set(key, value.clone()),
            None => {
                store.delete(key);
            }
        }
        store.save().map_err(|e| e.to_string())
    };
    let outcome = all_or_none(
        &writes,
        |(file, key, _, new)| put(file, key, Some(new)),
        |(file, key, old, _)| {
            if let Err(err) = put(file, key, old.as_ref()) {
                crate::devices::diagnostics::emit_line(&format!("[backup] {file} not put back: {err}"));
            }
        },
        || learned::add_all(parsed.devices).map(|_| ()),
    );
    // The HUD keeps its own copy of the settings and the card pictures.
    for (file, ..) in &writes {
        crate::hud::store_changed(&app, file);
    }
    outcome?;
    crate::store::load_settings_from_store(&app, &state);
    // The window only sends what it has loaded, which is no change by then.
    state.game_signal(crate::game_profile::Signal::Settings);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::{all_or_none, merged, merged_images, new_images, parse, summary, KEPT};
    use serde_json::{json, Value};

    /// No pictures stored here.
    fn no_images(_: &str) -> Value {
        Value::Null
    }

    fn backup(fields: Value) -> String {
        let mut file = json!({"format": "battery-hub-backup", "version": 1});
        file.as_object_mut().unwrap().extend(fields.as_object().unwrap().clone());
        file.to_string()
    }

    #[test]
    fn an_import_never_moves_the_network_settings() {
        let current = json!({"mqttHost": "192.168.1.9", "ntfyServer": "https://ntfy.sh", "deviceReadOnly": true, "theme": "dark"});
        let imported = json!({"mqttHost": "other.invalid", "ntfyServer": "https://other.invalid", "deviceReadOnly": false,
                              "experimentalDevices": true, "apiEnabled": true, "theme": "light"});
        let out = merged(&current, imported);
        assert_eq!(out["mqttHost"], "192.168.1.9");
        assert_eq!(out["ntfyServer"], "https://ntfy.sh");
        assert_eq!(out["deviceReadOnly"], true);
        assert!(out.get("experimentalDevices").is_none() && out.get("apiEnabled").is_none());
        assert_eq!(out["theme"], "light");
    }

    #[test]
    fn an_import_that_fails_half_way_changes_nothing() {
        let files = std::cell::RefCell::new([1, 2, 3]);
        let run = |fails: usize, last: Result<(), String>| {
            let write = |at: &usize| {
                // A failed write may have changed its file already.
                files.borrow_mut()[*at] += 10;
                if *at == fails { Err("disk full".to_string()) } else { Ok(()) }
            };
            all_or_none(&[0, 1, 2], write, |at| files.borrow_mut()[*at] -= 10, || last)
        };
        assert!(run(1, Ok(())).is_err());
        assert_eq!(*files.borrow(), [1, 2, 3]);
        assert!(run(9, Err("too many devices".into())).is_err());
        assert_eq!(*files.borrow(), [1, 2, 3]);
        assert!(run(9, Ok(())).is_ok());
        assert_eq!(*files.borrow(), [11, 12, 13]);
    }

    #[test]
    fn an_old_backup_leaves_read_only_on() {
        let out = merged(&json!({"deviceReadOnly": true}), json!({"theme": "light"}));
        assert_eq!(out, json!({"deviceReadOnly": true, "theme": "light"}));
    }

    #[test]
    fn every_kept_key_stays_whatever_the_settings_here_look_like() {
        let all = |value: Value| Value::Object(KEPT.iter().map(|key| (key.to_string(), value.clone())).collect());
        assert_eq!(KEPT.len(), 16);
        assert_eq!(merged(&all(json!("here")), all(json!("file"))), all(json!("here")));
        // A value of the wrong type stays as it is, null included.
        assert_eq!(merged(&all(json!([1])), all(json!("file"))), all(json!([1])));
        assert_eq!(merged(&all(Value::Null), all(json!("file"))), all(Value::Null));
        // Settings that are no object hold no value to keep, so none comes in.
        for here in [Value::Null, json!("text"), json!([{"mqttHost": "x"}]), json!(7)] {
            assert_eq!(merged(&here, all(json!("file"))), json!({}));
        }
        // An import that is no object changes nothing.
        assert_eq!(merged(&all(json!("here")), json!("text")), all(json!("here")));
    }

    #[test]
    fn a_backup_drops_every_key_that_is_moved_to_credential_manager() {
        for (key, _) in crate::store::OLD_SECRETS {
            for value in [json!("planted-value-123456"), json!({"a": 1})] {
                let parsed = parse(&backup(json!({"settings": {key: value, "locale": "tr"}}))).unwrap();
                assert_eq!(parsed.stores[0].2, json!({"locale": "tr"}), "{key}");
            }
        }
    }

    /// The tray reads the alert settings as one block, the kept MQTT and push
    /// ones among them: one unreadable field would put them all at default.
    #[test]
    fn settings_the_tray_cannot_read_are_refused() {
        for bad in [json!({"trayIcons": 5}), json!({"notifyFull": null}), json!({"quietFrom": -1})] {
            assert!(parse(&backup(json!({"settings": bad}))).is_err(), "{bad}");
        }
        assert!(parse(&backup(json!({"settings": {"quietFrom": null, "notAKey": 5}}))).is_ok());
    }

    #[test]
    fn the_summary_names_what_changes_and_what_is_kept() {
        let current = json!({"theme": "dark", "accent": "#112233", "mqttHost": "192.168.1.9", "deviceReadOnly": true,
                             "gameMode": true, "quietFrom": null});
        let parsed = parse(&backup(json!({
            "settings": {"theme": "light", "accent": "#112233", "mqttHost": "other.invalid"},
            "backgrounds": {"backgroundImage": "data:image/png;base64,AA==", "devicesImage": null},
            "logos": {"a": "data:image/png;base64,AA=="},
            "cardImages": {"a": "data:image/png;base64,AA==", "b": "data:image/png;base64,AA=="},
            "learnedDevices": [{"id": "046D:C54D:FF00:11:4", "name": "  Pad ", "vendorId": 1133, "productId": 50509,
                                "usagePage": 65280, "reportId": 17, "byteOffset": 4}],
        })))
        .unwrap();
        let out = summary(&current, no_images, &parsed);
        // gameMode is not in the file, so it stays and is not named.
        assert_eq!(out.changed, ["theme"]);
        assert_eq!(out.kept, ["mqttHost"]);
        assert_eq!(out.devices, ["Pad"]);
        assert_eq!(out.images, 4);
        assert_eq!(
            serde_json::to_value(&out).unwrap(),
            json!({"changed": ["theme"], "kept": ["mqttHost"], "devices": ["Pad"], "images": 4})
        );
    }

    fn games(enabled: bool, auto_detect: bool, exe: &str) -> Value {
        json!({"enabled": enabled, "desktopRateHz": 1000, "desktopDpi": null, "autoDetect": auto_detect, "autoRateHz": 4000,
               "autoDpi": null, "ignored": [],
               "rules": [{"exe": exe, "label": "Game", "rateHz": 8000, "dpi": 1600, "matchMinutes": 30}]})
    }

    /// The settings after importing `file`, and the names the summary gives.
    fn import(current: &Value, file: Value) -> (Value, Vec<String>) {
        let parsed = parse(&backup(json!({"settings": file}))).unwrap();
        let changed = summary(current, no_images, &parsed).changed;
        (merged(current, parsed.stores[0].2.clone()), changed)
    }

    #[test]
    fn an_import_brings_the_game_list_but_never_its_switches() {
        let file = json!({"gameProfiles": games(true, true, "new.exe")});
        // Off here: the list comes in, still off.
        let (out, changed) = import(&json!({"gameProfiles": games(false, false, "old.exe")}), file.clone());
        assert_eq!(out["gameProfiles"], games(false, false, "new.exe"));
        assert_eq!(changed, ["gameProfiles"]);
        // On here: stays on and gets the new list, whatever the file's switches say.
        for switch in [true, false] {
            let file = json!({"gameProfiles": games(switch, switch, "new.exe")});
            let (out, _) = import(&json!({"gameProfiles": games(true, false, "old.exe")}), file);
            assert_eq!(out["gameProfiles"], games(true, false, "new.exe"));
        }
        // No switch here, or one that is no switch: off. Detection has "on" as
        // its default, so a missing one stays missing.
        let mut off = games(false, false, "new.exe");
        off.as_object_mut().unwrap().remove("autoDetect");
        for here in [json!({}), Value::Null, json!({"gameProfiles": "x"}), json!({"gameProfiles": {}})] {
            assert_eq!(import(&here, file.clone()).0["gameProfiles"], off, "{here}");
        }
        for odd in [json!("true"), json!(1), Value::Null] {
            let here = json!({"gameProfiles": {"enabled": odd, "autoDetect": odd}});
            assert_eq!(import(&here, file.clone()).0["gameProfiles"], games(false, false, "new.exe"), "{here}");
        }
    }

    #[test]
    fn game_switches_that_stay_are_no_change() {
        let here = json!({"gameProfiles": games(false, false, "same.exe")});
        assert_eq!(import(&here, json!({"gameProfiles": games(true, true, "same.exe")})), (here.clone(), vec![]));
        // None here and nothing but a switch in the file.
        let (out, changed) = import(&json!({}), json!({"gameProfiles": {"enabled": true}}));
        assert_eq!(out["gameProfiles"]["enabled"], false);
        assert!(changed.is_empty());
    }

    #[test]
    fn game_profiles_the_tray_cannot_read_are_left_out() {
        let here = json!({"gameProfiles": games(true, true, "old.exe")});
        for bad in [json!("x"), Value::Null, json!([true]), json!({"rules": "x"}), json!({"autoRateHz": -1})] {
            assert_eq!(import(&here, json!({"gameProfiles": bad})), (here.clone(), vec![]), "{bad}");
        }
    }

    #[test]
    fn game_profiles_here_that_the_tray_cannot_read_come_in_off() {
        let here = json!({"gameProfiles": {"enabled": true, "rules": "x"}});
        let (out, _) = import(&here, json!({"gameProfiles": games(true, true, "new.exe")}));
        assert_eq!(out["gameProfiles"]["enabled"], false);
        assert_eq!(out["gameProfiles"]["rules"], games(false, false, "new.exe")["rules"]);
    }

    #[test]
    fn pictures_in_the_file_are_laid_over_the_ones_here() {
        let here: Value = (0..10).map(|i| (format!("dev{i}"), json!(format!("data:image/png;base64,{i}")))).collect::<serde_json::Map<_, _>>().into();
        let file = json!({"dev3": "data:image/png;base64,new", "extra": "data:image/png;base64,x", "dev4": null});
        let out = merged_images("logos", &here, &file);
        assert_eq!(out.as_object().unwrap().len(), 11);
        assert_eq!(out["dev3"], "data:image/png;base64,new");
        assert_eq!(out["dev4"], here["dev4"]);
        assert_eq!(merged_images("logos", &here, &json!({"dev0": "data:image/png;base64,0"})).as_object().unwrap().len(), 10);
        // Nothing here yet.
        assert_eq!(merged_images("logos", &Value::Null, &file), json!({"dev3": "data:image/png;base64,new", "extra": "data:image/png;base64,x"}));
        assert_eq!(new_images("logos", &here, &file), 2);
    }

    #[test]
    fn a_null_picture_or_the_same_picture_is_no_change() {
        let here = json!({"backgroundImage": "data:image/png;base64,AA==", "devicesImage": null});
        let file = json!({"backgroundImage": null, "devicesImage": null});
        assert_eq!(merged_images("backgrounds", &here, &file), here);
        assert_eq!(new_images("backgrounds", &here, &file), 0);
        assert_eq!(new_images("backgrounds", &here, &here), 0);
        assert_eq!(new_images("backgrounds", &here, &json!({"backgroundImage": "data:image/png;base64,BB=="})), 1);
    }

    #[test]
    fn only_text_pictures_and_the_known_backgrounds_come_in() {
        let here = json!({"a": "data:image/png;base64,AA=="});
        let file = json!({"a": 5, "b": {"x": 1}, "c": ["y"], "d": true, "e": "data:image/png;base64,EE=="});
        assert_eq!(merged_images("logos", &here, &file), json!({"a": "data:image/png;base64,AA==", "e": "data:image/png;base64,EE=="}));
        assert_eq!(new_images("logos", &here, &file), 1);
        let file = json!({"backgroundImage": "data:image/png;base64,BB==", "other": "data:image/png;base64,CC=="});
        assert_eq!(merged_images("backgrounds", &Value::Null, &file), json!({"backgroundImage": "data:image/png;base64,BB=="}));
        assert_eq!(new_images("backgrounds", &Value::Null, &file), 1);
    }

    #[test]
    fn the_summary_counts_only_pictures_that_differ() {
        let parsed = parse(&backup(json!({
            "backgrounds": {"backgroundImage": "data:image/png;base64,AA==", "devicesImage": null},
            "logos": {"a": "data:image/png;base64,AA==", "b": "data:image/png;base64,BB=="},
        })))
        .unwrap();
        let stored = |key: &str| if key == "logos" { json!({"a": "data:image/png;base64,AA=="}) } else { Value::Null };
        assert_eq!(summary(&json!({}), stored, &parsed).images, 2);
    }

    #[test]
    fn settings_an_older_backup_does_not_know_stay() {
        let here = json!({"mutedDevices": ["id:1"], "palette": "nord", "theme": "dark", "gameProfiles": games(true, true, "a.exe")});
        let (out, changed) = import(&here, json!({"theme": "light", "gameProfiles": {"ignored": ["b.exe"]}}));
        let mut expected = here.clone();
        expected["theme"] = json!("light");
        expected["gameProfiles"]["ignored"] = json!(["b.exe"]);
        assert_eq!(out, expected);
        assert_eq!(changed, ["gameProfiles", "theme"]);
    }

    #[test]
    fn importing_what_this_pc_has_changes_nothing() {
        let here = json!({"theme": "dark", "mqttHost": "192.168.1.9", "deviceReadOnly": true, "quietFrom": null,
                          "mutedDevices": ["id:1"], "deviceThresholds": {"id:1": 20}, "gameProfiles": games(true, false, "a.exe")});
        let parsed = parse(&backup(json!({"settings": here}))).unwrap();
        let out = summary(&here, no_images, &parsed);
        assert!(out.changed.is_empty() && out.kept.is_empty(), "{out:?}");
        assert_eq!(merged(&here, parsed.stores[0].2.clone()), here);
    }

    #[test]
    fn a_backup_without_settings_changes_none() {
        let out = summary(&json!({"theme": "dark"}), no_images, &parse(&backup(json!({"settings": null}))).unwrap());
        assert!(out.changed.is_empty() && out.kept.is_empty() && out.devices.is_empty());
        assert_eq!(out.images, 0);
    }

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
