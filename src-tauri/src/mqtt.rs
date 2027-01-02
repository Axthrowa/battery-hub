// Copyright (c) 2026 AxthrowA. All rights reserved.
//! MQTT with Home Assistant discovery: Home Assistant on another machine finds
//! each device as a battery sensor and a charging sensor by itself.
//!
//! - Off by default; on once a broker host is set in Settings.
//! - The password lives in Credential Manager (`push::Secret::MqttPassword`).
//! - Without TLS only a local-network broker is called (`plain_allowed`), and
//!   Settings warns about it.
//! - MQTT 3.1.1, QoS 0, retained. Each send connects, publishes and leaves,
//!   so nothing stays open; `expire_after` marks a device unavailable when the
//!   PC stops sending.
//! - Device ids are the API's persistent `id` (`api::public_device`). Up to
//!   0.6 that was the key itself; what this install retained under such an id
//!   is emptied once, so Home Assistant drops the old entities (`Cleanup`).

use crate::api::PublicState;
use crate::public_id::public_key_of;
use crate::{LockExt, Shared};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use tauri::AppHandle;

const TIMEOUT: Duration = Duration::from_secs(10);
/// A state is resent at least this often, well inside `EXPIRE_AFTER_S`.
const REFRESH: Duration = Duration::from_secs(5 * 60);
const EXPIRE_AFTER_S: u32 = 15 * 60;
const PREFIX: &str = "battery-hub";

/// A topic and its retained payload.
type Message = (String, Vec<u8>);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Broker {
    pub(crate) host: String,
    pub(crate) port: u16,
    pub(crate) tls: bool,
    pub(crate) user: String,
}

fn broker(shared: &Shared) -> Option<Broker> {
    let alerts = shared.alerts.locked();
    let host = alerts.mqtt_host.trim();
    (!host.is_empty()).then(|| Broker {
        host: host.to_string(),
        port: if alerts.mqtt_port == 0 { if alerts.mqtt_tls { 8883 } else { 1883 } } else { alerts.mqtt_port },
        tls: alerts.mqtt_tls,
        user: alerts.mqtt_user.trim().to_string(),
    })
}

/// A broker host on this network (`net::private_host`). Anything else needs TLS.
fn plain_allowed(host: &str) -> bool {
    crate::net::private_host(host)
}

fn valid_host(host: &str) -> bool {
    !host.is_empty()
        && host.len() <= 253
        && host.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | ':' | '[' | ']'))
}

// --- packets -------------------------------------------------------------------

fn remaining_length(mut len: usize, out: &mut Vec<u8>) {
    loop {
        let mut byte = (len % 128) as u8;
        len /= 128;
        if len > 0 {
            byte |= 0x80;
        }
        out.push(byte);
        if len == 0 {
            break;
        }
    }
}

fn string(text: &[u8], out: &mut Vec<u8>) {
    out.extend_from_slice(&(text.len().min(u16::MAX as usize) as u16).to_be_bytes());
    out.extend_from_slice(&text[..text.len().min(u16::MAX as usize)]);
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let mut out = vec![kind];
    remaining_length(body.len(), &mut out);
    out.extend_from_slice(body);
    out
}

fn connect_packet(client_id: &str, user: &str, password: Option<&str>) -> Vec<u8> {
    let mut body = Vec::new();
    string(b"MQTT", &mut body);
    body.push(4); // 3.1.1
    let mut flags = 0x02; // clean session
    if !user.is_empty() {
        flags |= 0x80;
        if password.is_some() {
            flags |= 0x40;
        }
    }
    body.push(flags);
    body.extend_from_slice(&60u16.to_be_bytes());
    string(client_id.as_bytes(), &mut body);
    if !user.is_empty() {
        string(user.as_bytes(), &mut body);
        if let Some(password) = password {
            string(password.as_bytes(), &mut body);
        }
    }
    packet(0x10, &body)
}

fn publish_packet(topic: &str, payload: &[u8]) -> Vec<u8> {
    let mut body = Vec::new();
    string(topic.as_bytes(), &mut body);
    body.extend_from_slice(payload);
    packet(0x31, &body) // PUBLISH, QoS 0, retain
}

// --- Home Assistant discovery -------------------------------------------------------

/// A topic- and id-safe form of the API's device id.
fn object_id(id: &str) -> String {
    let mut out = String::new();
    for c in id.chars() {
        match c {
            _ if c.is_ascii_alphanumeric() => out.push(c.to_ascii_lowercase()),
            // Its number, so that "Мышь" and "Плей" are not the same four underscores.
            _ if c.is_alphanumeric() => out.push_str(&format!("{:x}", u32::from(c))),
            _ => out.push('_'),
        }
    }
    out.truncate(96);
    out
}

/// Where a device's retained messages go: the discovery config of its battery
/// and charging sensors, then its state.
fn topics(object: &str) -> [String; 3] {
    [
        format!("homeassistant/sensor/battery_hub_{object}/battery/config"),
        format!("homeassistant/binary_sensor/battery_hub_{object}/charging/config"),
        format!("{PREFIX}/{object}/state"),
    ]
}

/// What 0.6 may have left on the broker: the topics of ids that are other ones
/// now. Worked out once, on the start that stored this install's first salt,
/// and kept in the session store until it was sent, so no other broker and no
/// device that came later is ever part of it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Cleanup {
    host: String,
    objects: Vec<String>,
}

/// The session store's key for the `Cleanup`; `false` once there is none. A lost
/// entry means none too: only a first salt starts one.
const CLEANUP_KEY: &str = "mqttOldTopics";

/// `host` is the broker set up now, `known` the keys of every device in this
/// install's history. A new install has no history, so nothing to clean up.
fn cleanup_for<'a>(host: &str, known: impl Iterator<Item = &'a str>) -> Option<Cleanup> {
    let objects: BTreeSet<String> = known.filter(|key| public_key_of(key) != *key).map(object_id).collect();
    (!host.is_empty() && !objects.is_empty()).then(|| Cleanup { host: host.to_string(), objects: objects.into_iter().collect() })
}

/// What to store under `CLEANUP_KEY` on a start that finds `marker` there, if
/// anything.
fn first_marker(first_salt: bool, marker: Option<Value>, host: &str, known: &[String]) -> Option<Value> {
    (first_salt && marker.is_none()).then(|| {
        cleanup_for(host, known.iter().map(String::as_str)).map_or(false.into(), |cleanup| serde_json::json!(cleanup))
    })
}

/// On start, once the settings and the history are loaded and before the first
/// poll adds to them.
pub(crate) fn note_old_topics(app: &AppHandle, shared: &Shared) {
    let first_salt = crate::public_id::first_salt();
    let host = shared.alerts.locked().mqtt_host.trim().to_string();
    let mut known: Vec<String> = shared.samples.locked().all().keys().cloned().collect();
    known.extend(shared.charge_history.locked().keys().cloned());
    if let Some(marker) = first_marker(first_salt, crate::store::session_value(app, CLEANUP_KEY), &host, &known) {
        crate::store::session_set(app, CLEANUP_KEY, marker);
    }
}

/// An empty retained payload removes the message, and with a discovery config
/// the entity in Home Assistant.
fn emptied(object: &str) -> [Message; 3] {
    topics(object).map(|topic| (topic, Vec::new()))
}

/// Every retained message one state makes: per device, the discovery config
/// of its battery and charging sensors, then its state.
fn messages(state: &PublicState) -> Vec<Message> {
    let mut out = Vec::new();
    for device in &state.devices {
        let object = object_id(&device.id);
        let [battery_topic, charging_topic, state_topic] = topics(&object);
        let identity = serde_json::json!({
            "identifiers": [format!("battery_hub_{object}")],
            "name": device.name,
            "manufacturer": device.brand,
        });
        let battery = serde_json::json!({
            "name": "Battery",
            "unique_id": format!("battery_hub_{object}_battery"),
            "state_topic": state_topic,
            "value_template": "{{ value_json.percent }}",
            "unit_of_measurement": "%",
            "device_class": "battery",
            "state_class": "measurement",
            "expire_after": EXPIRE_AFTER_S,
            "device": identity,
        });
        let charging = serde_json::json!({
            "name": "Charging",
            "unique_id": format!("battery_hub_{object}_charging"),
            "state_topic": state_topic,
            "value_template": "{{ 'ON' if value_json.charging else 'OFF' }}",
            "device_class": "battery_charging",
            "expire_after": EXPIRE_AFTER_S,
            "device": identity,
        });
        out.push((battery_topic, battery.to_string().into_bytes()));
        out.push((charging_topic, charging.to_string().into_bytes()));
        // `percent` is null when the level cannot be read; HA then shows
        // "unknown", never a made-up number.
        let value = serde_json::json!({ "percent": device.percent, "charging": device.charging });
        out.push((state_topic, value.to_string().into_bytes()));
    }
    out
}

// --- sending ---------------------------------------------------------------------

trait Stream: Read + Write {}
impl<T: Read + Write> Stream for T {}

/// The first address that answers: a name often has an IPv6 one too, and the
/// broker may listen on the other only.
fn connect(addresses: impl Iterator<Item = SocketAddr>) -> Result<TcpStream, String> {
    let mut failed = "The broker address does not resolve.".to_string();
    for address in addresses {
        match TcpStream::connect_timeout(&address, TIMEOUT) {
            Ok(tcp) => return Ok(tcp),
            Err(err) => failed = err.to_string(),
        }
    }
    Err(failed)
}

fn open(broker: &Broker) -> Result<Box<dyn Stream>, String> {
    if !valid_host(&broker.host) {
        return Err("The broker address is not a host name or IP address.".into());
    }
    if !broker.tls && !plain_allowed(&broker.host) {
        return Err("Without TLS only a broker on this network is allowed.".into());
    }
    crate::net::allowed()?;
    let tcp = connect((broker.host.as_str(), broker.port).to_socket_addrs().map_err(|e| e.to_string())?)?;
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    if !broker.tls {
        return Ok(Box::new(tcp));
    }
    let connector = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let tls = connector.connect(&broker.host, tcp).map_err(|e| e.to_string())?;
    Ok(Box::new(tls))
}

/// A name of its own for each connection: a broker drops the older of two with
/// the same one. At most 23 characters, which every broker takes.
fn client_id() -> String {
    use std::hash::{BuildHasher, RandomState};
    format!("battery-hub-{:08x}", RandomState::new().hash_one(0) as u32)
}

fn send(broker: &Broker, messages: &[Message]) -> Result<(), String> {
    let mut stream = open(broker)?;
    let password = crate::push::read_secret(crate::push::Secret::MqttPassword);
    stream
        .write_all(&connect_packet(&client_id(), &broker.user, password.as_deref()))
        .map_err(|e| e.to_string())?;
    let mut ack = [0u8; 4];
    stream.read_exact(&mut ack).map_err(|e| e.to_string())?;
    match ack {
        [0x20, 0x02, _, 0] => {}
        [0x20, 0x02, _, 4 | 5] => return Err("The broker refused the user name or password.".into()),
        [0x20, 0x02, _, code] => return Err(format!("The broker refused the connection (code {code}).")),
        _ => return Err("That is not an MQTT broker.".into()),
    }
    for (topic, payload) in messages {
        stream.write_all(&publish_packet(topic, payload)).map_err(|e| e.to_string())?;
    }
    let _ = stream.write_all(&[0xE0, 0x00]);
    let _ = stream.flush();
    Ok(())
}

/// What went out last and to which broker, and the cleanup still to be sent.
struct Outbox {
    last: Option<(Broker, Vec<Message>, Instant)>,
    cleanup: Option<Cleanup>,
}

impl Outbox {
    /// Send `next` to `broker` unless it was just sent, behind the cleanup when
    /// that broker is still owed it. `cleaned` runs once the cleanup went out.
    fn offer(
        &mut self,
        broker: &Broker,
        next: Vec<Message>,
        send: impl FnOnce(&[Message]) -> Result<(), String>,
        cleaned: impl FnOnce(),
    ) -> Result<(), String> {
        let old = self.cleanup.as_ref().filter(|old| old.host == broker.host);
        let fresh = self
            .last
            .as_ref()
            .is_some_and(|(to, sent, at)| to == broker && *sent == next && at.elapsed() < REFRESH);
        if fresh && old.is_none() {
            return Ok(());
        }
        let mut outgoing: Vec<Message> = old.iter().flat_map(|old| &old.objects).flat_map(|object| emptied(object)).collect();
        outgoing.extend_from_slice(&next);
        let owed = old.is_some();
        send(&outgoing)?;
        if owed {
            self.cleanup = None;
            cleaned();
        }
        self.last = Some((broker.clone(), next, Instant::now()));
        Ok(())
    }
}

fn worker(app: AppHandle, shared: Arc<Shared>) -> SyncSender<PublicState> {
    let (tx, rx) = sync_channel::<PublicState>(1);
    let _ = std::thread::Builder::new().name("mqtt".into()).spawn(move || {
        let cleanup = crate::store::session_value(&app, CLEANUP_KEY).and_then(|value| serde_json::from_value(value).ok());
        let mut outbox = Outbox { last: None, cleanup };
        for state in rx {
            let Some(broker) = broker(&shared) else { continue };
            let cleaned = || crate::store::session_set(&app, CLEANUP_KEY, false.into());
            if let Err(err) = outbox.offer(&broker, messages(&state), |messages| send(&broker, messages), cleaned) {
                crate::devices::diagnostics::emit_line(&format!("[mqtt] not sent: {err}"));
            }
        }
    });
    tx
}

/// After each poll: hand the state to the sender, which drops it while the
/// previous one is still on its way.
pub(crate) fn publish(app: &AppHandle, shared: &Arc<Shared>, state: PublicState) {
    if broker(shared).is_none() {
        return;
    }
    static TX: OnceLock<Mutex<SyncSender<PublicState>>> = OnceLock::new();
    let tx = TX.get_or_init(|| Mutex::new(worker(app.clone(), shared.clone())));
    if let Ok(tx) = tx.lock() {
        let _ = tx.try_send(state);
    }
}

/// Settings → Send test: connect with the saved settings and publish now.
#[tauri::command]
pub(crate) async fn test_mqtt(state: tauri::State<'_, Arc<Shared>>) -> Result<usize, String> {
    let shared = state.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        let broker = broker(&shared).ok_or("Enter the broker address first.")?;
        let snapshot = shared.last_snapshot.locked().clone();
        let next = snapshot.as_ref().map(crate::api::public_state).map(|s| messages(&s)).unwrap_or_default();
        send(&broker, &next)?;
        Ok(next.len() / 3)
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_mqtt_only_on_this_network() {
        for host in ["192.168.1.10", "10.0.0.2", "127.0.0.1", "homeassistant", "ha.local", "nas.lan", "[fd00::1]"] {
            assert!(plain_allowed(host), "{host}");
        }
        for host in ["8.8.8.8", "134744072", "broker.hivemq.com", "example.org", "[2001:db8::1]"] {
            assert!(!plain_allowed(host), "{host}");
        }
        assert!(!valid_host("a b") && !valid_host("x/y") && valid_host("ha.local"));
    }

    #[test]
    fn a_broker_on_the_second_address_is_reached() {
        let closed = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap();
        let broker = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let open = broker.local_addr().unwrap();
        assert_eq!(connect([closed, open].into_iter()).unwrap().peer_addr().unwrap(), open);
        assert!(connect([closed].into_iter()).is_err());
        assert!(connect(std::iter::empty()).is_err());
    }

    #[test]
    fn packets_follow_mqtt_3_1_1() {
        let mut len = Vec::new();
        remaining_length(321, &mut len);
        assert_eq!(len, [0xC1, 0x02]);
        let connect = connect_packet("id", "u", Some("p"));
        assert_eq!(
            connect,
            [0x10, 20, 0, 4, b'M', b'Q', b'T', b'T', 4, 0xC2, 0, 60, 0, 2, b'i', b'd', 0, 1, b'u', 0, 1, b'p']
        );
        assert_eq!(connect_packet("id", "", Some("p"))[9], 0x02, "no password without a user");
        assert_eq!(publish_packet("t", b"x"), [0x31, 4, 0, 1, b't', b'x']);
    }

    #[test]
    fn home_assistant_finds_each_device_and_no_level_is_made_up() {
        let state = PublicState {
            schema: 1,
            app: "battery-hub",
            version: "0",
            updated_at: 0,
            lowest: None,
            devices: vec![crate::api::PublicDevice {
                id: "model:logitech:pro x".into(),
                name: "Logitech PRO X".into(),
                brand: "Logitech".into(),
                kind: crate::devices::DeviceKind::Mouse,
                connected: true,
                percent: None,
                charging: false,
                full: false,
                low: false,
                low_threshold: 20,
                estimated_minutes_left: None,
                transport: "2.4 GHz".into(),
                firmware: None,
                confidence: None,
            }],
        };
        let out = messages(&state);
        assert_eq!(out.len(), 3);
        assert_eq!(out[0].0, "homeassistant/sensor/battery_hub_model_logitech_pro_x/battery/config");
        assert_eq!(out[2].0, "battery-hub/model_logitech_pro_x/state");
        assert_eq!(String::from_utf8(out[2].1.clone()).unwrap(), r#"{"charging":false,"percent":null}"#);
    }

    #[test]
    fn names_in_other_letters_get_topics_of_their_own() {
        assert_eq!(object_id("model:logitech:PRO X"), "model_logitech_pro_x");
        assert_ne!(object_id("model:device:мышь"), object_id("model:device:плей"));
        assert!(object_id("model:device:kulaklık2").is_ascii());
    }

    #[test]
    fn no_topic_or_payload_holds_an_address() {
        use crate::devices::{Brand, DeviceReading, DeviceSnapshot};
        let paired = DeviceReading::ok(Brand::new("X"), "Pad", "Bluetooth", 40, false).identified_as("bluetooth:001122334455", "", "");
        let mut unnamed = DeviceReading::ok(Brand::new("X"), "Bluetooth 00:11:22:33:44:55", "Bluetooth", 40, false);
        unnamed.history_key = Some("model:x:bluetooth001122334455".into());
        let snapshot = DeviceSnapshot { primary: (&paired).into(), devices: vec![paired, unnamed], online: vec![], updated_at_ms: 5 };
        let out = messages(&crate::api::public_state(&snapshot));
        assert_eq!(out.len(), 6);
        for (topic, payload) in out {
            let text = format!("{topic} {}", String::from_utf8(payload).unwrap());
            assert!(!crate::public_id::tests::squeezed(&text).contains("001122334455"), "{text}");
        }
    }

    #[test]
    fn the_cleanup_covers_the_known_devices_whose_id_changed() {
        let old = "id:bluetooth:001122334455:Mouse";
        let known = [old, "model:logitech:prox2", old, "id:windows-system-battery:Device", "model:x:pad665544332211", "id:receiver:046d:c54d:container:00112233445566aa:Mouse"];
        let cleanup = cleanup_for("ha.local", known.into_iter()).unwrap();
        assert_eq!(cleanup.host, "ha.local");
        assert_eq!(cleanup.objects, ["id_bluetooth_001122334455_mouse", "model_x_pad665544332211"]);
        assert_eq!(cleanup_for("", known.into_iter()), None, "no broker was set up");
        assert_eq!(cleanup_for("ha.local", std::iter::empty()), None, "a new install");
        assert_eq!(cleanup_for("ha.local", ["model:logitech:prox2"].into_iter()), None, "no id changed");
        // How it is kept between starts, and what stands for "none".
        assert_eq!(serde_json::from_value::<Cleanup>(serde_json::json!(cleanup)).unwrap(), cleanup);
        assert!(serde_json::from_value::<Cleanup>(false.into()).is_err());
    }

    #[test]
    fn only_the_start_that_stored_the_first_salt_notes_a_cleanup() {
        let known = ["id:bluetooth:001122334455:Mouse".to_string()];
        let owed = serde_json::json!({ "host": "ha.local", "objects": ["id_bluetooth_001122334455_mouse"] });
        assert_eq!(first_marker(true, None, "ha.local", &known), Some(owed.clone()));
        assert_eq!(first_marker(true, None, "ha.local", &[]), Some(false.into()), "a new install");
        assert_eq!(first_marker(true, None, "", &known), Some(false.into()), "no broker was set up");
        for (first_salt, marker) in [
            // A lost session store, or a salt that `--json` made first.
            (false, None),
            (false, Some(Value::Bool(false))),
            (false, Some(owed.clone())),
            (true, Some(Value::Bool(false))),
            (true, Some(owed)),
        ] {
            assert_eq!(first_marker(first_salt, marker.clone(), "other.local", &known), None, "{first_salt} {marker:?}");
        }
    }

    fn at(host: &str, port: u16) -> Broker {
        Broker { host: host.into(), port, tls: false, user: String::new() }
    }

    #[test]
    fn a_new_broker_gets_the_state_at_once() {
        let mut outbox = Outbox { last: None, cleanup: None };
        let state = || vec![("battery-hub/x/state".to_string(), vec![1])];
        let sent = std::cell::Cell::new(0);
        for (broker, expected) in [(at("a", 1883), 1), (at("a", 1883), 1), (at("b", 1883), 2), (at("b", 8883), 3)] {
            let ok = |_: &[Message]| {
                sent.set(sent.get() + 1);
                Ok(())
            };
            assert_eq!(outbox.offer(&broker, state(), ok, || {}), Ok(()));
            assert_eq!(sent.get(), expected, "{broker:?}");
        }
    }

    #[test]
    fn two_connections_do_not_share_a_client_id() {
        let (one, two) = (client_id(), client_id());
        assert_ne!(one, two);
        assert!(one.len() <= 23 && one.starts_with("battery-hub-"));
    }

    #[test]
    fn the_cleanup_is_sent_once_and_to_its_own_broker_only() {
        let cleanup = Cleanup { host: "ha.local".into(), objects: vec!["id_bluetooth_001122334455_mouse".into()] };
        let mut outbox = Outbox { last: None, cleanup: Some(cleanup) };
        let state = |level: u8| vec![("battery-hub/x/state".to_string(), vec![level])];
        let sent = std::cell::RefCell::new(Vec::new());
        let ok = |messages: &[Message]| {
            *sent.borrow_mut() = messages.to_vec();
            Ok(())
        };
        let cleared = std::cell::Cell::new(0);
        let clear = || cleared.set(cleared.get() + 1);
        let (ha, other) = (at("ha.local", 1883), at("other.local", 1883));

        assert_eq!(outbox.offer(&other, state(1), ok, clear), Ok(()));
        assert_eq!(*sent.borrow(), state(1), "another broker gets the state only");
        assert!(outbox.offer(&ha, state(2), |_| Err("offline".into()), clear).is_err());
        assert_eq!(cleared.get(), 0, "the marker stays until the cleanup went out");

        // Still owed, also when the state is not news.
        assert_eq!(outbox.offer(&ha, state(1), ok, clear), Ok(()));
        assert_eq!(cleared.get(), 1);
        assert_eq!(sent.borrow().len(), 4);
        let gone = sent.borrow()[..3].to_vec();
        assert_eq!(gone[0].0, "homeassistant/sensor/battery_hub_id_bluetooth_001122334455_mouse/battery/config");
        assert_eq!(gone[1].0, "homeassistant/binary_sensor/battery_hub_id_bluetooth_001122334455_mouse/charging/config");
        assert_eq!(gone[2].0, "battery-hub/id_bluetooth_001122334455_mouse/state");
        assert!(gone.iter().all(|(_, payload)| payload.is_empty()));

        assert_eq!(outbox.offer(&ha, state(3), ok, clear), Ok(()));
        assert_eq!(*sent.borrow(), state(3), "once");
        assert_eq!(outbox.offer(&ha, state(3), |_| panic!("just sent"), clear), Ok(()));
        assert_eq!(cleared.get(), 1);
    }
}
