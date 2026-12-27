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

#[derive(Default)]
struct KnownNames {
    saved: HashMap<String, KnownName>,
    /// This run's awake readings, for the artwork that is not worth a file.
    seen: HashMap<String, DeviceReading>,
}

const KNOWN_NAMES_FILE: &str = "known-names.json";

fn known_names_path() -> Option<std::path::PathBuf> {
    Some(crate::store::data_folder()?.join(KNOWN_NAMES_FILE))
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
    let known = guard.get_or_insert_with(|| KnownNames { saved: load_known_names(), ..Default::default() });
    if known.keep(snapshot) {
        if let (Some(path), Ok(json)) = (known_names_path(), serde_json::to_string_pretty(&known.saved)) {
            let _ = crate::store::write_whole(&path, json.as_bytes());
        }
    }
}

impl KnownNames {
    /// Whether there is something new to write to disk.
    fn keep(&mut self, snapshot: &mut DeviceSnapshot) -> bool {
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
                    if self.saved.get(&id) != Some(&name) {
                        self.saved.insert(id.clone(), name);
                        changed = true;
                    }
                    self.seen.insert(id, reading.clone());
                }
                continue;
            }
            let Some(awake) = self.saved.get(&id) else {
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
            if let Some(seen) = self.seen.get(&id) {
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
        changed
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::merge::snapshot_from_readings;
    use crate::devices::Brand;

    const RADIO: &str = "receiver:258a:010c";

    fn awake() -> DeviceReading {
        DeviceReading::ok(Brand::new("Aula"), "Aula F75", "2.4 GHz", 80, false)
            .identified_as(RADIO, "", "F75")
            .measured_on(0x258A, 0x010C)
            .of_kind(DeviceKind::Keyboard)
            .with_image(Some("picture".into()))
    }

    /// The dongle alone, under the name it has while the keyboard sleeps.
    fn asleep() -> DeviceReading {
        DeviceReading::failed(Brand::new("Aula"), "Aula", "2.4 GHz", "no answer", true)
            .identified_as(RADIO, "", "")
            .measured_on(0x258A, 0x010C)
    }

    fn keep(known: &mut KnownNames, reading: DeviceReading) -> (DeviceReading, bool) {
        let mut snapshot = snapshot_from_readings(vec![reading]);
        let changed = known.keep(&mut snapshot);
        (snapshot.devices.remove(0), changed)
    }

    #[test]
    fn a_sleeping_device_keeps_its_name_kind_and_picture() {
        let mut known = KnownNames::default();
        assert!(keep(&mut known, awake()).1, "a new name is written down");
        assert!(!keep(&mut known, awake()).1, "the same one is not written again");
        let (card, changed) = keep(&mut known, asleep());
        assert_eq!((card.model.as_str(), card.product.as_str(), card.kind), ("F75", "Aula F75", DeviceKind::Keyboard));
        assert_eq!(card.image.as_deref(), Some("picture"));
        assert!(!changed, "the dongle's own name is not kept");
    }

    #[test]
    fn a_device_asleep_since_the_start_has_the_name_from_the_file() {
        let mut before = KnownNames::default();
        keep(&mut before, awake());
        let file = serde_json::to_string(&before.saved).unwrap();
        let mut known = KnownNames { saved: serde_json::from_str(&file).unwrap(), ..Default::default() };
        assert_eq!(keep(&mut known, asleep()).0.model, "F75");
    }

    #[test]
    fn another_makers_device_does_not_take_the_name() {
        let mut known = KnownNames::default();
        keep(&mut known, awake());
        assert_eq!(keep(&mut known, asleep().measured_on(0x1532, 0x010C)).0.model, "Aula");
    }
}
