// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The last real name each device reported, kept in `known-names.json` so a
//! device that wakes up under a generic name keeps the one it had.

use std::collections::HashMap;
use std::sync::Mutex;

use serde::Serialize;

use super::merge::generic_model;
use super::{DeviceKind, DeviceReading, DeviceSnapshot};


/// Asleep, a receiver still enumerates but only knows its own name: the Aula
/// dongle answers as plain "Aula", the Logitech one as "USB Receiver". The
/// card's picture and the charge record are both keyed by the model, so that
/// name must not replace the one the device gave while it was awake.
fn sleeping_name(reading: &DeviceReading) -> bool {
    generic_model(&reading.model)
        || reading.model.trim().eq_ignore_ascii_case(reading.brand_label.trim())
}

/// What is written to disk of an awake identity: enough to name the card and
/// find its picture after a restart that happens while the device sleeps,
/// which is the usual state of things when the app starts with Windows.
#[derive(Clone, PartialEq, Serialize, serde::Deserialize)]
struct KnownName {
    vendor_id: u16,
    model: String,
    product: String,
    manufacturer: String,
    kind: DeviceKind,
}

struct KnownNames {
    saved: HashMap<String, KnownName>,
    /// This run's awake readings, for the artwork that is not worth a file.
    seen: HashMap<String, DeviceReading>,
}

const KNOWN_NAMES_FILE: &str = "known-names.json";

fn known_names_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(std::path::PathBuf::from)?;
    let dir = base.join("Battery Hub");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(KNOWN_NAMES_FILE))
}

fn load_known_names() -> HashMap<String, KnownName> {
    known_names_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

static KNOWN_NAMES: Mutex<Option<KnownNames>> = Mutex::new(None);

/// Keep each receiver's last awake identity and hand it back while it sleeps.
pub fn keep_known_names(snapshot: &mut DeviceSnapshot) {
    let mut guard = KNOWN_NAMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = guard.get_or_insert_with(|| KnownNames {
        saved: load_known_names(),
        seen: HashMap::new(),
    });
    let mut changed = false;
    for reading in &mut snapshot.devices {
        let id = reading.device_id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        if !sleeping_name(reading) {
            if reading.ok {
                let name = KnownName {
                    vendor_id: reading.vendor_id,
                    model: reading.model.clone(),
                    product: reading.product.clone(),
                    manufacturer: reading.manufacturer.clone(),
                    kind: reading.kind,
                };
                if known.saved.get(&id) != Some(&name) {
                    known.saved.insert(id.clone(), name);
                    changed = true;
                }
                known.seen.insert(id, reading.clone());
            }
            continue;
        }
        let Some(awake) = known.saved.get(&id) else {
            continue;
        };
        if awake.vendor_id != reading.vendor_id {
            continue;
        }
        reading.model = awake.model.clone();
        reading.product = awake.product.clone();
        if reading.kind == DeviceKind::Device || awake.kind != DeviceKind::Device {
            reading.kind = awake.kind;
        }
        if reading.manufacturer.trim().is_empty() {
            reading.manufacturer = awake.manufacturer.clone();
        }
        if let Some(seen) = known.seen.get(&id) {
            if reading.image.is_none() {
                reading.image = seen.image.clone();
            }
            if reading.catalog_id.is_none() {
                reading.catalog_id = seen.catalog_id.clone();
                reading.identity_confidence = seen.identity_confidence.clone();
                reading.catalog_logo = seen.catalog_logo.clone();
                reading.catalog_image = seen.catalog_image.clone();
            }
        }
    }
    if changed {
        if let (Some(path), Ok(json)) = (known_names_path(), serde_json::to_string_pretty(&known.saved)) {
            let _ = std::fs::write(path, json);
        }
    }
}
