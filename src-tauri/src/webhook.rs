// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A charge event sent to an address the user chose: a Home Assistant
//! webhook, a Tuya or Shelly bridge, anything that can switch a smart plug
//! off when a device reaches 80% or full. Battery Hub cannot stop a charge
//! itself; the plug can.
//!
//! Since 0.4.0 it also carries "low", "connected" and "disconnected", goes to
//! up to five addresses (one per line in Credential Manager), and, when a
//! signing secret is set, carries `X-BatteryHub-Signature: sha256=<hex>`, the
//! HMAC-SHA256 of the exact body, so the receiver can tell it came from here.
//!
//! Only the user's own URL is called, only over https (plain http on this
//! network), and on its own thread with a short timeout, so a dead endpoint
//! never holds up the poll.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;

use crate::devices::DeviceReading;
use crate::{LockExt, Shared};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_URL: usize = 500;
pub(crate) const MAX_TARGETS: usize = 5;
/// Polls a device must be missing before "disconnected" is sent, so one
/// dropped reading is not a disconnect.
const GONE_AFTER_MISSES: u8 = 2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChargeEvent {
    Eighty,
    Full,
    Low,
    Connected,
    Disconnected,
}

impl ChargeEvent {
    fn name(self) -> &'static str {
        match self {
            ChargeEvent::Eighty => "eighty",
            ChargeEvent::Full => "full",
            ChargeEvent::Low => "low",
            ChargeEvent::Connected => "connected",
            ChargeEvent::Disconnected => "disconnected",
        }
    }
}

/// What the endpoint receives, as JSON.
#[derive(Debug, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Payload {
    pub(crate) app: &'static str,
    pub(crate) event: &'static str,
    pub(crate) device: String,
    pub(crate) id: Option<String>,
    pub(crate) percent: Option<u8>,
    pub(crate) at_ms: u64,
}

/// What to enter, when nothing or something else was.
pub(crate) const ENTER: &str = "Enter one to five addresses, one per line: https://, or http:// on this network.";

/// Why an address is not called, for the log and the Test buttons.
pub(crate) const REFUSED: &str = "Not sent: use https://, or http:// on this network, without a user name or password.";

/// An https address, or an http one on this network, with a host, no spaces
/// and no `user:pass@`; anything else is not called.
pub(crate) fn valid_url(url: &str) -> bool {
    let url = url.trim();
    if url.len() > MAX_URL || url.chars().any(char::is_whitespace) {
        return false;
    }
    // Parsed as reqwest will parse it, so the host checked is the host called.
    let Ok(url) = reqwest::Url::parse(url) else {
        return false;
    };
    url.username().is_empty()
        && url.password().is_none()
        && match url.scheme() {
            "https" => true,
            "http" => url.host_str().is_some_and(crate::net::private_host),
            _ => false,
        }
}

/// Whether the user asked for this event. `events` is the list Settings
/// sends since 0.4.0; an older settings file only has the one `trigger`.
pub(crate) fn wanted(trigger: &str, events: &[String], event: ChargeEvent) -> bool {
    if events.is_empty() {
        trigger == event.name()
    } else {
        events.iter().any(|name| name == event.name())
    }
}

/// The stored addresses, one per line; `deliver` refuses an invalid one.
pub(crate) fn targets(stored: &str) -> Vec<String> {
    stored
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(MAX_TARGETS)
        .map(str::to_string)
        .collect()
}

/// Whether a stored address is one `deliver` refuses (saved before the rule, or
/// by hand), so Settings can say it is not called.
pub(crate) fn any_refused(stored: &str) -> bool {
    targets(stored).iter().any(|url| !valid_url(url))
}

/// What Credential Manager accepts: 1–5 lines, each a valid address.
pub(crate) fn valid_targets(stored: &str) -> bool {
    let lines: Vec<&str> = stored.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    (1..=MAX_TARGETS).contains(&lines.len()) && lines.iter().all(|url| valid_url(url))
}

/// HMAC-SHA256 (RFC 2104) over `sha2`, which the build already has.
pub(crate) fn hmac_sha256(key: &[u8], message: &[u8]) -> [u8; 32] {
    use sha2::{Digest, Sha256};
    let mut block = [0u8; 64];
    if key.len() > 64 {
        block[..32].copy_from_slice(&Sha256::digest(key));
    } else {
        block[..key.len()].copy_from_slice(key);
    }
    let mut inner = Sha256::new();
    inner.update(block.map(|b| b ^ 0x36));
    inner.update(message);
    let mut outer = Sha256::new();
    outer.update(block.map(|b| b ^ 0x5c));
    outer.update(inner.finalize());
    outer.finalize().into()
}

fn signature(secret: &str, body: &[u8]) -> String {
    let mac = hmac_sha256(secret.as_bytes(), body);
    format!("sha256={}", mac.iter().map(|b| format!("{b:02x}")).collect::<String>())
}

/// Devices seen last poll and how many polls each has been missing.
fn presence() -> &'static Mutex<HashMap<String, (String, u8)>> {
    static SEEN: OnceLock<Mutex<HashMap<String, (String, u8)>>> = OnceLock::new();
    SEEN.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The devices that have now been gone `GONE_AFTER_MISSES` polls in a row,
/// as (history key, name). `online` is (history key, name) of this poll.
pub(crate) fn note_presence(seen: &mut HashMap<String, (String, u8)>, online: &[(String, String)]) -> Vec<(String, String)> {
    for (key, name) in online {
        seen.insert(key.clone(), (name.clone(), 0));
    }
    let mut gone = Vec::new();
    seen.retain(|key, (name, misses)| {
        if online.iter().any(|(here, _)| here == key) {
            return true;
        }
        *misses += 1;
        if *misses >= GONE_AFTER_MISSES {
            gone.push((key.clone(), name.clone()));
            false
        } else {
            true
        }
    });
    gone
}

/// Called every poll: sends "disconnected" for devices that left.
pub(crate) fn track_presence(shared: &Shared, online: &[DeviceReading]) {
    let here: Vec<(String, String)> = online
        .iter()
        .filter_map(|device| Some((device.history_key.clone()?, device.display_name())))
        .collect();
    let gone = note_presence(&mut presence().lock().unwrap_or_else(|e| e.into_inner()), &here);
    for (key, name) in gone {
        send(shared, ChargeEvent::Disconnected, gone_payload(&key, name, crate::now_ms()));
    }
}

fn gone_payload(key: &str, name: String, at_ms: u64) -> Payload {
    Payload {
        app: "battery-hub",
        event: ChargeEvent::Disconnected.name(),
        device: crate::public_id::mask_addresses(&name),
        id: Some(crate::public_id::public_key_of(key)),
        percent: None,
        at_ms,
    }
}

pub(crate) fn payload(event: ChargeEvent, device: &DeviceReading, at_ms: u64) -> Payload {
    Payload {
        app: "battery-hub",
        event: event.name(),
        device: crate::public_id::mask_addresses(&device.display_name()),
        id: device.history_key.as_deref().map(crate::public_id::public_key_of),
        percent: device.percent,
        at_ms,
    }
}

/// One charge can be reported finished several times (at 100%, again when
/// the cable comes out, on a 99↔100 flicker); the plug hears of it once,
/// until the device has run down off the cable (`full_can_rearm`).
fn full_sent() -> &'static Mutex<HashSet<String>> {
    static SENT: OnceLock<Mutex<HashSet<String>>> = OnceLock::new();
    SENT.get_or_init(|| Mutex::new(HashSet::new()))
}

pub(crate) fn first_finish(key: &str, completed: bool, rearm: bool) -> bool {
    let mut sent = full_sent().lock().unwrap_or_else(|e| e.into_inner());
    note_finish(&mut sent, key, completed, rearm)
}

fn note_finish(sent: &mut HashSet<String>, key: &str, completed: bool, rearm: bool) -> bool {
    if rearm {
        sent.remove(key);
    }
    completed && sent.insert(key.to_string())
}

fn post(url: &str, body: &Payload) -> Result<(), String> {
    crate::net::allowed()?;
    let secret = crate::push::read_secret(crate::push::Secret::WebhookSigning);
    deliver(&crate::net::client_for(url, TIMEOUT)?, url, body, secret.as_deref())
}

fn deliver(client: &reqwest::blocking::Client, url: &str, body: &Payload, secret: Option<&str>) -> Result<(), String> {
    if !valid_url(url) {
        return Err(REFUSED.into());
    }
    let bytes = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let mut request = client.post(url).header(reqwest::header::CONTENT_TYPE, "application/json");
    if let Some(secret) = secret {
        request = request.header("X-BatteryHub-Signature", signature(secret, &bytes));
    }
    let response = request.body(bytes).send().map_err(crate::net::redacted)?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("The endpoint answered {}.", response.status()))
    }
}

/// Send the event if the user set an address for it. Runs on its own thread.
pub(crate) fn fire(shared: &Shared, event: ChargeEvent, device: &DeviceReading) {
    send(shared, event, payload(event, device, crate::now_ms()));
}

fn send(shared: &Shared, event: ChargeEvent, body: Payload) {
    let wanted_now = {
        let alerts = shared.alerts.locked();
        wanted(&alerts.webhook_trigger, &alerts.webhook_events, event)
    };
    if !wanted_now {
        return;
    }
    // Kept in Credential Manager (push::Secret::WebhookUrl), not settings.json.
    let urls = crate::push::read_secret(crate::push::Secret::WebhookUrl).map(|stored| targets(&stored)).unwrap_or_default();
    if urls.is_empty() {
        return;
    }
    std::thread::spawn(move || {
        for url in urls {
            match post(&url, &body) {
                Ok(()) => crate::devices::diagnostics::emit_line(&format!("[webhook] {} sent for {}", body.event, body.device)),
                Err(err) => {
                    let host = crate::net::host_of(&url);
                    crate::devices::diagnostics::emit_line(&format!("[webhook] {} to {host} failed: {err}", body.event));
                }
            }
        }
    });
}

/// Settings → Alerts → "Send a test": a made-up event to the address typed,
/// or to the stored one when nothing is typed.
#[tauri::command(async)]
pub(crate) fn test_webhook(url: Option<String>) -> Result<(), String> {
    let stored = url
        .filter(|url| !url.trim().is_empty())
        .or_else(|| crate::push::read_secret(crate::push::Secret::WebhookUrl))
        .unwrap_or_default();
    let urls = targets(&stored);
    if urls.is_empty() {
        return Err(ENTER.into());
    }
    let body = Payload {
        app: "battery-hub",
        event: "test",
        device: "Battery Hub".into(),
        id: None,
        percent: Some(80),
        at_ms: crate::now_ms(),
    };
    // Every address, so a typo in the third line shows too. By number and
    // host: a stored address is never shown again.
    let failed: Vec<String> = urls
        .iter()
        .enumerate()
        .filter_map(|(i, url)| post(url, &body).err().map(|err| format!("{}. {}: {err}", i + 1, crate::net::host_of(url))))
        .collect();
    if failed.is_empty() {
        Ok(())
    } else {
        Err(failed.join("\n"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_address_needs_http_or_https_a_host_and_no_credentials() {
        assert!(valid_url("http://homeassistant.local:8123/api/webhook/battery"));
        assert!(valid_url("https://example.com/hook?x=1"));
        assert!(!valid_url("ftp://example.com/x"));
        assert!(!valid_url("http:// example.com"));
        assert!(!valid_url("http://"));
        assert!(!valid_url("https://user:pass@example.com/x"), "no credentials in the address");
        assert!(!valid_url(&format!("https://example.com/{}", "a".repeat(600))));
    }

    #[test]
    fn plain_http_only_on_this_network() {
        for url in ["http://192.168.1.20/hook", "https://example.com/hook", "http://[fd00::5]:8123/hook", "HTTP://NAS.LAN:80/x"] {
            assert!(valid_url(url), "{url}");
        }
        for url in [
            "http://example.com/hook", "http://EXAMPLE.com.:80/hook", "http://192.168.1.5@example.com/x", "http://example.com\\@192.168.1.5/x",
            "https://[fe80::1%5]/x", "http://134744072/x", "http://0x8.8.8.8/x", "http://010.010.010.010/x", "http://[2001:db8::1]:80/x",
        ] {
            assert!(!valid_url(url), "{url}");
        }
    }

    /// What `deliver` says about an address on a port nothing listens on.
    fn failure(user: &str) -> String {
        let url = format!("http://{user}127.0.0.1:{}/secret-token-xyz", crate::net::tests::closed_port());
        let device = DeviceReading::ok(crate::devices::Brand::new("Logitech"), "PRO X2", "2.4 GHz", 80, true);
        let client = reqwest::blocking::Client::builder().no_proxy().build().unwrap();
        deliver(&client, &url, &payload(ChargeEvent::Eighty, &device, 5), None).unwrap_err()
    }

    #[test]
    fn a_failed_send_never_logs_the_address() {
        let err = failure("");
        assert!(err != REFUSED && !err.contains("secret-token-xyz"), "{err}");
    }

    #[test]
    fn a_stored_address_that_is_not_called_says_why() {
        assert_eq!(failure("user:pass@"), REFUSED);
    }

    #[test]
    fn hmac_matches_rfc_4231() {
        let mac = hmac_sha256(&[0x0b; 20], b"Hi There");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7");
        // Case 6: a key longer than the block is hashed first.
        let mac = hmac_sha256(&[0xaa; 131], b"Test Using Larger Than Block-Size Key - Hash Key First");
        let hex: String = mac.iter().map(|b| format!("{b:02x}")).collect();
        assert_eq!(hex, "60e431591ee0b67f0d8a26aacbf5b77f8e0bc6213728c5140546040f0ee37f54");
    }

    #[test]
    fn up_to_five_addresses_one_per_line() {
        let stored = "https://a.example/x\n\n  http://192.168.1.2/hook  \nnot a url";
        assert_eq!(targets(stored), ["https://a.example/x", "http://192.168.1.2/hook", "not a url"], "deliver says why it does not call a bad line");
        assert!(!valid_targets(stored), "a bad line is refused when saving");
        assert!(valid_targets("https://a.example/x\nhttps://b.example/y"));
        assert!(!valid_targets(&"https://a.example/x\n".repeat(6)));
        assert!(!valid_targets(""));
    }

    #[test]
    fn a_stored_address_that_is_not_called_is_known() {
        assert!(any_refused("http://example.com/hook"));
        assert!(any_refused("https://a.example/x\nhttps://user:pass@b.example/y"));
        assert!(!any_refused("https://a.example/x\n\nhttp://nas.lan/hook"));
        assert!(!any_refused(""));
    }

    #[test]
    fn a_device_is_disconnected_after_two_missed_polls() {
        let mut seen = HashMap::new();
        let mouse = ("k".to_string(), "Mouse".to_string());
        assert!(note_presence(&mut seen, std::slice::from_ref(&mouse)).is_empty());
        assert!(note_presence(&mut seen, &[]).is_empty(), "one missed reading");
        assert!(note_presence(&mut seen, std::slice::from_ref(&mouse)).is_empty(), "back: the count resets");
        assert!(note_presence(&mut seen, &[]).is_empty());
        assert_eq!(note_presence(&mut seen, &[]), [mouse]);
        assert!(note_presence(&mut seen, &[]).is_empty(), "said once");
    }

    #[test]
    fn a_charge_is_reported_full_once_until_it_runs_down() {
        let mut sent = HashSet::new();
        assert!(note_finish(&mut sent, "k", true, false), "reached 100%");
        assert!(!note_finish(&mut sent, "k", true, false), "the cable came out: same charge");
        assert!(!note_finish(&mut sent, "k", false, false));
        assert!(!note_finish(&mut sent, "k", false, true), "ran down: re-armed, nothing sent");
        assert!(note_finish(&mut sent, "k", true, false), "the next charge");
    }

    #[test]
    fn the_event_is_sent_only_when_chosen() {
        assert!(wanted("eighty", &[], ChargeEvent::Eighty), "an older settings file");
        assert!(!wanted("eighty", &[], ChargeEvent::Full));
        assert!(!wanted("off", &[], ChargeEvent::Full));
        let events = vec!["low".to_string(), "disconnected".into()];
        assert!(wanted("off", &events, ChargeEvent::Low));
        assert!(wanted("eighty", &events, ChargeEvent::Disconnected), "the list wins over the old trigger");
        assert!(!wanted("eighty", &events, ChargeEvent::Eighty));
        let device = DeviceReading::ok(crate::devices::Brand::new("Logitech"), "PRO X2", "2.4 GHz", 80, true);
        let body = payload(ChargeEvent::Eighty, &device, 5);
        assert_eq!((body.event, body.percent, body.at_ms), ("eighty", Some(80), 5));
    }

    #[test]
    fn the_body_carries_the_public_id() {
        let mut device = DeviceReading::ok(crate::devices::Brand::new("X"), "Pad", "Bluetooth", 80, true);
        device.history_key = Some("id:bluetooth:001122334455:Mouse".into());
        let body = payload(ChargeEvent::Eighty, &device, 5);
        assert_eq!(body.id, Some(crate::api::public_device(&device).id), "the API's id");
        assert!(!crate::public_id::tests::has_address(&serde_json::to_string(&body).unwrap()));
        let gone = gone_payload("id:bluetooth:001122334455:Mouse", "Pad".into(), 5);
        assert_eq!(gone.id, body.id);
        device.product = "Bluetooth 00:11:22:33:44:55".into();
        for body in [payload(ChargeEvent::Eighty, &device, 5), gone_payload("k", device.display_name(), 5)] {
            assert!(!crate::public_id::tests::squeezed(&body.device).contains("001122334455"), "{}", body.device);
        }
    }
}
