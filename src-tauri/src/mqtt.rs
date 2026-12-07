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
//! - Device ids are the API's persistent `id` (`api::public_device`).

use crate::api::PublicState;
use crate::{LockExt, Shared};
use std::io::{Read, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::sync::mpsc::{sync_channel, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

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

/// A broker host on this network: a private or loopback address, a bare
/// name, or a `.local` / `.lan` / `.home.arpa` name. Anything else needs TLS.
pub(crate) fn plain_allowed(host: &str) -> bool {
    let host = host.trim().trim_start_matches('[').trim_end_matches(']').to_ascii_lowercase();
    if let Ok(ip) = host.parse::<IpAddr>() {
        return match ip {
            IpAddr::V4(v4) => v4.is_private() || v4.is_loopback() || v4.is_link_local(),
            IpAddr::V6(v6) => v6.is_loopback() || (v6.segments()[0] & 0xfe00) == 0xfc00 || (v6.segments()[0] & 0xffc0) == 0xfe80,
        };
    }
    !host.contains('.') || [".local", ".lan", ".home.arpa", ".internal"].iter().any(|suffix| host.ends_with(suffix))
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
    let mut out: String = id
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c.to_ascii_lowercase() } else { '_' })
        .collect();
    out.truncate(96);
    out
}

/// Every retained message one state makes: per device, the discovery config
/// of its battery and charging sensors, then its state.
fn messages(state: &PublicState) -> Vec<Message> {
    let mut out = Vec::new();
    for device in &state.devices {
        let object = object_id(&device.id);
        let state_topic = format!("{PREFIX}/{object}/state");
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
        out.push((format!("homeassistant/sensor/battery_hub_{object}/battery/config"), battery.to_string().into_bytes()));
        out.push((
            format!("homeassistant/binary_sensor/battery_hub_{object}/charging/config"),
            charging.to_string().into_bytes(),
        ));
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

fn open(broker: &Broker) -> Result<Box<dyn Stream>, String> {
    if !valid_host(&broker.host) {
        return Err("The broker address is not a host name or IP address.".into());
    }
    if !broker.tls && !plain_allowed(&broker.host) {
        return Err("Without TLS only a broker on this network is allowed.".into());
    }
    crate::net::allowed()?;
    let address = (broker.host.as_str(), broker.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?
        .next()
        .ok_or("The broker address does not resolve.")?;
    let tcp = TcpStream::connect_timeout(&address, TIMEOUT).map_err(|e| e.to_string())?;
    let _ = tcp.set_read_timeout(Some(TIMEOUT));
    let _ = tcp.set_write_timeout(Some(TIMEOUT));
    if !broker.tls {
        return Ok(Box::new(tcp));
    }
    let connector = native_tls::TlsConnector::new().map_err(|e| e.to_string())?;
    let tls = connector.connect(&broker.host, tcp).map_err(|e| e.to_string())?;
    Ok(Box::new(tls))
}

fn send(broker: &Broker, messages: &[Message]) -> Result<(), String> {
    let mut stream = open(broker)?;
    let password = crate::push::read_secret(crate::push::Secret::MqttPassword);
    stream
        .write_all(&connect_packet("battery-hub", &broker.user, password.as_deref()))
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

fn worker(shared: Arc<Shared>) -> SyncSender<PublicState> {
    let (tx, rx) = sync_channel::<PublicState>(1);
    let _ = std::thread::Builder::new().name("mqtt".into()).spawn(move || {
        let mut last: Option<(Vec<Message>, Instant)> = None;
        for state in rx {
            let Some(broker) = broker(&shared) else { continue };
            let next = messages(&state);
            let fresh = last
                .as_ref()
                .is_some_and(|(sent, at)| *sent == next && at.elapsed() < REFRESH);
            if fresh {
                continue;
            }
            match send(&broker, &next) {
                Ok(()) => last = Some((next, Instant::now())),
                Err(err) => crate::devices::diagnostics::emit_line(&format!("[mqtt] not sent: {err}")),
            }
        }
    });
    tx
}

/// After each poll: hand the state to the sender, which drops it while the
/// previous one is still on its way.
pub(crate) fn publish(shared: &Arc<Shared>, state: PublicState) {
    if broker(shared).is_none() {
        return;
    }
    static TX: OnceLock<Mutex<SyncSender<PublicState>>> = OnceLock::new();
    let tx = TX.get_or_init(|| Mutex::new(worker(shared.clone())));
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
        for host in ["8.8.8.8", "broker.hivemq.com", "example.org", "[2001:db8::1]"] {
            assert!(!plain_allowed(host), "{host}");
        }
        assert!(!valid_host("a b") && !valid_host("x/y") && valid_host("ha.local"));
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
}
