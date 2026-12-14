// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The signed battery-query rule file (`devices::rules`): new models'
//! request-and-reply layouts, shipped without waiting for an app release.
//!
//! It follows the device-location catalog (`remote_catalog`) in every rule
//! of trust: signed with the updater key, unknown fields refused, a lower
//! version than the cached one refused, and nothing used before its
//! signature checks, the cached copy included. It is a separate file so
//! older apps, which refuse unknown fields, keep reading the catalog.

use crate::devices::rules::{self, Rule};
use crate::remote_catalog::{cache_dir, fetch, public_key, signature_ok};
use serde::Deserialize;
use std::time::Duration;

const URL: &str = "https://github.com/Axthrowa/battery-hub-releases/releases/latest/download/device-queries.json";
const FILE: &str = "device-queries.json";
const FORMAT: &str = "battery-hub-device-queries";
const MAX_RULES: usize = 256;
const CHECK_EVERY: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RuleFile {
    format: String,
    version: u64,
    rules: Vec<Rule>,
}

fn verified(data: &[u8], signature: &str, key: &str, newer_than: u64) -> Result<(u64, Vec<Rule>), String> {
    signature_ok(data, signature, key)?;
    let file: RuleFile = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    if file.format != FORMAT {
        return Err("not a device-query rule file".into());
    }
    if file.version < newer_than {
        return Err(format!("rule file version {} is older than {newer_than}", file.version));
    }
    Ok((file.version, file.rules.into_iter().take(MAX_RULES).collect()))
}

fn load_cached(key: &str) -> u64 {
    let Some(dir) = cache_dir() else { return 0 };
    let (Ok(data), Ok(signature)) = (std::fs::read(dir.join(FILE)), std::fs::read_to_string(dir.join(format!("{FILE}.sig")))) else {
        return 0;
    };
    match verified(&data, &signature, key, 0) {
        Ok((version, list)) => {
            rules::set_remote(list);
            version
        }
        Err(err) => {
            crate::devices::diagnostics::emit_line(&format!("[rules] cached copy refused: {err}"));
            0
        }
    }
}

fn check(key: &str, version: u64) -> Result<u64, String> {
    let data = fetch(URL)?;
    let signature = String::from_utf8(fetch(&format!("{URL}.sig"))?).map_err(|_| "signature is not text")?;
    let (next, list) = verified(&data, &signature, key, version)?;
    if let Some(dir) = cache_dir() {
        let _ = std::fs::create_dir_all(&dir);
        let _ = std::fs::write(dir.join(FILE), &data);
        let _ = std::fs::write(dir.join(format!("{FILE}.sig")), &signature);
    }
    rules::set_remote(list);
    Ok(next)
}

/// Loads the cached rule file, then checks for a newer one once a day.
pub(crate) fn spawn() {
    let _ = std::thread::Builder::new().name("rules".into()).spawn(|| {
        let Some(key) = public_key() else { return };
        let mut version = load_cached(&key);
        loop {
            match check(&key, version) {
                Ok(next) => version = next,
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[rules] not updated: {err}")),
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::verified;

    const DATA: &[u8] = include_bytes!("../test-data/device-queries.sample.json");
    const SIG: &str = include_str!("../test-data/device-queries.sample.json.sig");
    const KEY: &str = include_str!("../test-data/device-queries.test-key.pub");

    #[test]
    fn only_a_signed_current_rule_file_is_read() {
        let (version, rules) = verified(DATA, SIG, KEY, 0).unwrap();
        assert_eq!(version, 1);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].validate().is_ok());

        assert!(verified(DATA, SIG, KEY, 2).is_err(), "an older version cannot be replayed");
        let mut tampered = DATA.to_vec();
        let at = tampered.windows(3).position(|w| w == b"101").unwrap();
        tampered[at + 2] = b'2';
        assert!(verified(&tampered, SIG, KEY, 0).is_err(), "changed bytes");
        let product_key = crate::remote_catalog::public_key().unwrap();
        assert!(verified(DATA, SIG, &product_key, 0).is_err(), "signed by another key");
    }

    /// The file the release workflow signs must be one the app accepts.
    #[test]
    fn the_shipped_rule_file_reads_and_every_rule_validates() {
        let file: super::RuleFile = serde_json::from_str(include_str!("../../catalog/device-queries.json")).unwrap();
        assert_eq!(file.format, super::FORMAT);
        for rule in &file.rules {
            assert!(rule.validate().is_ok(), "{}: {:?}", rule.name, rule.validate());
        }
    }
}
