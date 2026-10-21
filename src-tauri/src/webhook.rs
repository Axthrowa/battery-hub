// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A charge event sent to an address the user chose: a Home Assistant
//! webhook, a Tuya or Shelly bridge, anything that can switch a smart plug
//! off when a device reaches 80% or full. Battery Hub cannot stop a charge
//! itself; the plug can.
//!
//! Only the user's own URL is called, only over http(s), and on its own
//! thread with a short timeout, so a dead endpoint never holds up the poll.

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use serde::Serialize;

use crate::devices::DeviceReading;
use crate::{LockExt, Shared};

const TIMEOUT: Duration = Duration::from_secs(10);
const MAX_URL: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChargeEvent {
    Eighty,
    Full,
}

impl ChargeEvent {
    fn name(self) -> &'static str {
        match self {
            ChargeEvent::Eighty => "eighty",
            ChargeEvent::Full => "full",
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

/// An http(s) address with a host and no spaces; anything else is not called.
pub(crate) fn valid_url(url: &str) -> bool {
    let url = url.trim();
    if url.len() > MAX_URL || url.chars().any(char::is_whitespace) {
        return false;
    }
    let rest = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://"));
    rest.is_some_and(|rest| {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        !host.is_empty() && !host.contains('@')
    })
}

/// Whether the user asked for this event: "eighty" fires at 80% and "full" at
/// a finished charge.
pub(crate) fn wanted(trigger: &str, event: ChargeEvent) -> bool {
    trigger == event.name()
}

pub(crate) fn payload(event: ChargeEvent, device: &DeviceReading, at_ms: u64) -> Payload {
    Payload {
        app: "battery-hub",
        event: event.name(),
        device: device.display_name(),
        id: device.history_key.clone(),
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
    let client = reqwest::blocking::Client::builder()
        .timeout(TIMEOUT)
        .redirect(reqwest::redirect::Policy::none())
        .user_agent(format!("BatteryHub/{}", env!("CARGO_PKG_VERSION")))
        .build()
        .map_err(|e| e.to_string())?;
    let response = client.post(url).json(body).send().map_err(|e| e.to_string())?;
    if response.status().is_success() {
        Ok(())
    } else {
        Err(format!("The endpoint answered {}.", response.status()))
    }
}

/// Send the event if the user set an address for it. Runs on its own thread.
pub(crate) fn fire(shared: &Shared, event: ChargeEvent, device: &DeviceReading) {
    let (url, trigger) = {
        let alerts = shared.alerts.locked();
        (alerts.webhook_url.trim().to_string(), alerts.webhook_trigger.clone())
    };
    if !wanted(&trigger, event) || !valid_url(&url) {
        return;
    }
    let body = payload(event, device, crate::now_ms());
    std::thread::spawn(move || match post(&url, &body) {
        Ok(()) => crate::devices::diagnostics::emit_line(&format!("[webhook] {} sent for {}", body.event, body.device)),
        Err(err) => crate::devices::diagnostics::emit_line(&format!("[webhook] {} failed: {err}", body.event)),
    });
}

/// Settings → Alerts → "Send a test": a made-up event to the address typed.
#[tauri::command(async)]
pub(crate) fn test_webhook(url: String) -> Result<(), String> {
    if !valid_url(&url) {
        return Err("Enter an http:// or https:// address.".into());
    }
    let body = Payload {
        app: "battery-hub",
        event: "test",
        device: "Battery Hub".into(),
        id: None,
        percent: Some(80),
        at_ms: crate::now_ms(),
    };
    post(url.trim(), &body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_plain_http_addresses_are_called() {
        assert!(valid_url("http://homeassistant.local:8123/api/webhook/battery"));
        assert!(valid_url("https://example.com/hook?x=1"));
        assert!(!valid_url("ftp://example.com/x"));
        assert!(!valid_url("http:// example.com"));
        assert!(!valid_url("http://"));
        assert!(!valid_url("http://user:pass@example.com/x"), "no credentials in the address");
        assert!(!valid_url(&format!("https://example.com/{}", "a".repeat(600))));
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
        assert!(wanted("eighty", ChargeEvent::Eighty));
        assert!(!wanted("eighty", ChargeEvent::Full));
        assert!(!wanted("off", ChargeEvent::Full));
        let device = DeviceReading::ok(crate::devices::Brand::new("Logitech"), "PRO X2", "2.4 GHz", 80, true);
        let body = payload(ChargeEvent::Eighty, &device, 5);
        assert_eq!((body.event, body.percent, body.at_ms), ("eighty", Some(80), 5));
    }
}
