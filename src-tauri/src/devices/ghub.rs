// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery levels as Logitech G HUB knows them, from its local API.
//!
//! G HUB's agent serves a WebSocket on `127.0.0.1:9010` (subprotocol `json`)
//! that its own window uses. `GET /devices/list` names every device it has,
//! `GET /battery/<id>/state` gives that device's level. Reading levels sends
//! only these two. This reads devices Battery Hub cannot ask itself (headsets
//! G HUB holds, models without a reader) and it never competes with G HUB for
//! the receiver. A direct HID++ reading of the same device ranks above it.
//!
//! Firmware: `GET /dfu/info {entityIds}` says whether G HUB has an update for
//! a device (state `STATE_READY`) and what blocks it (`BLOCKER_CONNECT_USB`,
//! `BLOCKER_LOW_BATTERY`). `SET /updates/check_now` has G HUB look for updates
//! when the user presses that button. `SET /dfu/start {entityIds}` has G HUB
//! flash the device, only after the user's yes in a Windows dialog
//! (`crate::firmware`). No other message is sent. G HUB does the flashing; this
//! never writes firmware. While it flashes, no Logitech device is opened from
//! here (`hid::pause`).

use std::net::{SocketAddr, TcpStream};
use std::time::{Duration, Instant};

use serde_json::{json, Value};
use tungstenite::client::IntoClientRequest;
use tungstenite::Message;

use super::hid::{self, LOGITECH_VID};
use super::{lease, Brand, DeviceKind, DeviceReading, RANK_DESCRIPTOR};

const ADDRESS: &str = "127.0.0.1:9010";
/// G HUB answers on the same machine in milliseconds; a closed port fails at once.
const CONNECT_TIMEOUT: Duration = Duration::from_millis(300);
const ANSWER_TIMEOUT: Duration = Duration::from_millis(1500);

/// How long Logitech devices are left alone after an update was started or last
/// seen running. It ends sooner when `firmware` sees the update end; nobody
/// looks with the window closed.
pub const FLASH_LIMIT: Duration = Duration::from_secs(10 * 60);
const IN_PROGRESS: &str = "STATE_IN_PROGRESS";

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
    verdict(socket, deadline, verb, wanted).flatten()
}

/// Like `answer_to`, with a refusal (`Some(None)`) told apart from silence.
fn verdict(
    socket: &mut Socket,
    deadline: Instant,
    verb: &str,
    wanted: impl Fn(&str) -> bool,
) -> Option<Option<Value>> {
    while Instant::now() < deadline {
        let Ok(Message::Text(text)) = socket.read() else {
            return None;
        };
        if let Some(reply) = reply(&text, verb, &wanted) {
            return Some(reply);
        }
    }
    None
}

/// The payload of a message that answers the request, or `Some(None)` when it
/// refuses it. `None` for any other message.
fn reply(text: &str, verb: &str, wanted: impl Fn(&str) -> bool) -> Option<Option<Value>> {
    let value = serde_json::from_str::<Value>(text).ok()?;
    let ours = value.get("verb").and_then(|v| v.as_str()) == Some(verb)
        && value.get("path").and_then(|v| v.as_str()).is_some_and(wanted);
    ours.then(|| {
        (value.pointer("/result/code").and_then(|v| v.as_str()) == Some("SUCCESS"))
            .then(|| value.get("payload").cloned().unwrap_or_default())
    })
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
    /// The name G HUB shows for it, whatever name it was asked for by.
    pub name: String,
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

impl Firmware {
    /// Whether this is the same update of the same device, receiver included.
    pub fn same_update(&self, other: &Self) -> bool {
        self.entity_id == other.entity_id
            && self.name == other.name
            && self.current == other.current
            && self.available == other.available
            && self.receiver_entity_id == other.receiver_entity_id
    }
}

fn simple(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).collect::<String>().to_ascii_lowercase()
}

/// G HUB's id, name and firmware version for the device with this product id
/// or display name; the first wireless reading may carry the receiver's id.
fn matching(list: &Value, product_id: u16, name: &str) -> Option<(String, String, Option<String>)> {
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
    Some((id, text(device, "displayName"), current))
}

fn text(value: &Value, key: &str) -> String {
    value.get(key).and_then(Value::as_str).unwrap_or_default().to_string()
}

/// The device and its receiver in a `/dfu/info` payload: their ids, and
/// whether each is being flashed. One that G HUB says nothing about is left out.
fn states(info: &Value, id: &str) -> Vec<(String, bool)> {
    let Some(entry) = info.pointer(&format!("/infoMap/{id}")) else {
        return Vec::new();
    };
    let receiver = entry.get("parentEntity").map(|parent| (text(parent, "entityId"), text(parent, "state")));
    [Some((id.to_string(), text(entry, "state"))), receiver]
        .into_iter()
        .flatten()
        .filter(|(id, state)| !id.is_empty() && !state.is_empty())
        .map(|(id, state)| (id, state == IN_PROGRESS))
        .collect()
}

/// The update state of `id` from a `/dfu/info` payload. A receiver being
/// flashed counts as the device's own update, so the window goes on looking.
fn firmware_from(info: &Value, id: &str, name: String, current: Option<String>) -> Firmware {
    let entry = info.pointer(&format!("/infoMap/{id}")).cloned().unwrap_or_default();
    let state = text(&entry, "state");
    let ready = |e: &Value| text(e, "state") == "STATE_READY";
    let receiver = entry.get("parentEntity").filter(|parent| ready(parent)).map(|parent| text(parent, "entityId"));
    Firmware {
        entity_id: id.to_string(),
        name,
        current,
        available: Some(text(&entry, "version")).filter(|v| !v.is_empty() && ready(&entry)),
        blocker: text(&entry, "startBlocker"),
        release_notes: text(&entry, "releaseNotes"),
        receiver_entity_id: receiver.filter(|r| !r.is_empty()),
        state: if states(info, id).iter().any(|(_, running)| *running) { IN_PROGRESS.into() } else { state },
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
    let (id, shown, current) = matching(&list, product_id, name)?;
    send(&mut socket, "GET", "/dfu/info", json!({ "entityIds": [id], "includeReleaseNotes": true }))?;
    let info = answer(&mut socket, deadline, |p| p == "/dfu/info")?;
    let _ = socket.close(None);
    for (entity, running) in states(&info, &id) {
        hid::follow_update(LOGITECH_VID, &entity, running, FLASH_LIMIT);
    }
    Some(firmware_from(&info, &id, shown, current))
}

/// Whether G HUB names a reason not to start, one this app does not know
/// included.
pub fn blocked(blocker: &str) -> bool {
    !matches!(blocker, "" | "BLOCKER_NONE" | "BLOCKER_INVALID")
}

/// What came of asking G HUB to start an update.
enum Start {
    Started,
    Not(&'static str),
    /// Asked, but no answer came in time.
    Unanswered,
}

fn ask_to_start(ids: &[String]) -> Start {
    let Some(mut socket) = connect() else {
        return Start::Not("G HUB is not running");
    };
    let deadline = Instant::now() + ANSWER_TIMEOUT * 2;
    if send(&mut socket, "SET", "/dfu/start", json!({ "entityIds": ids })).is_none() {
        return Start::Not("G HUB did not take the request");
    }
    let verdict = verdict(&mut socket, deadline, "SET", |p| p == "/dfu/start");
    let _ = socket.close(None);
    match verdict {
        Some(Some(_)) => Start::Started,
        Some(None) => Start::Not("G HUB refused to start the update"),
        None => Start::Unanswered,
    }
}

/// `start` the updates with the vendor's devices left alone and nobody in the
/// middle of a conversation with one. The pause outlives this only when an
/// update runs, or may.
fn start_paused(vendor_id: u16, updates: &[String], wait: Duration, start: impl FnOnce() -> Start) -> Result<(), String> {
    // A pause from before is another update's, or an earlier try at this one.
    // Failing here does not mean that one is not running.
    let earlier = hid::pause(vendor_id, updates, FLASH_LIMIT);
    let outcome = if lease::wait_until_idle(vendor_id, wait) {
        start()
    } else {
        Start::Not("a device is still being read; try again in a moment")
    };
    match outcome {
        Start::Started => Ok(()),
        Start::Not(why) => {
            hid::restore_pause(vendor_id, earlier);
            Err(why.into())
        }
        Start::Unanswered => {
            Err("G HUB did not answer, so it is not known whether the update started; look in G HUB before trying again".into())
        }
    }
}

/// The update G HUB can install on the device now. An error while it has none
/// or names a blocker.
pub fn ready_update(product_id: u16, name: &str) -> Result<Firmware, String> {
    ready(firmware(product_id, name, false))
}

fn ready(status: Option<Firmware>) -> Result<Firmware, String> {
    let status = status.ok_or("G HUB is not running or does not list this device")?;
    if status.state != "STATE_READY" {
        return Err(format!("no update is ready ({})", status.state));
    }
    if blocked(&status.blocker) {
        return Err(format!("G HUB cannot start the update now ({})", status.blocker));
    }
    Ok(status)
}

/// Has G HUB install this update of the device, and of its receiver when that
/// has one too. One at a time, which the caller sees to: a second one that
/// overlaps would have its pause lifted when the first does not happen.
pub fn start_update(update: &Firmware) -> Result<(), String> {
    let ids: Vec<String> = std::iter::once(&update.entity_id).chain(&update.receiver_entity_id).cloned().collect();
    start_paused(LOGITECH_VID, &ids, lease::WAIT, || ask_to_start(&ids))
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
        let found = Some(("dev00000000".to_string(), "PRO X2 SUPERSTRIKE".to_string(), Some("42.1.14".to_string())));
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
        let firmware = firmware_from(&info, "dev00000000", "G502".into(), Some("42.1.14".into()));
        assert_eq!((firmware.name.as_str(), firmware.available.as_deref()), ("G502", Some("42.2.3")));
        assert_eq!(firmware.blocker, "BLOCKER_CONNECT_USB");
        assert_eq!(firmware.receiver_entity_id.as_deref(), Some("rev0000"));

        let none = json!({ "infoMap": { "dev00000000": { "state": "STATE_NONE", "version": "",
            "parentEntity": { "entityId": "rev0000", "state": "STATE_NONE" } }}});
        let firmware = firmware_from(&none, "dev00000000", "G502".into(), None);
        assert_eq!((firmware.available, firmware.receiver_entity_id), (None, None));
    }

    #[test]
    fn a_blocked_update_is_not_started() {
        assert!(blocked("BLOCKER_LOW_BATTERY") && blocked("BLOCKER_CONNECT_USB") && blocked("BLOCKER_NEW_KIND"));
        assert!(!blocked("BLOCKER_NONE") && !blocked("BLOCKER_INVALID") && !blocked(""));

        let status = |state: &str, blocker: &str| {
            Some(Firmware { state: state.into(), blocker: blocker.into(), ..Default::default() })
        };
        assert!(ready(status("STATE_READY", "BLOCKER_NONE")).is_ok());
        assert_eq!(ready(None), Err("G HUB is not running or does not list this device".into()));
        assert_eq!(ready(status("STATE_NONE", "")), Err("no update is ready (STATE_NONE)".into()));
        assert_eq!(
            ready(status("STATE_READY", "BLOCKER_LOW_BATTERY")),
            Err("G HUB cannot start the update now (BLOCKER_LOW_BATTERY)".into())
        );
    }

    #[test]
    fn a_refusal_is_told_apart_from_other_messages() {
        let answer = |text| reply(text, "SET", |p| p == "/dfu/start");
        assert_eq!(answer(r#"{"verb":"SET","path":"/dfu/start","result":{"code":"SUCCESS"},"payload":7}"#), Some(Some(json!(7))));
        assert_eq!(answer(r#"{"verb":"SET","path":"/dfu/start","result":{"code":"INVALID_STATE"}}"#), Some(None));
        for other in [
            r#"{"verb":"BROADCAST","path":"/dfu/start","result":{"code":"SUCCESS"}}"#,
            r#"{"verb":"SET","path":"/dfu/info","result":{"code":"SUCCESS"}}"#,
            "not json",
        ] {
            assert_eq!(answer(other), None, "{other}");
        }
    }

    /// The pauses are global, so each case pauses a vendor id of its own.
    #[test]
    fn only_a_start_that_surely_did_not_happen_ends_the_pause() {
        let ids = ["dev1".to_string()];
        let idle = Duration::ZERO;
        let start = |vendor, outcome: Start| start_paused(vendor, &ids, idle, || outcome);
        assert_eq!(start(0xFE21, Start::Started), Ok(()));
        assert!(hid::vendor_paused(0xFE21));

        assert_eq!(start(0xFE22, Start::Not("G HUB is not running")), Err("G HUB is not running".into()));
        assert!(!hid::vendor_paused(0xFE22));

        let unknown = start(0xFE23, Start::Unanswered).unwrap_err();
        assert!(unknown.contains("not known whether the update started"), "{unknown}");
        assert!(hid::vendor_paused(0xFE23), "G HUB may be flashing");
        // Trying again and being refused says nothing about the first one.
        assert!(start(0xFE23, Start::Not("G HUB refused to start the update")).is_err());
        assert!(hid::vendor_paused(0xFE23));
    }

    #[test]
    fn a_refused_start_does_not_keep_the_pause_of_another_update() {
        let vendor = 0xFE25;
        hid::follow_update(vendor, "a", true, FLASH_LIMIT);
        assert!(start_paused(vendor, &["b".into()], Duration::ZERO, || Start::Not("refused")).is_err());
        assert!(hid::vendor_paused(vendor), "the other one is still being flashed");
        hid::follow_update(vendor, "a", false, FLASH_LIMIT);
        assert!(!hid::vendor_paused(vendor));
    }

    #[test]
    fn nothing_is_sent_while_a_conversation_is_still_running() {
        let _held = lease::acquire("vid_fe24&pid_0001".into(), Duration::from_secs(1)).unwrap();
        let mut sent = false;
        let result = start_paused(0xFE24, &["dev1".into()], Duration::from_millis(10), || {
            sent = true;
            Start::Started
        });
        assert!(result.is_err() && !sent);
        assert!(!hid::vendor_paused(0xFE24));
    }

    #[test]
    fn a_receiver_being_flashed_counts_as_an_update_in_progress() {
        let info = |device: &str, receiver: &str| json!({ "infoMap": { "dev1": {
            "state": device, "parentEntity": { "entityId": "rev0", "state": receiver } }}});
        let states = |info: &Value| states(info, "dev1");
        assert_eq!(
            states(&info("STATE_NONE", "STATE_IN_PROGRESS")),
            [("dev1".to_string(), false), ("rev0".to_string(), true)]
        );
        assert_eq!(states(&json!({ "infoMap": { "dev1": { "state": "STATE_IN_PROGRESS" } } })), [("dev1".to_string(), true)]);
        assert_eq!(states(&json!({})), [], "no answer about a device is not an end of its update");
        assert_eq!(firmware_from(&info("STATE_NONE", "STATE_IN_PROGRESS"), "dev1", "G502".into(), None).state, IN_PROGRESS);
        assert_eq!(firmware_from(&info("STATE_READY", "STATE_READY"), "dev1", "G502".into(), None).state, "STATE_READY");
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
