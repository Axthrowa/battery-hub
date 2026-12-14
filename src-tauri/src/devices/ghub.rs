// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery levels as Logitech G HUB knows them, from its local API.
//!
//! G HUB's agent serves a WebSocket on `127.0.0.1:9010` (subprotocol `json`)
//! that its own window uses. `GET /devices/list` names every device it has,
//! `GET /battery/<id>/state` gives that device's level. Only `GET` is ever
//! sent. This reads devices Battery Hub cannot ask itself (headsets G HUB
//! holds, models without a reader) and it never competes with G HUB for the
//! receiver. A direct HID++ reading of the same device ranks above it.

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::Message;

use super::{Brand, DeviceKind, DeviceReading, RANK_DESCRIPTOR};

const ADDRESS: &str = "127.0.0.1:9010";
/// G HUB answers on the same machine in milliseconds; a closed port fails at once.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const ANSWER_TIMEOUT: Duration = Duration::from_millis(1500);

/// One device in G HUB's list that has a battery.
#[derive(Debug, PartialEq)]
struct Listed {
    id: String,
    name: String,
    kind: DeviceKind,
}

fn listed(payload: &Value) -> Vec<Listed> {
    payload["deviceInfos"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d.get("state") == Some(&"ACTIVE".into()) && d.pointer("/capabilities/hasBatteryStatus") == Some(&true.into()))
        .filter_map(|d| {
            let name = d["displayName"].as_str().filter(|n| !n.trim().is_empty())?.trim().to_string();
            let kind = match d["deviceType"].as_str() {
                Some("MOUSE") => DeviceKind::Mouse,
                Some("KEYBOARD") => DeviceKind::Keyboard,
                Some("HEADSET") => DeviceKind::Headset,
                Some("SPEAKER") => DeviceKind::Speaker,
                _ => DeviceKind::from_name(&name),
            };
            Some(Listed { id: d["id"].as_str()?.to_string(), name, kind })
        })
        .collect()
}

/// `(percent, charging, full)` from a `/battery/<id>/state` payload.
fn battery(payload: &Value) -> Option<(u8, bool, bool)> {
    if payload["isBatteryRemoved"] == true {
        return None;
    }
    let percent = u8::try_from(payload["percentage"].as_u64()?).ok().filter(|p| *p <= 100)?;
    let charging = payload["charging"] == true;
    Some((percent, charging, payload["fullyCharged"] == true))
}

fn reading(device: &Listed, (percent, charging, full): (u8, bool, bool)) -> DeviceReading {
    let mut reading = DeviceReading::ok(Brand::classify("Logitech", &device.name), &device.name, "G HUB", percent, charging)
        .ranked(RANK_DESCRIPTOR)
        .of_kind(device.kind);
    reading.full = full;
    reading
}

type Socket = tungstenite::WebSocket<TcpStream>;

fn get(socket: &mut Socket, path: &str) -> Option<()> {
    let request = json!({ "msgId": "", "verb": "GET", "path": path });
    socket.send(Message::text(request.to_string())).ok()
}

/// The next reply whose path satisfies `wanted`, skipping G HUB's own
/// broadcasts, until the deadline.
fn answer(socket: &mut Socket, deadline: Instant, wanted: impl Fn(&str) -> bool) -> Option<Value> {
    while Instant::now() < deadline {
        let Ok(Message::Text(text)) = socket.read() else {
            return None;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if value.get("verb").and_then(|v| v.as_str()) == Some("GET")
            && value.get("path").and_then(|v| v.as_str()).is_some_and(&wanted)
        {
            return (value.pointer("/result/code").and_then(|v| v.as_str()) == Some("SUCCESS"))
                .then(|| value.get("payload").cloned().unwrap_or_default());
        }
    }
    None
}

fn connect() -> Option<Socket> {
    let address: SocketAddr = ADDRESS.parse().ok()?;
    let stream = TcpStream::connect_timeout(&address, CONNECT_TIMEOUT).ok()?;
    stream.set_read_timeout(Some(ANSWER_TIMEOUT)).ok()?;
    stream.set_write_timeout(Some(ANSWER_TIMEOUT)).ok()?;
    let mut request = format!("ws://{ADDRESS}").into_client_request().ok()?;
    request.headers_mut().insert("Sec-WebSocket-Protocol", "json".parse().ok()?);
    tungstenite::client(request, stream).ok().map(|(socket, _)| socket)
}

/// Every device G HUB reports a battery for. Empty when G HUB is not running.
pub fn read_all() -> Vec<DeviceReading> {
    let Some(mut socket) = connect() else {
        return Vec::new();
    };
    let deadline = Instant::now() + ANSWER_TIMEOUT * 2;
    let devices = get(&mut socket, "/devices/list")
        .and_then(|_| answer(&mut socket, deadline, |p| p == "/devices/list"))
        .map(|payload| listed(&payload))
        .unwrap_or_default();
    let mut out = Vec::new();
    for device in &devices {
        let path = format!("/battery/{}/state", device.id);
        let level = get(&mut socket, &path).and_then(|_| answer(&mut socket, deadline, |p| p == path));
        if let Some(level) = level.as_ref().and_then(battery) {
            out.push(reading(device, level));
        }
    }
    let _ = socket.close(None);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_active_devices_with_a_battery() {
        let payload = json!({ "deviceInfos": [
            { "id": "dev00000000", "state": "ACTIVE", "deviceType": "MOUSE", "displayName": "PRO X2 SUPERSTRIKE",
              "capabilities": { "hasBatteryStatus": true } },
            { "id": "dev00000001", "state": "ACTIVE", "deviceType": "KEYBOARD", "displayName": "G915",
              "capabilities": { "hasBatteryStatus": false } },
            { "id": "dev00000002", "state": "INACTIVE", "deviceType": "HEADSET", "displayName": "G733",
              "capabilities": { "hasBatteryStatus": true } },
        ]});
        assert_eq!(
            listed(&payload),
            vec![Listed { id: "dev00000000".into(), name: "PRO X2 SUPERSTRIKE".into(), kind: DeviceKind::Mouse }]
        );
    }

    #[test]
    fn battery_state_is_read_as_g_hub_sends_it() {
        let payload = json!({ "deviceId": "dev00000000", "percentage": 82, "mileage": 89.4, "charging": false,
                              "fullyCharged": false, "isBatteryRemoved": false });
        assert_eq!(battery(&payload), Some((82, false, false)));
        assert_eq!(battery(&json!({ "percentage": 140 })), None);
        assert_eq!(battery(&json!({ "percentage": 50, "isBatteryRemoved": true })), None);
    }

    /// `cargo test ghub_live -- --ignored --nocapture` — read-only, needs G HUB running.
    #[test]
    #[ignore]
    fn ghub_live() {
        for r in read_all() {
            println!("{} {:?} {:?}% charging={} kind={:?}", r.brand_label, r.model, r.percent, r.charging, r.kind);
        }
        for r in super::super::logitech::read_all() {
            println!("HID++: {} {:?} {:?}%", r.brand_label, r.model, r.percent);
        }
        // One device read both ways is still one card.
        let snapshot = super::super::read_all_with_partial(false, |_| {});
        for d in &snapshot.devices {
            println!("card: {} {:?} {:?}% via {}", d.brand_label, d.model, d.percent, d.transport);
        }
        let logitech = snapshot.devices.iter().filter(|d| d.brand_label == "Logitech").count();
        assert!(logitech <= 1, "{logitech} Logitech cards");
    }
}
