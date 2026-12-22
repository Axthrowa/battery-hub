// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The signed device-location catalog: battery bytes other people taught
//! (`VID:PID:usage page:report ID:byte offset`), shipped without waiting for
//! an app release.
//!
//! - Data only: ids, report id, offset, maximum, a name. Unknown fields are
//!   refused, so the file cannot carry a command.
//! - The whole file is signed (`tauri signer sign`) with the catalog key, a
//!   key of its own whose public half is `keys/catalog.pub`, so its `version`
//!   is signed too. A file older than the one shipped in this build or the
//!   last one read is refused.
//! - Nothing from outside the build is loaded before its signature checks, the
//!   cached copy included. Without a cached copy to use, the entries shipped in
//!   the build are used. A build without a catalog key reads none of the three.
//! - An entry is used only while that hardware is plugged in, and never for a
//!   device the user taught or a dedicated reader covers (`learned::read_all`).

use crate::devices::learned::{self, LearnedDevice};
use base64::Engine;
use serde::Deserialize;
use std::path::{Path, PathBuf};
use std::time::Duration;

const URL: &str = "https://github.com/Axthrowa/battery-hub-releases/releases/latest/download/device-locations.json";
const FILE: &str = "device-locations.json";
const SHIPPED: &str = include_str!("../../catalog/device-locations.json");
/// What the catalog key's signature adds to a file's name, in a release and in
/// the cache. A plain `.sig` is by the updater key, for older app versions.
pub(crate) const SIGNATURE: &str = ".catalog.sig";
const FORMAT: &str = "battery-hub-device-locations";
const MAX_BYTES: usize = 512 * 1024;
/// All of one file's reading; the request timeout alone restarts on every read.
const TOTAL: Duration = Duration::from_secs(20);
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
    parse(data, newer_than)
}

fn parse(data: &[u8], newer_than: u64) -> Result<(u64, Vec<LearnedDevice>), String> {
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

/// The public key both signed files are checked with, or `None` in a build
/// that has none yet.
pub(crate) fn catalog_key() -> Option<&'static str> {
    key_in(include_str!("../keys/catalog.pub"))
}

fn key_in(text: &str) -> Option<&str> {
    Some(text.trim()).filter(|key| !key.is_empty() && *key != "UNSET")
}

/// The lowest version still read: the one in use, or the one in the `shipped`
/// file when that is higher, so the floor does not depend on the cache.
pub(crate) fn floor(shipped: &str, cached: u64) -> u64 {
    let shipped: Option<serde_json::Value> = serde_json::from_str(shipped).ok();
    shipped.and_then(|file| file.get("version")?.as_u64()).unwrap_or(0).max(cached)
}

#[cfg(test)]
pub(crate) fn updater_key() -> Option<String> {
    let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).ok()?;
    config.pointer("/plugins/updater/pubkey")?.as_str().map(str::to_string)
}

/// A folder of its own: older app versions keep their copies, signed with the
/// updater key, one level up, and neither version touches the other's.
pub(crate) fn cache_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from)?;
    Some(base.join("Battery Hub").join("catalog"))
}

/// `file` and its signature from the cache folder, not yet checked.
pub(crate) fn read_cache(dir: &Path, file: &str) -> Option<(Vec<u8>, String)> {
    let data = std::fs::read(dir.join(file)).ok()?;
    let signature = std::fs::read_to_string(dir.join(format!("{file}{SIGNATURE}"))).ok()?;
    Some((data, signature))
}

pub(crate) fn write_cache(dir: &Path, file: &str, data: &[u8], signature: &str) {
    let _ = std::fs::create_dir_all(dir);
    let _ = std::fs::write(dir.join(file), data);
    let _ = std::fs::write(dir.join(format!("{file}{SIGNATURE}")), signature);
}

/// The cached catalog and its version, or the shipped one when there is no
/// cached copy to use. `None` without a key: then the cache stays unread and
/// nothing is fetched.
fn start(key: Option<&str>, dir: Option<&Path>, shipped: &str, log: impl Fn(&str)) -> Option<(u64, Vec<LearnedDevice>)> {
    let Some(key) = key else {
        log("[catalog] no catalog key in this build");
        return None;
    };
    if let Some((data, signature)) = dir.and_then(|dir| read_cache(dir, FILE)) {
        match verified(&data, &signature, key, floor(shipped, 0)) {
            Ok(cached) => return Some(cached),
            Err(err) => log(&format!("[catalog] cached copy refused: {err}")),
        }
    }
    Some(parse(shipped.as_bytes(), 0).unwrap_or_default())
}

/// GitHub answers a release download with a redirect to its file host;
/// only https hops are followed.
fn catalog_client() -> reqwest::blocking::ClientBuilder {
    reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(20))
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.url().scheme() != "https" || attempt.previous().len() > 5 {
                attempt.stop()
            } else {
                attempt.follow()
            }
        }))
}

/// `url`'s body, at most `MAX_BYTES`, read within `total`.
fn get_capped(client: &reqwest::blocking::Client, url: &str, total: Duration) -> Result<Vec<u8>, String> {
    let response = client.get(url).send().map_err(crate::net::redacted)?;
    if !response.status().is_success() {
        return Err(format!("HTTP {}", response.status()));
    }
    // Counted as it is read: the client does not decompress, and a missing or
    // wrong Content-Length does not lift the cap.
    let declared = response.content_length();
    crate::images::read_capped(response, declared, MAX_BYTES, total)
}

pub(crate) fn fetch(url: &str) -> Result<Vec<u8>, String> {
    crate::net::allowed()?;
    let client = catalog_client().build().map_err(crate::net::redacted)?;
    get_capped(&client, url, TOTAL)
}

fn check(key: &str, version: u64) -> Result<u64, String> {
    let data = fetch(URL)?;
    let signature = String::from_utf8(fetch(&format!("{URL}{SIGNATURE}"))?).map_err(|_| "signature is not text")?;
    let (next, devices) = verified(&data, &signature, key, floor(SHIPPED, version))?;
    if let Some(dir) = cache_dir() {
        write_cache(&dir, FILE, &data, &signature);
    }
    learned::set_remote(devices);
    Ok(next)
}

/// Loads the cached or shipped catalog, then checks for a newer one once a day.
pub(crate) fn spawn() {
    let _ = std::thread::Builder::new().name("catalog".into()).spawn(|| {
        let first = start(catalog_key(), cache_dir().as_deref(), SHIPPED, crate::devices::diagnostics::emit_line);
        let (Some(key), Some((mut version, devices))) = (catalog_key(), first) else { return };
        learned::set_remote(devices);
        loop {
            match check(key, version) {
                Ok(next) => version = next,
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[catalog] not updated: {err}")),
            }
            std::thread::sleep(CHECK_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    const DATA: &[u8] = include_bytes!("../test-data/device-locations.sample.json");
    const SIG: &str = include_str!("../test-data/device-locations.sample.json.sig");
    const KEY: &str = include_str!("../test-data/device-locations.test-key.pub");

    #[test]
    fn only_a_signed_current_catalog_is_read() {
        let (version, devices) = verified(DATA, SIG, KEY, 0).unwrap();
        assert_eq!(version, 3);
        assert_eq!(devices.len(), 1);
        assert_eq!(devices[0].id, "1234:5678:FF00:06:3");

        assert!(verified(DATA, SIG, KEY, 4).is_err(), "an older version is refused");
        let mut tampered = DATA.to_vec();
        let at = tampered.iter().position(|b| *b == b'3').unwrap();
        tampered[at] = b'9';
        assert!(verified(&tampered, SIG, KEY, 0).is_err(), "changed bytes");
        assert!(verified(DATA, SIG, &updater_key().unwrap(), 0).is_err(), "signed by another key");
    }

    #[test]
    fn the_catalog_key_is_not_the_update_key() {
        // The second line is the key itself; the first is a comment.
        let key_line = |key: &str| decode_text(key).unwrap().lines().nth(1).map(str::to_string);
        let updater = updater_key().unwrap();
        assert!(key_line(&updater).is_some());
        if let Some(key) = catalog_key() {
            assert!(minisign_verify::PublicKey::decode(&decode_text(key).unwrap()).is_ok(), "keys/catalog.pub is not a public key");
            assert_ne!(key_line(key), key_line(&updater));
        }
    }

    #[test]
    fn an_unset_key_file_is_no_key() {
        for text in ["UNSET", "UNSET\r\n", "", " \r\n"] {
            assert_eq!(key_in(text), None, "{text:?}");
        }
        assert_eq!(key_in("abc=\r\n"), Some("abc="));
    }

    #[test]
    fn a_deleted_cache_does_not_lower_the_floor() {
        assert_eq!(floor(r#"{"format":1,"version":7,"devices":[]}"#, 0), 7);
        assert_eq!(floor(r#"{"format":1,"version":7,"devices":[]}"#, 9), 9);
        for malformed in ["", "not json", "[]", "{}", r#"{"version":"7"}"#, r#"{"version":-1}"#] {
            assert_eq!(floor(malformed, 5), 5, "{malformed:?}");
        }
    }

    /// The file the release workflow signs must be one the app accepts.
    #[test]
    fn the_shipped_catalog_reads_and_has_a_version() {
        let (version, devices) = parse(SHIPPED.as_bytes(), 0).unwrap();
        assert!(version > 0);
        assert_eq!(floor(SHIPPED, 0), version);
        for device in &devices {
            assert!(device.validate().is_ok(), "{}: {:?}", device.name, device.validate());
        }
        let count = devices.len();
        assert_eq!(learned::catalog_entries(devices).1, 0, "nothing of the shipped file is dropped");
        assert!(count <= MAX_ENTRIES);
    }

    /// The sample catalog as a shipped file: another version, another name.
    fn shipped_as(version: u64) -> String {
        let sample = std::str::from_utf8(DATA).unwrap();
        sample.replace("\"version\":3", &format!("\"version\":{version}")).replace("Test Mouse", "Shipped Mouse")
    }

    fn cache(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("battery-hub-catalog-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn without_a_catalog_key_nothing_remote_is_read() {
        let dir = cache("no-key");
        write_cache(&dir, FILE, DATA, SIG);
        let lines = RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());

        assert!(start(None, Some(&dir), SHIPPED, log).is_none());
        assert_eq!(*lines.borrow(), ["[catalog] no catalog key in this build"]);

        lines.borrow_mut().clear();
        let (version, devices) = start(Some(KEY), Some(&dir), SHIPPED, log).unwrap();
        assert_eq!((version, devices.len()), (3, 1), "the same cache is read with its key");
        assert!(lines.borrow().is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_cache_that_cannot_be_used_leaves_the_shipped_entries() {
        let shipped = &shipped_as(4);
        let from_shipped = |dir: Option<&Path>, log: &dyn Fn(&str)| {
            let (version, devices) = start(Some(KEY), dir, shipped, log).unwrap();
            assert_eq!((version, devices.len()), (4, 1));
            assert_eq!(devices[0].name, "Shipped Mouse");
        };
        let dir = cache("refused");
        let lines = RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());

        from_shipped(None, &log);
        from_shipped(Some(&dir), &log);
        // What an app version with the update key left behind.
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FILE), DATA).unwrap();
        std::fs::write(dir.join(format!("{FILE}.sig")), SIG).unwrap();
        from_shipped(Some(&dir), &log);
        assert!(lines.borrow().is_empty(), "a cache that is not there is no error");

        write_cache(&dir, FILE, DATA, SIG);
        from_shipped(Some(&dir), &log); // version 3 is below the shipped 4
        assert_eq!(lines.borrow().len(), 1);
        assert!(verified(DATA, SIG, KEY, floor(shipped, 0)).is_err(), "nor can it be fetched");

        write_cache(&dir, FILE, b"changed", SIG);
        from_shipped(Some(&dir), &log);
        assert_eq!(lines.borrow().len(), 2);

        let (version, devices) = start(Some(KEY), None, "not json", log).unwrap();
        assert_eq!((version, devices.len()), (0, 0), "a malformed shipped file is no entries");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_newer_cache_is_used_instead_of_the_shipped_entries() {
        let dir = cache("newer");
        write_cache(&dir, FILE, DATA, SIG);
        let (version, devices) = start(Some(KEY), Some(&dir), &shipped_as(2), |line| panic!("{line}")).unwrap();
        assert_eq!((version, devices.len()), (3, 1));
        assert_eq!(devices[0].name, "Test Mouse");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_fetch_does_not_go_below_the_version_in_use() {
        let file = |version: u64| format!(r#"{{"format":"{FORMAT}","version":{version},"devices":[]}}"#);
        let in_use = floor(r#"{"version":1}"#, 3);
        assert!(parse(file(2).as_bytes(), in_use).is_err());
        assert_eq!(parse(file(3).as_bytes(), in_use).unwrap().0, 3, "the same version stays readable");
        assert_eq!(parse(file(4).as_bytes(), in_use).unwrap().0, 4);
    }

    #[derive(Clone, Copy)]
    enum Then {
        Close,
        Hold,
        Trickle,
    }

    /// A listener on this PC that answers with no Content-Length: `size`
    /// bytes, then it closes, holds the connection or sends one byte at a time.
    fn serve(size: usize, then: Then) -> (String, std::thread::JoinHandle<()>) {
        use std::io::{Read, Write};
        use std::time::{Duration, Instant};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        listener.set_nonblocking(true).unwrap();
        let url = format!("http://{}/", listener.local_addr().unwrap());
        let server = std::thread::spawn(move || {
            let until = Instant::now() + Duration::from_secs(3);
            let mut stream = loop {
                match listener.accept() {
                    Ok((stream, _)) => break stream,
                    Err(_) if Instant::now() < until => std::thread::sleep(Duration::from_millis(10)),
                    Err(_) => return,
                }
            };
            let _ = stream.set_nonblocking(false);
            let mut request = [0_u8; 1024];
            let _ = stream.read(&mut request);
            if stream.write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n").is_err() {
                return;
            }
            let hold = Instant::now() + Duration::from_secs(8);
            match then {
                Then::Close => {
                    let _ = stream.write_all(&vec![b'x'; size]);
                }
                Then::Hold => {
                    if stream.write_all(&vec![b'x'; size]).is_ok() {
                        let _ = stream.set_read_timeout(Some(Duration::from_secs(8)));
                        let _ = stream.read(&mut request);
                    }
                }
                Then::Trickle => {
                    while Instant::now() < hold && stream.write_all(b"x").is_ok() {
                        std::thread::sleep(Duration::from_millis(50));
                    }
                }
            }
        });
        (url, server)
    }

    /// Not `fetch`: no switch of this process and no proxy of this PC in the way.
    fn local_get(size: usize, then: Then, total: Duration) -> (Result<Vec<u8>, String>, Duration) {
        let client = catalog_client().no_proxy().build().unwrap();
        let (url, server) = serve(size, then);
        let started = std::time::Instant::now();
        let result = get_capped(&client, &url, total);
        let took = started.elapsed();
        server.join().unwrap();
        (result, took)
    }

    #[test]
    fn a_fetch_stops_at_the_size_cap_while_the_connection_stays_open() {
        assert_eq!(local_get(MAX_BYTES, Then::Close, TOTAL).0.unwrap().len(), MAX_BYTES);
        let (result, took) = local_get(MAX_BYTES + 1, Then::Hold, TOTAL);
        assert_eq!(result.unwrap_err(), "file too large");
        assert!(took < Duration::from_secs(5), "{took:?}: it waited for the end of the body");
    }

    #[test]
    fn a_fetch_that_trickles_is_stopped_by_the_total_limit() {
        let (result, took) = local_get(0, Then::Trickle, Duration::from_secs(1));
        assert_eq!(result.unwrap_err(), "took too long");
        assert!(took < Duration::from_secs(4), "{took:?}");
    }

    /// Both files have the same signer, so the `format` field tells them apart.
    #[test]
    fn a_signed_rule_file_is_not_a_catalog() {
        let rules = include_bytes!("../test-data/device-queries.sample.json");
        let signature = include_str!("../test-data/device-queries.sample.json.sig");
        let key = include_str!("../test-data/device-queries.test-key.pub");
        assert!(signature_ok(rules, signature, key).is_ok());
        assert!(verified(rules, signature, key, 0).is_err());

        let other = br#"{"format":"battery-hub-device-queries","version":9,"devices":[]}"#;
        assert_eq!(parse(other, 0).unwrap_err(), "not a device-location catalog");
    }

    /// The release workflow points `CATALOG_SIGNED_DIR` at the files it has
    /// just signed; without it there is nothing to check.
    #[test]
    fn the_release_signatures_match_the_catalog_key() {
        let Some(dir) = std::env::var_os("CATALOG_SIGNED_DIR").map(PathBuf::from) else { return };
        let key = catalog_key().expect("keys/catalog.pub holds no key");
        for file in ["device-locations.json", "device-queries.json"] {
            let (data, signature) = read_cache(&dir, file).unwrap_or_else(|| panic!("{file} or its signature is missing"));
            assert_eq!(signature_ok(&data, &signature, key), Ok(()), "{file}");
        }
    }
}
