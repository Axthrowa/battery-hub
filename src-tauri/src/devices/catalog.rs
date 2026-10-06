// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Curated, offline product identity. The catalogue is shared with the UI
//! bundle, while matching happens here so every reader receives the same
//! canonical brand, model, logo and illustration after source merging.

use super::merge::normalize_name;
use super::{Brand, DeviceKind, DeviceReading};
use serde::Deserialize;
use std::collections::HashSet;
use std::sync::OnceLock;

const CATALOG_JSON: &str = include_str!("../../../public/device-catalog.json");

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Catalog {
    version: u8,
    devices: Vec<CatalogEntry>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CatalogEntry {
    id: String,
    brand: String,
    model: String,
    kind: DeviceKind,
    logo: Option<String>,
    image: String,
    artwork_source: String,
    hardware_ids: Vec<HardwareId>,
    exact_names: Vec<String>,
}

#[derive(Debug, Deserialize)]
struct HardwareId {
    vid: String,
    pid: String,
}

impl HardwareId {
    fn pair(&self) -> Option<(u16, u16)> {
        Some((
            u16::from_str_radix(self.vid.trim_start_matches("0x"), 16).ok()?,
            u16::from_str_radix(self.pid.trim_start_matches("0x"), 16).ok()?,
        ))
    }
}

impl Catalog {
    fn validate(&self) -> Result<(), String> {
        if self.version != 1 {
            return Err(format!("unsupported catalog version {}", self.version));
        }
        let mut ids = HashSet::new();
        let mut hardware_ids = HashSet::new();
        let mut names = HashSet::new();
        for entry in &self.devices {
            if !ids.insert(entry.id.as_str()) || entry.id.is_empty() {
                return Err(format!("duplicate or empty catalog id: {}", entry.id));
            }
            if entry.model.trim().is_empty() || entry.brand.trim().is_empty() {
                return Err(format!("missing identity for {}", entry.id));
            }
            if !entry.image.starts_with("/devices/")
                || !entry.image.ends_with(".png")
                || entry.artwork_source.trim().is_empty()
            {
                return Err(format!("invalid artwork for {}", entry.id));
            }
            if entry
                .logo
                .as_deref()
                .is_some_and(|logo| !logo.starts_with("/brands/"))
            {
                return Err(format!("invalid logo for {}", entry.id));
            }
            if entry.hardware_ids.is_empty() && entry.exact_names.is_empty() {
                return Err(format!("no match rules for {}", entry.id));
            }
            for id in &entry.hardware_ids {
                let pair = id
                    .pair()
                    .ok_or_else(|| format!("invalid hardware id for {}", entry.id))?;
                if !hardware_ids.insert(pair) {
                    return Err(format!("duplicate hardware id for {}", entry.id));
                }
            }
            for name in &entry.exact_names {
                let name = normalize_name(name);
                if name.len() < 6 || !names.insert(name) {
                    return Err(format!("duplicate or short exact name for {}", entry.id));
                }
            }
        }
        Ok(())
    }

    fn resolve(&self, reading: &DeviceReading) -> Option<(&CatalogEntry, &'static str)> {
        // A model-specific HID id is more reliable than a mutable Windows
        // friendly name. Shared receiver ids are deliberately absent here.
        if reading.vendor_id != 0 && reading.product_id != 0 {
            if let Some(entry) = self.devices.iter().find(|entry| {
                entry
                    .hardware_ids
                    .iter()
                    .any(|id| id.pair() == Some((reading.vendor_id, reading.product_id)))
            }) {
                return Some((entry, "hardware"));
            }
        }

        let names = [
            normalize_name(&reading.model),
            normalize_name(&reading.product),
            normalize_name(&format!("{} {}", reading.manufacturer, reading.model)),
        ];
        self.devices
            .iter()
            .find(|entry| {
                // An exact friendly name can be edited in Windows. Do not
                // overrule a contradictory manufacturer identified by USB.
                if Brand::from_vendor_id(reading.vendor_id).is_some_and(|vendor| {
                    vendor.label() != Brand::new(entry.brand.as_str()).label()
                }) {
                    return false;
                }
                entry.exact_names.iter().any(|alias| {
                    let alias = normalize_name(alias);
                    names.iter().any(|name| !name.is_empty() && *name == alias)
                })
            })
            .map(|entry| (entry, "name"))
    }
}

fn parse_catalog(json: &str) -> Result<Catalog, String> {
    serde_json::from_str::<Catalog>(json)
        .map_err(|err| err.to_string())
        .and_then(|catalog| catalog.validate().map(|()| catalog))
}

fn catalog() -> &'static Catalog {
    static CATALOG: OnceLock<Catalog> = OnceLock::new();
    CATALOG.get_or_init(|| {
        // The tests below hold the bundled file to this. A build that ships a
        // broken one anyway loses its curated names, not the tray process.
        parse_catalog(CATALOG_JSON).unwrap_or_else(|err| {
            super::diagnostics::emit_line(&format!("[catalog] bundled catalogue ignored: {err}"));
            Catalog {
                version: 0,
                devices: Vec::new(),
            }
        })
    })
}

pub(super) fn enrich(reading: &mut DeviceReading) {
    let Some((entry, confidence)) = catalog().resolve(reading) else {
        return;
    };
    let brand = Brand::new(entry.brand.as_str());
    let brand_label = brand.label();
    reading.brand = brand;
    reading.manufacturer = brand_label.clone();
    reading.brand_label = brand_label;
    reading.model = entry.model.clone();
    reading.kind = entry.kind;
    reading.catalog_id = Some(entry.id.clone());
    reading.identity_confidence = Some(confidence.to_string());
    reading.catalog_logo = entry.logo.clone();
    reading.catalog_image = Some(entry.image.clone());
}

#[cfg(test)]
mod tests {
    use super::{catalog, enrich, parse_catalog, CATALOG_JSON};
    use crate::devices::{Brand, DeviceReading};

    #[test]
    fn a_broken_catalogue_is_an_error_not_a_crash() {
        assert!(parse_catalog(CATALOG_JSON).is_ok());
        assert!(parse_catalog("{").is_err());
        assert!(parse_catalog(r#"{"version":1,"devices":[{"id":""}]}"#).is_err());
    }

    #[test]
    fn bundled_catalog_is_valid() {
        catalog().validate().unwrap();
        assert_eq!(catalog().devices.len(), 5);
    }

    #[test]
    fn exact_hardware_id_enriches_generic_receiver() {
        let mut reading = DeviceReading::failed(
            Brand::generic(),
            "2.4G Wireless Receiver",
            "2.4 GHz",
            "battery unavailable",
            true,
        )
        .measured_on(0x3151, 0x5007);
        enrich(&mut reading);
        assert_eq!(reading.catalog_id.as_deref(), Some("ajazz-aj159-apex"));
        assert_eq!(reading.identity_confidence.as_deref(), Some("hardware"));
        assert_eq!(reading.model, "AJ159 Apex");
        assert_eq!(reading.display_name(), "Ajazz AJ159 Apex");
        assert_eq!(reading.product, "2.4G Wireless Receiver");
    }

    #[test]
    fn shared_aula_receiver_does_not_claim_f75() {
        let mut reading = DeviceReading::failed(
            Brand::new("aula"),
            "2.4G Wireless Receiver",
            "2.4 GHz",
            "battery unavailable",
            true,
        )
        .measured_on(0x3554, 0xFA09);
        enrich(&mut reading);
        assert_eq!(reading.catalog_id, None);
    }

    #[test]
    fn exact_name_matches_without_usb_id_but_substrings_do_not() {
        let mut exact = DeviceReading::ok(Brand::generic(), "Aula F75", "2.4 GHz", 80, false);
        enrich(&mut exact);
        assert_eq!(exact.catalog_id.as_deref(), Some("aula-f75"));
        assert_eq!(exact.identity_confidence.as_deref(), Some("name"));

        let mut similar = DeviceReading::ok(Brand::generic(), "Aula F75 Pro", "2.4 GHz", 80, false);
        enrich(&mut similar);
        assert_eq!(similar.catalog_id, None);

        let mut conflicting_vendor =
            DeviceReading::ok(Brand::logitech(), "Aula F75", "HID", 80, false)
                .measured_on(0x046D, 0x9999);
        enrich(&mut conflicting_vendor);
        assert_eq!(conflicting_vendor.catalog_id, None);

        let mut split_name = DeviceReading::ok(Brand::generic(), "F75", "Bluetooth", 80, false)
            .identified_as("bluetooth:001122334455", "AULA", "F75");
        enrich(&mut split_name);
        assert_eq!(split_name.catalog_id.as_deref(), Some("aula-f75"));
    }
}
