// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery levels as Logitech G HUB knows them, from its local API.
//!
//! G HUB's agent serves a WebSocket on `127.0.0.1:9010` (subprotocol `json`)
//! that its own window uses. `GET /devices/list` names every device it has,
//! `GET /battery/<id>/state` gives that device's level. Only `GET` is ever
//! sent. This reads devices Battery Hub cannot ask itself (headsets G HUB
//! holds, models without a reader) and it never competes with G HUB for the
//! receiver. A direct HID++ reading of the same device ranks above it.
//!
//! Firmware: `GET /dfu/info {entityIds}` says whether G HUB has an update for
//! a device (state `STATE_READY`) and what blocks it (`BLOCKER_CONNECT_USB`,
//! `BLOCKER_LOW_BATTERY`); `SET /dfu/start {entityIds}` has G HUB flash it,
//! only when the user asks. G HUB does the flashing; this never writes firmware.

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
    send(socket, "GET", path, Value::Null)
}

fn send(socket: &mut Socket, verb: &str, path: &str, payload: Value) -> Option<()> {
    let request = json!({ "msgId": "", "verb": verb, "path": path, "payload": payload });
    socket.send(Message::text(request.to_string())).ok()
}

/// The next reply whose path satisfies `wanted`, skipping G HUB's own
/// broadcasts, until the deadline.
fn answer(socket: &mut Socket, deadline: Instant, wanted: impl Fn(&str) -> bool) -> Option<Value> {
    answer_to(socket, deadline, "GET", wanted)
}

fn answer_to(socket: &mut Socket, deadline: Instant, verb: &str, wanted: impl Fn(&str) -> bool) -> Option<Value> {
    while Instant::now() < deadline {
        let Ok(Message::Text(text)) = socket.read() else {
            return None;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            continue;
        };
        if value.get("verb").and_then(|v| v.as_str()) == Some(verb)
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

/// What G HUB knows about one device's firmware.
#[derive(Debug, Default, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Firmware {
    /// G HUB's id for the device, for `start_update`.
    pub entity_id: String,
    pub current: Option<String>,
    /// The version G HUB would install; set only while an update is ready.
    pub available: Option<String>,
    /// `STATE_NONE`, `STATE_READY`, `STATE_IN_PROGRESS`, ...
    pub state: String,
    /// `BLOCKER_NONE`, `BLOCKER_CONNECT_USB`, `BLOCKER_LOW_BATTERY`, ...
    pub blocker: String,
    pub release_notes: String,
    /// The receiver also has an update, flashed with the device.
    pub receiver_entity_id: Option<String>,
}

fn simple(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// G HUB's id and firmware version for the device with this product id or
/// display name; the first wireless reading may carry the receiver's id.
fn matching(list: &Value, product_id: u16, name: &str) -> Option<(String, Option<String>)> {
    let wanted = simple(name);
    let devices = list.get("deviceInfos")?.as_array()?;
    let device = devices
        .iter()
        .find(|d| d.get("pid").and_then(Value::as_u64) == Some(u64::from(product_id)))
        .or_else(|| {
            devices.iter().find(|d| {
                let shown = d.get("displayName").and_then(Value::as_str).map(simple).unwrap_or_default();
                !shown.is_empty() && !wanted.is_empty() && (shown.contains(&wanted) || wanted.contains(&shown))
            })
        })?;
    let id = device.get("id")?.as_str()?.to_string();
    let current = device.pointer("/fwInfo/0/firmwareVersion").and_then(Value::as_str).map(str::to_string);
    Some((id, current))
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The update state of `id` from a `/dfu/info` payload.
fn firmware_from(info: &Value, id: &str, current: Option<String>) -> Firmware {
    let entry = info.pointer(&format!("/infoMap/{id}")).cloned().unwrap_or_default();
    let state = text(&entry, "state");
    let ready = |e: &Value| text(e, "state") == "STATE_READY";
    let receiver = entry.get("parentEntity").filter(|parent| ready(parent)).map(|parent| text(parent, "entityId"));
    Firmware {
        entity_id: id.to_string(),
        current,
        available: Some(text(&entry, "version")).filter(|v| !v.is_empty() && ready(&entry)),
        blocker: text(&entry, "startBlocker"),
        release_notes: text(&entry, "releaseNotes"),
        receiver_entity_id: receiver.filter(|r| !r.is_empty()),
        state,
    }
}

/// The firmware state G HUB has for the device. `check` first asks G HUB to
/// look for updates now; its answer arrives on a later call. None when G HUB
/// is not running or does not have the device.
pub fn firmware(product_id: u16, name: &str, check: bool) -> Option<Firmware> {
    let mut socket = connect()?;
    let deadline = Instant::now() + ANSWER_TIMEOUT * 2;
    if check {
        send(&mut socket, "SET", "/updates/check_now", json!({}))?;
        let _ = answer_to(&mut socket, deadline, "SET", |p| p == "/updates/check_now");
    }
    get(&mut socket, "/devices/list")?;
    let list = answer(&mut socket, deadline, |p| p == "/devices/list")?;
    let (id, current) = matching(&list, product_id, name)?;
    send(&mut socket, "GET", "/dfu/info", json!({ "entityIds": [id], "includeReleaseNotes": true }))?;
    let info = answer(&mut socket, deadline, |p| p == "/dfu/info")?;
    let _ = socket.close(None);
    Some(firmware_from(&info, &id, current))
}

/// Has G HUB install the ready update of the device, and of its receiver when
/// that has one too. G HUB checks its own blockers and refuses otherwise.
pub fn start_update(product_id: u16, name: &str) -> Result<(), String> {
    let status = firmware(product_id, name, false).ok_or("G HUB is not running or does not list this device")?;
    if status.state != "STATE_READY" {
        return Err(format!("no update is ready ({})", status.state));
    }
    let mut ids = vec![status.entity_id];
    ids.extend(status.receiver_entity_id);
    let mut socket = connect().ok_or("G HUB is not running")?;
    let deadline = Instant::now() + ANSWER_TIMEOUT * 2;
    send(&mut socket, "SET", "/dfu/start", json!({ "entityIds": ids })).ok_or("G HUB did not take the request")?;
    let started = answer_to(&mut socket, deadline, "SET", |p| p == "/dfu/start");
    let _ = socket.close(None);
    started.map(|_| ()).ok_or_else(|| "G HUB refused to start the update".to_string())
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

    #[test]
    fn firmware_is_matched_by_product_id_then_name() {
        let list = json!({ "deviceInfos": [
            { "id": "dev00000000", "pid": 16573, "displayName": "PRO X2 SUPERSTRIKE",
              "fwInfo": [{ "firmwareVersion": "42.1.14" }] },
        ]});
        let found = Some(("dev00000000".to_string(), Some("42.1.14".to_string())));
        assert_eq!(matching(&list, 0x40BD, "anything"), found);
        assert_eq!(matching(&list, 0xC54D, "PRO X2 SUPERSTRIKE Wireless"), found);
        assert_eq!(matching(&list, 0xC54D, "G502"), None);
    }

    #[test]
    fn a_ready_update_names_its_version_and_receiver() {
        let info = json!({ "infoMap": { "dev00000000": {
            "entityId": "dev00000000", "state": "STATE_READY", "startBlocker": "BLOCKER_CONNECT_USB",
            "version": "42.2.3", "releaseNotes": "Fixes", "parentEntity": { "entityId": "rev0000", "state": "STATE_READY" }
        }}});
        let firmware = firmware_from(&info, "dev00000000", Some("42.1.14".into()));
        assert_eq!(firmware.available.as_deref(), Some("42.2.3"));
        assert_eq!(firmware.blocker, "BLOCKER_CONNECT_USB");
        assert_eq!(firmware.receiver_entity_id.as_deref(), Some("rev0000"));

        let none = json!({ "infoMap": { "dev00000000": { "state": "STATE_NONE", "version": "",
            "parentEntity": { "entityId": "rev0000", "state": "STATE_NONE" } }}});
        let firmware = firmware_from(&none, "dev00000000", None);
        assert_eq!((firmware.available, firmware.receiver_entity_id), (None, None));
    }

    /// `cargo test ghub_firmware_live -- --ignored --nocapture` — read-only, needs G HUB running.
    #[test]
    #[ignore]
    fn ghub_firmware_live() {
        println!("{:?}", firmware(0x40BD, "PRO X2 SUPERSTRIKE", false));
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
