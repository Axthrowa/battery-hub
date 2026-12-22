// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The signed battery-query rule file (`devices::rules`): new models'
//! request-and-reply layouts, shipped without waiting for an app release.
//!
//! It follows the device-location catalog (`remote_catalog`) in every rule
//! of trust: signed with the catalog key, unknown fields refused, a file older
//! than the shipped or the last read one refused, and nothing from outside the
//! build used before its signature checks, the cached copy included. The
//! shipped rules stand in for a missing cached copy. It is a separate file so
//! older apps, which refuse unknown fields, keep reading the catalog.

use crate::devices::rules::{self, Rule};
use crate::remote_catalog::{cache_dir, catalog_key, fetch, floor, read_cache, signature_ok, write_cache, SIGNATURE};
use serde::Deserialize;
use std::path::Path;
use std::time::Duration;

const URL: &str = "https://github.com/Axthrowa/battery-hub-releases/releases/latest/download/device-queries.json";
const FILE: &str = "device-queries.json";
const SHIPPED: &str = include_str!("../../catalog/device-queries.json");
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
    parse(data, newer_than)
}

fn parse(data: &[u8], newer_than: u64) -> Result<(u64, Vec<Rule>), String> {
    let file: RuleFile = serde_json::from_slice(data).map_err(|e| e.to_string())?;
    if file.format != FORMAT {
        return Err("not a device-query rule file".into());
    }
    if file.version < newer_than {
        return Err(format!("rule file version {} is older than {newer_than}", file.version));
    }
    Ok((file.version, file.rules.into_iter().take(MAX_RULES).collect()))
}

/// The cached or shipped rules and their version, as `remote_catalog::start`.
/// A missing key is not logged here: the catalog thread logs it once for both.
fn start(key: Option<&str>, dir: Option<&Path>, shipped: &str, log: impl Fn(&str)) -> Option<(u64, Vec<Rule>)> {
    let key = key?;
    if let Some((data, signature)) = dir.and_then(|dir| read_cache(dir, FILE)) {
        match verified(&data, &signature, key, floor(shipped, 0)) {
            Ok(cached) => return Some(cached),
            Err(err) => log(&format!("[rules] cached copy refused: {err}")),
        }
    }
    Some(parse(shipped.as_bytes(), 0).unwrap_or_default())
}

fn check(key: &str, version: u64) -> Result<u64, String> {
    let data = fetch(URL)?;
    let signature = String::from_utf8(fetch(&format!("{URL}{SIGNATURE}"))?).map_err(|_| "signature is not text")?;
    let (next, list) = verified(&data, &signature, key, floor(SHIPPED, version))?;
    if let Some(dir) = cache_dir() {
        write_cache(&dir, FILE, &data, &signature);
    }
    rules::set_remote(list);
    Ok(next)
}

/// Loads the cached or shipped rule file, then checks for a newer one once a day.
pub(crate) fn spawn() {
    let _ = std::thread::Builder::new().name("rules".into()).spawn(|| {
        let first = start(catalog_key(), cache_dir().as_deref(), SHIPPED, crate::devices::diagnostics::emit_line);
        let (Some(key), Some((mut version, list))) = (catalog_key(), first) else { return };
        rules::set_remote(list);
        loop {
            match check(key, version) {
                Ok(next) => version = next,
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[rules] not updated: {err}")),
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::remote_catalog::{updater_key, write_cache};

    const DATA: &[u8] = include_bytes!("../test-data/device-queries.sample.json");
    const SIG: &str = include_str!("../test-data/device-queries.sample.json.sig");
    const KEY: &str = include_str!("../test-data/device-queries.test-key.pub");

    #[test]
    fn only_a_signed_current_rule_file_is_read() {
        let (version, rules) = verified(DATA, SIG, KEY, 0).unwrap();
        assert_eq!(version, 1);
        assert_eq!(rules.len(), 1);
        assert!(rules[0].validate().is_ok());

        assert!(verified(DATA, SIG, KEY, 2).is_err(), "an older version is refused");
        let mut tampered = DATA.to_vec();
        let at = tampered.windows(3).position(|w| w == b"101").unwrap();
        tampered[at + 2] = b'2';
        assert!(verified(&tampered, SIG, KEY, 0).is_err(), "changed bytes");
        assert!(verified(DATA, SIG, &updater_key().unwrap(), 0).is_err(), "signed by another key");
    }

    /// The file the release workflow signs must be one the app accepts.
    #[test]
    fn the_shipped_rule_file_reads_and_every_rule_validates() {
        let (version, rules) = parse(SHIPPED.as_bytes(), 0).unwrap();
        assert!(version > 0);
        assert_eq!(floor(SHIPPED, 0), version);
        for rule in &rules {
            assert!(rule.validate().is_ok(), "{}: {:?}", rule.name, rule.validate());
        }
    }

    #[test]
    fn the_cached_rules_need_a_key_and_a_current_version() {
        let dir = std::env::temp_dir().join(format!("battery-hub-rules-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        write_cache(&dir, FILE, DATA, SIG);
        let lines = std::cell::RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());

        let sample = std::str::from_utf8(DATA).unwrap();
        let shipped_as = |version: u64| {
            sample.replace("\"version\":1", &format!("\"version\":{version}")).replace("Test Headset", "Shipped Headset")
        };

        assert!(start(None, Some(&dir), SHIPPED, log).is_none());
        let (version, rules) = start(Some(KEY), Some(&dir), &shipped_as(0), log).unwrap();
        assert_eq!((version, rules.len()), (1, 1));
        assert_eq!(rules[0].name, "Test Headset", "the newer cache is used");
        assert!(lines.borrow().is_empty());

        let (version, rules) = start(Some(KEY), Some(&dir), &shipped_as(2), log).unwrap();
        assert_eq!((version, rules.len()), (2, 1), "version 1 is below the shipped 2");
        assert_eq!(rules[0].name, "Shipped Headset");
        assert_eq!(lines.borrow().len(), 1);

        let (version, rules) = start(Some(KEY), None, &shipped_as(2), log).unwrap();
        assert_eq!((version, rules[0].name.as_str()), (2, "Shipped Headset"), "no cache");
        assert_eq!(lines.borrow().len(), 1, "a cache that is not there is no error");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fetch_does_not_go_below_the_version_in_use() {
        let file = |version: u64| format!(r#"{{"format":"{FORMAT}","version":{version},"rules":[]}}"#);
        let in_use = floor(r#"{"version":1}"#, 3);
        assert!(parse(file(2).as_bytes(), in_use).is_err());
        assert_eq!(parse(file(3).as_bytes(), in_use).unwrap().0, 3, "the same version stays readable");
    }

    /// Both files have the same signer, so the `format` field tells them apart.
    #[test]
    fn a_signed_catalog_is_not_a_rule_file() {
        let catalog = include_bytes!("../test-data/device-locations.sample.json");
        let signature = include_str!("../test-data/device-locations.sample.json.sig");
        let key = include_str!("../test-data/device-locations.test-key.pub");
        assert!(signature_ok(catalog, signature, key).is_ok());
        assert!(verified(catalog, signature, key, 0).is_err());

        let other = br#"{"format":"battery-hub-device-locations","version":9,"rules":[]}"#;
        assert_eq!(parse(other, 0).unwrap_err(), "not a device-query rule file");
    }
}
