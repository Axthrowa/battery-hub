// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The signed device-location catalog: battery bytes other people taught
//! (`VID:PID:usage page:report ID:byte offset`), shipped without waiting for
//! an app release.
//!
//! - Data only: ids, report id, offset, maximum, a name. Unknown fields are
//!   refused, so the file cannot carry a command.
//! - The whole file is signed with the updater key (`tauri signer sign`), so
//!   its `version` is signed too. A lower version than the one cached is
//!   refused: an old, signed file cannot be replayed to undo a fix.
//! - Nothing is loaded before its signature checks, the cached copy included.
//! - An entry is used only while that hardware is plugged in, and never for a
//!   device the user taught or a dedicated reader covers (`learned::read_all`).

use crate::devices::learned::{self, LearnedDevice};
use base64::Engine;
use serde::Deserialize;
use std::path::PathBuf;
use std::time::Duration;

const URL: &str = "https://github.com/Axthrowa/battery-hub-releases/releases/latest/download/device-locations.json";
const FORMAT: &str = "battery-hub-device-locations";
const MAX_BYTES: usize = 512 * 1024;
const MAX_ENTRIES: usize = 1024;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Catalog {
    format: String,
    version: u64,
    devices: Vec<Entry>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct Entry {
    name: String,
    vendor_id: u16,
    product_id: u16,
    usage_page: u16,
    #[serde(default)]
    usage: Option<u16>,
    #[serde(default)]
    interface: Option<i32>,
    report_id: u8,
    byte_offset: usize,
    #[serde(default)]
    max_value: u8,
}

fn decode_text(base64_text: &str) -> Result<String, String> {
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(base64_text.trim())
        .map_err(|_| "not base64")?;
    String::from_utf8(bytes).map_err(|_| "not text".into())
}

/// Whether `data` carries a `tauri signer sign` signature by `public_key`.
pub(crate) fn signature_ok(data: &[u8], signature: &str, public_key: &str) -> Result<(), String> {
    if data.len() > MAX_BYTES {
        return Err("file too large".into());
    }
    let key = minisign_verify::PublicKey::decode(&decode_text(public_key)?).map_err(|e| e.to_string())?;
    let signature = minisign_verify::Signature::decode(&decode_text(signature)?).map_err(|e| e.to_string())?;
    key.verify(data, &signature, false).map_err(|_| "bad signature".into())
}

/// Checks `data` against a `tauri signer sign` signature, then reads it.
/// `newer_than` is the version already in use.
fn verified(data: &[u8], signature: &str, public_key: &str, newer_than: u64) -> Result<(u64, Vec<LearnedDevice>), String> {
    signature_ok(data, signature, public_key)?;
    let catalog: Catalog = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    if catalog.format != FORMAT {
        return Err("not a device-location catalog".into());
    }
    if catalog.version < newer_than {
        return Err(format!("catalog version {} is older than {newer_than}", catalog.version));
    }
    let devices = catalog
        .devices
        .into_iter()
        .take(MAX_ENTRIES)
        .map(|entry| LearnedDevice {
            id: LearnedDevice::key(entry.vendor_id, entry.product_id, entry.usage_page, entry.report_id, entry.byte_offset),
            name: entry.name,
            vendor_id: entry.vendor_id,
            product_id: entry.product_id,
            usage_page: entry.usage_page,
            report_id: entry.report_id,
            byte_offset: entry.byte_offset,
            max_value: entry.max_value,
            interface: entry.interface,
            usage: entry.usage,
            last_payload: None,
            last_change_ms: None,
            polls: 0,
        })
        .collect();
    Ok((catalog.version, devices))
}

pub(crate) fn public_key() -> Option<String> {
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).ok()?;
    config.pointer("/plugins/updater/pubkey")?.as_str().map(str::to_string)
}

pub(crate) fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    Some(base.join("Battery Hub"))
}

fn load_cached(key: &str) -> u64 {
    let Some(dir) = cache_dir() else { return 0 };
    let (Ok(data), Ok(signature)) = (
        std::fs::read(dir.join("device-locations.json")),
        std::fs::read_to_string(dir.join("device-locations.json.sig")),
    ) else {
        return 0;
    };
    match verified(&data, &signature, key, 0) {
        Ok((version, devices)) => {
            learned::set_remote(devices);
            version
        }
        Err(err) => {
            crate::devices::diagnostics::emit_line(&format!("[catalog] cached copy refused: {err}"));
            0
        }
    }
}

pub(crate) fn fetch(url: &str) -> Result<Vec<u8>, String> {
    crate::net::allowed()?;
    // GitHub answers a release download with a redirect to its file host;
    // only https hops are followed.
    let client = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" || attempt.previous().len() > 5 {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client.get(url).send().map_err(|e| e.to_string())?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    let bytes = response.bytes().map_err(|e| e.to_string())?;
    if bytes.len() > MAX_BYTES {
        return Err("file too large".into());
    }
    Ok(bytes.to_vec())
}

fn check(key: &str, version: u64) -> Result<u64, String> {
    let data = fetch(URL)?;
    let signature = String::from_utf8(fetch(&format!("{URL}.sig"))?).map_err(|_| "signature is not text")?;
    let (next, devices) = verified(&data, &signature, key, version)?;
    if let Some(dir) = cache_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join("device-locations.json"), &data);
        let _ = std::fs::write(dir.join("device-locations.json.sig"), &signature);
    }
    learned::set_remote(devices);
    Ok(next)
}

/// Loads the cached catalog, then checks for a newer one once a day.
pub(crate) fn spawn() {
    let _ = std::thread::Builder::new().name("catalog".into()).spawn(|| {
        let Some(key) = public_key() else { return };
        let mut version = load_cached(&key);
        loop {
            match check(&key, version) {
                Ok(next) => version = next,
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[catalog] not updated: {err}")),
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::verified;

    const DATA: &[u8] = include_bytes!("../test-data/device-locations.sample.json");
    const SIG: &str = include_str!("../test-data/device-locations.sample.json.sig");
    const KEY: &str = include_str!("../test-data/device-locations.test-key.pub");

    #[test]
    fn only_a_signed_current_catalog_is_read() {
        let (version, devices) = verified(DATA, SIG, KEY, 0).unwrap();
        assert_eq!(version, 3);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "1234:5678:FF00:06:3");

        assert!(verified(DATA, SIG, KEY, 4).is_err(), "an older version cannot be replayed");
        let mut tampered = DATA.to_vec();
        let at = tampered.iter().position(|b| *b == b'3').unwrap();
        tampered[at] = b'9';
        assert!(verified(&tampered, SIG, KEY, 0).is_err(), "changed bytes");
        let product_key = super::public_key().unwrap();
        assert!(verified(DATA, SIG, &product_key, 0).is_err(), "signed by another key");
    }

    #[test]
    fn the_release_key_is_found() {
        assert!(super::public_key().is_some_and(|key| !key.is_empty()));
    }
}
