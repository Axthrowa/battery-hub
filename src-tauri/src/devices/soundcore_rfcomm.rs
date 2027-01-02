// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Soundcore battery over the vendor RFCOMM service, the way the phone app
//! reads it — speakers, headphones and earbuds alike.
//!
//! Frames: `08 EE 00 00 00 | category | command | total length (u16 LE) |
//! payload | additive checksum`; the device answers `09 FF …` with the same
//! category and command. `01:03` returns the live battery level(s) and
//! `01:04` the charging flag(s). Levels are steps, not percent: 0–5 on most
//! models, 0–10 on a few; `0xFF` marks an earbud that is not connected.
//!
//! The paired COM port Windows creates is the generic Serial Port Profile,
//! which does not carry this protocol, so the vendor service (UUID
//! `0cf12d31-fac3-4553-bd80-…`, the tail naming the model) is found among
//! the device's RFCOMM services and opened directly. Only these two read
//! commands are ever sent.

#![cfg(windows)]

use super::{Brand, DeviceKind, DeviceReading};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::core::{AgileReference, GUID, HSTRING};
use windows::Devices::Bluetooth::{BluetoothCacheMode, BluetoothConnectionStatus, BluetoothDevice};
use windows::Devices::Enumeration::DeviceInformation;
use windows::Networking::HostName;
use windows::Networking::Sockets::StreamSocket;
use windows::Storage::Streams::{DataReader, DataWriter, InputStreamOptions};
use windows::Win32::System::WinRT::{RoInitialize, RO_INIT_MULTITHREADED};

const CMD_BATTERY: (u8, u8) = (0x01, 0x03);
const CMD_CHARGING: (u8, u8) = (0x01, 0x04);

const REPLY_WAIT: Duration = Duration::from_millis(1500);
const READING_TTL: Duration = Duration::from_secs(60);
const FAILURE_BACKOFF: Duration = Duration::from_secs(60);

pub fn frame(category: u8, command: u8) -> [u8; 10] {
    let mut f = [0x08, 0xEE, 0x00, 0x00, 0x00, category, command, 10, 0, 0];
    f[9] = f[..9].iter().fold(0u8, |sum, b| sum.wrapping_add(*b));
    f
}

/// The payload of a well-formed reply to `category:command`, if `bytes` holds one.
pub fn reply_payload(bytes: &[u8], category: u8, command: u8) -> Option<&[u8]> {
    let mut rest = bytes;
    while let Some(start) = rest.windows(2).position(|w| w == [0x09, 0xFF]) {
        let frame = rest.get(start..).unwrap_or_default();
        if let [_, _, _, _, _, at_category, at_command, len_lo, len_hi, ..] = *frame {
            let len = usize::from(u16::from_le_bytes([len_lo, len_hi]));
            // `body` is the frame up to its checksum byte.
            let whole = frame.get(..len).and_then(<[u8]>::split_last);
            if let (true, Some((&sum, body))) = (len >= 10 && at_category == category && at_command == command, whole) {
                if sum == body.iter().fold(0u8, |s, b| s.wrapping_add(*b)) {
                    return body.get(9..);
                }
            }
        }
        // The frame starts with the two marker bytes, so this always advances.
        rest = frame.get(2..).unwrap_or_default();
    }
    None
}

/// The vendor control service; its last bytes vary with the model.
fn is_vendor_service(id: &GUID) -> bool {
    id.data1 == 0x0CF1_2D31 && id.data2 == 0xFAC3 && id.data3 == 0x4553 && id.data4[..2] == [0xBD, 0x80]
}

/// Levels of the connected side(s), lowest first mattering: an earbud that
/// is not connected (`0xFF`) is skipped rather than read as empty.
fn lowest_level(payload: &[u8]) -> Option<u8> {
    payload.iter().take(2).copied().filter(|level| *level != 0xFF).min()
}

/// Steps to percent. Most models count to 5; a level above 5 means this one
/// counts to 10, which is remembered for the device from then on.
fn to_percent(level: u8, max: u8) -> u8 {
    ((u16::from(level.min(max)) * 100) / u16::from(max)) as u8
}

fn steps_file() -> Option<PathBuf> {
    Some(crate::store::data_folder()?.join("soundcore-steps.json"))
}

/// Where a device's vendor service lives, found once per device.
#[derive(Clone)]
struct Endpoint {
    host: String,
    service: String,
}

#[derive(Default)]
struct State {
    endpoints: HashMap<String, Endpoint>,
    /// The devices that count to 10, once read from `steps_file`.
    max_level: Option<HashMap<String, u8>>,
    readings: HashMap<String, (DeviceReading, Instant)>,
    failed: HashMap<String, Instant>,
    /// The estimate inside the reported step, per device.
    gauges: HashMap<String, super::stepped::Gauge>,
}

/// How many steps the device counts to, now that it said `level`. A level of 5
/// is half or full, so a device that counts to 10 is written to `file`, once:
/// after a restart it would read double until it is above half again.
fn max_level(known: &mut Option<HashMap<String, u8>>, file: Option<&Path>, device_id: &str, level: u8) -> u8 {
    let known = known.get_or_insert_with(|| {
        file.and_then(|file| std::fs::read(file).ok()).and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default()
    });
    if (6..=10).contains(&level) && known.insert(device_id.to_string(), 10).is_none() {
        if let (Some(file), Ok(json)) = (file, serde_json::to_vec(known)) {
            let _ = crate::store::write_whole(file, &json);
        }
    }
    if known.contains_key(device_id) { 10 } else { 5 }
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::default()))
}

fn find_endpoint(device_id: &HSTRING) -> windows::core::Result<Option<Endpoint>> {
    let device = BluetoothDevice::FromIdAsync(device_id)?.get()?;
    for mode in [BluetoothCacheMode::Cached, BluetoothCacheMode::Uncached] {
        let services = device.GetRfcommServicesWithCacheModeAsync(mode)?.get()?.Services()?;
        for service in services {
            if is_vendor_service(&service.ServiceId()?.Uuid()?) {
                return Ok(Some(Endpoint {
                    host: service.ConnectionHostName()?.RawName()?.to_string(),
                    service: service.ConnectionServiceName()?.to_string(),
                }));
            }
        }
    }
    Ok(None)
}

/// Send each request in turn on one connection and collect the replies.
fn exchange(endpoint: &Endpoint, requests: &[[u8; 10]]) -> windows::core::Result<Vec<Vec<u8>>> {
    let socket = StreamSocket::new()?;
    socket
        .ConnectAsync(
            &HostName::CreateHostName(&HSTRING::from(&endpoint.host))?,
            &HSTRING::from(&endpoint.service),
        )?
        .get()?;
    let writer = DataWriter::CreateDataWriter(&socket.OutputStream()?)?;
    let input = AgileReference::new(&socket.InputStream()?)?;
    let mut replies = Vec::new();
    for request in requests {
        writer.WriteBytes(request)?;
        writer.StoreAsync()?.get()?;
        // A silent service never completes the read; closing the socket on
        // timeout ends it, so each read runs on its own thread.
        let (tx, rx) = std::sync::mpsc::channel();
        let input = input.clone();
        std::thread::spawn(move || {
            let read = || -> windows::core::Result<Vec<u8>> {
                let reader = DataReader::CreateDataReader(&input.resolve()?)?;
                reader.SetInputStreamOptions(InputStreamOptions::Partial)?;
                let count = reader.LoadAsync(256)?.get()? as usize;
                let mut buf = vec![0u8; count];
                if count > 0 {
                    reader.ReadBytes(&mut buf)?;
                }
                let _ = reader.DetachStream();
                Ok(buf)
            };
            let _ = tx.send(read());
        });
        match rx.recv_timeout(REPLY_WAIT) {
            Ok(Ok(bytes)) => replies.push(bytes),
            _ => break,
        }
    }
    let _ = socket.Close();
    Ok(replies)
}

fn read_device(device_id: &str, name: &str) -> Option<DeviceReading> {
    let endpoint = {
        let known = state().lock().ok()?.endpoints.get(device_id).cloned();
        match known {
            Some(endpoint) => endpoint,
            None => {
                let found = find_endpoint(&HSTRING::from(device_id)).ok().flatten()?;
                state().lock().ok()?.endpoints.insert(device_id.to_string(), found.clone());
                found
            }
        }
    };
    let replies = match exchange(&endpoint, &[frame(CMD_BATTERY.0, CMD_BATTERY.1), frame(CMD_CHARGING.0, CMD_CHARGING.1)]) {
        Ok(replies) => replies,
        Err(_) => {
            // The service may have moved (re-pair, firmware update): look again next time.
            if let Ok(mut state) = state().lock() {
                state.endpoints.remove(device_id);
            }
            return None;
        }
    };
    let level = replies
        .first()
        .and_then(|bytes| reply_payload(bytes, CMD_BATTERY.0, CMD_BATTERY.1))
        .and_then(lowest_level)?;
    let charging = replies
        .get(1)
        .and_then(|bytes| reply_payload(bytes, CMD_CHARGING.0, CMD_CHARGING.1))
        .is_some_and(|flags| flags.iter().take(2).any(|flag| *flag == 1));
    let estimate = {
        let mut state = state().lock().ok()?;
        let max = max_level(&mut state.max_level, steps_file().as_deref(), device_id, level);
        state.gauges.entry(device_id.to_string()).or_default().update(level, max, charging, crate::now_ms())
    };
    Some(
        DeviceReading::ok(Brand::soundcore(), name, "Bluetooth", to_percent(level, 5), charging)
            .estimated(estimate)
            .ranked(super::RANK_VENDOR)
            .of_kind(DeviceKind::from_name(name)),
    )
}

fn is_soundcore(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    super::hid::SOUNDCORE_NAME_HINTS.iter().any(|hint| lower.contains(hint))
}

/// Battery of every connected Soundcore device that answers on its vendor
/// service. Empty when none is connected or none answers.
pub fn read_all() -> Vec<DeviceReading> {
    // The poll thread may not have joined the WinRT apartment yet.
    // SAFETY: no pointer arguments; a second call on this thread is harmless.
    let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
    let connected = (|| -> windows::core::Result<Vec<(String, String)>> {
        let selector = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected)?;
        let found = DeviceInformation::FindAllAsyncAqsFilter(&selector)?.get()?;
        let mut out = Vec::new();
        for info in found {
            let name = info.Name()?.to_string().trim().to_string();
            if is_soundcore(&name) {
                out.push((info.Id()?.to_string(), name));
            }
        }
        Ok(out)
    })()
    .unwrap_or_default();

    let mut out = Vec::new();
    for (id, name) in connected {
        let cached = {
            let Ok(state) = state().lock() else { continue };
            if state.failed.get(&id).is_some_and(|at| at.elapsed() < FAILURE_BACKOFF) {
                continue;
            }
            state
                .readings
                .get(&id)
                .filter(|(_, at)| at.elapsed() < READING_TTL)
                .map(|(reading, _)| reading.clone())
        };
        if let Some(reading) = cached {
            out.push(reading);
            continue;
        }
        match read_device(&id, &name) {
            Some(reading) => {
                if let Ok(mut state) = state().lock() {
                    state.failed.remove(&id);
                    state.readings.insert(id, (reading.clone(), Instant::now()));
                }
                out.push(reading);
            }
            None => {
                if let Ok(mut state) = state().lock() {
                    state.failed.insert(id, Instant::now());
                }
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_panic_on_any_reply() {
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = reply_payload(&input, 1, 3);
            let _ = lowest_level(&input);
        }
    }

    use super::*;

    #[test]
    fn frames_carry_length_and_checksum() {
        assert_eq!(frame(1, 3), [0x08, 0xEE, 0, 0, 0, 0x01, 0x03, 0x0A, 0x00, 0x04]);
        assert_eq!(frame(1, 1)[9], 0x02);
    }

    #[test]
    fn the_select_4_go_reply_decodes() {
        // Captured from a soundcore Select 4 Go: one level, 2 of 5.
        let reply = [0x09, 0xFF, 0x00, 0x00, 0x01, 0x01, 0x03, 0x0B, 0x00, 0x02, 0x1A];
        let payload = reply_payload(&reply, 1, 3).unwrap();
        assert_eq!(payload, &[0x02]);
        assert_eq!(to_percent(lowest_level(payload).unwrap(), 5), 40);
    }

    #[test]
    fn replies_are_checked_before_use() {
        let mut reply = vec![0x09, 0xFF, 0, 0, 0, 0x01, 0x03, 0x0C, 0x00, 0x04, 0xFF];
        let sum = reply.iter().fold(0u8, |s, b| s.wrapping_add(*b));
        reply.push(sum);
        assert_eq!(reply_payload(&reply, 1, 3), Some(&[0x04, 0xFF][..]));
        let mut bad = reply.clone();
        *bad.last_mut().unwrap() ^= 1;
        assert_eq!(reply_payload(&bad, 1, 3), None, "checksum");
        assert_eq!(reply_payload(&reply, 1, 1), None, "other command");
        // Noise before the frame is skipped.
        let mut noisy = vec![0x09, 0x00, 0x42];
        noisy.extend_from_slice(&reply);
        assert_eq!(reply_payload(&noisy, 1, 3), Some(&[0x04, 0xFF][..]));
    }

    #[test]
    fn an_absent_earbud_is_not_an_empty_one() {
        assert_eq!(lowest_level(&[4, 0xFF]), Some(4));
        assert_eq!(lowest_level(&[3, 5]), Some(3));
        assert_eq!(lowest_level(&[0xFF, 0xFF]), None);
    }

    #[test]
    fn a_ten_step_device_is_still_one_after_a_restart() {
        let file = std::env::temp_dir().join(format!("battery-hub-steps-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&file);
        let mut run = None;
        assert_eq!(max_level(&mut run, Some(&file), "five", 5), 5);
        assert!(!file.exists(), "nothing to write for the usual five steps");
        assert_eq!(max_level(&mut run, Some(&file), "ten", 8), 10);
        assert_eq!(max_level(&mut run, Some(&file), "odd", 11), 5, "no model counts to eleven");
        let mut restarted = None;
        assert_eq!(max_level(&mut restarted, Some(&file), "ten", 4), 10);
        assert_eq!(max_level(&mut restarted, Some(&file), "five", 4), 5);
        std::fs::remove_file(&file).unwrap();
    }

    #[test]
    fn only_the_vendor_service_matches() {
        let vendor = GUID::from_u128(0x0cf12d31_fac3_4553_bd80_d6832e7b31b1);
        let other_model = GUID::from_u128(0x0cf12d31_fac3_4553_bd80_d6832e7d1402);
        let spp = GUID::from_u128(0x00001101_0000_1000_8000_00805f9b34fb);
        assert!(is_vendor_service(&vendor));
        assert!(is_vendor_service(&other_model));
        assert!(!is_vendor_service(&spp));
    }

    /// Dumps the state reply (`01:01`, read-only) of every connected Soundcore
    /// device, to see how a model lays out its equalizer.
    /// `cargo test soundcore_state_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn soundcore_state_live() {
        // SAFETY: no pointer arguments; a second call on this thread is harmless.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let selector =
            BluetoothDevice::GetDeviceSelectorFromConnectionStatus(BluetoothConnectionStatus::Connected).unwrap();
        for info in DeviceInformation::FindAllAsyncAqsFilter(&selector).unwrap().get().unwrap() {
            let name = info.Name().unwrap().to_string();
            if !is_soundcore(&name) {
                continue;
            }
            let endpoint = find_endpoint(&info.Id().unwrap()).unwrap().expect("vendor service");
            let replies = exchange(&endpoint, &[frame(1, 1), frame(1, 5), frame(1, 3), frame(1, 4)]).unwrap();
            for (label, bytes) in ["state 01:01", "info 01:05", "battery 01:03", "charging 01:04"].iter().zip(&replies) {
                let hex: Vec<String> = bytes.iter().map(|b| format!("{b:02X}")).collect();
                println!("{name} {label} ({} bytes): {}", bytes.len(), hex.join(" "));
            }
        }
    }

    /// Reads every connected Soundcore device (read-only `01:03` / `01:04`).
    /// `cargo test soundcore_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn soundcore_live() {
        for reading in read_all() {
            println!("{} {:?}% charging={} ({})", reading.product, reading.percent, reading.charging, reading.transport);
        }
    }
}
