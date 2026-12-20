// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Aula / Compx keyboards — vendor battery frame.
//!
//! These keyboards publish no battery field anywhere: every collection they
//! expose is input-only or an opaque vendor pipe, which is why both the
//! automatic readers and the byte scan come up empty on them. On an F75 the
//! scan's only steady candidate is a firmware constant that never moves, so a
//! taught byte there reports the same percentage forever.
//!
//! The real state of charge sits behind a request/response frame, taken from
//! the protocol Aula's own WebHID configurator speaks:
//!
//!   TX  report 0x13, 19 bytes: `[0x4A, 0, 0, 0, …, crc]`
//!   RX  report 0x13, 19 bytes: `[0x4A, packets, index, len, percent, status, …, crc]`
//!
//! `crc` is the low byte of the report ID plus every byte before it — the same
//! sum on both directions, so a reply can be checked before it is believed.
//!
//! Verified against an Aula F75 receiver (VID 0x3554 PID 0xFA09):
//! TX `4A 00 … 5D` → RX `4A 01 00 02 50 01 … B1`, i.e. 80%.

use super::diagnostics;
use super::hid;
use super::{Brand, DeviceKind, DeviceReading, RANK_VENDOR};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use super::target::Target;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::thread;
use std::time::{Duration, Instant};

/// OEM vendor IDs the configurator ships with. A frame is only ever written to
/// one of these, and only to its 19-byte vendor collection — nothing is sent
/// speculatively to hardware that merely happens to be plugged in.
pub const AULA_VIDS: &[u16] = &[
    0x3554, // Compx 2.4 GHz receiver — Aula F75 and siblings
    0x258A, // BY Tech / Compx keyboards
    0x372E, // AULA KG 138 / HERO 84 HE
    0x1A2C, // OEM 2.4G Keyboards
    0x24AE, // Redragon / OEM Wireless
    0x3696, // Attack Shark Compx boards
];

fn is_compx_usage_page(page: u16) -> bool {
    page == 0xFF02 || page == 0xFF00
}

/// The 19-byte vendor collection of an Aula/Compx receiver, and nothing else.
pub(super) fn writes_to(t: &Target) -> bool {
    AULA_VIDS.contains(&t.vendor_id) && is_compx_usage_page(t.usage_page)
}

const REPORT_ID: u8 = 0x13;
const PAYLOAD_LEN: usize = 19;
const CMD_BATTERY: u8 = 0x4A;
const CMD_UUID: u8 = 0x05;
/// Byte after the charge level. `0x01` while the keyboard runs off its own
/// battery, `0x10` on the cable — watched across a charge that walked the level
/// up 79, 81, 82 with the bit set the whole way, and every reading taken off
/// the cable before that showed `0x01`.
const STATUS_CHARGING: u8 = 0x10;
/// The receiver drops the odd frame — the 2.4 GHz link has to be woken before
/// the keyboard is reachable — and recovers on a retry, so a few are worth
/// spending. Not many, though: every one of them is time the refresh button
/// spends waiting, and a keyboard that is genuinely switched off costs the
/// whole budget on every poll.
const RETRIES: u32 = 3;
const REPLY_WINDOW: Duration = Duration::from_millis(250);
const RETRY_GAP: Duration = Duration::from_millis(80);
const READ_SLICE_MS: i32 = 40;
/// Once a device has missed this many polls in a row it is treated as off and
/// gets a single frame per poll, so a switched-off keyboard stops slowing every
/// refresh down. One answer puts it straight back on the full budget.
const QUIET_POLLS_BEFORE_BACKOFF: u32 = 3;

/// The 2.4 GHz receiver reports one generic product string for every keyboard
/// that pairs with it, so the model can only come from the keyboard itself.
/// Identifiers are the configurator's own device table.
const KNOWN_MODELS: &[(u64, &str)] = &[
    (3298534883492, "Aula F99"),
    (3298534883533, "Aula F75"),
    (3298534884188, "Aula F75"),
    (3298534883595, "Aula F87"),
    (3298534883735, "GravaStar Mercury K1 PRO"),
    (3298534883764, "GravaStar Mercury K1"),
    (3298534883765, "GravaStar Mercury K1 LITE"),
    (18691697672204, "Aula KG 138"),
    (18691697672197, "Hero 84 HE"),
];

/// A resolved model is a property of the keyboard, not of the poll, so the
/// extra frame is spent once per device rather than once a minute.
fn model_cache() -> &'static Mutex<HashMap<(u16, u16), String>> {
    static CACHE: OnceLock<Mutex<HashMap<(u16, u16), String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Last reading that came back, per device.
///
/// The link is re-opened from scratch on every poll and drops the odd exchange
/// even after the retries above. Reporting "no answer" on those polls hands the
/// card back to whatever weaker source is describing the same keyboard — a
/// taught byte, typically — and the percentage visibly flips between the two.
/// A charge level does not move in the seconds a dropped frame costs, so the
/// last real level is served instead, stamped with when it was measured.
///
/// An F75 left alone goes to sleep and stops answering for minutes at a time —
/// watched going quiet for 8, 17 and 35 polls in a row between answers — and a
/// sleeping keyboard's charge does not move. A minute here made the level come
/// and go with every nap, so the last one is kept for half an hour, stamped
/// with when it was measured.
const READING_TTL: Duration = Duration::from_secs(30 * 60);

/// The level only — never the charging flag that came with it. Pulling the
/// cable is one of the commonest reasons a keyboard drops a frame, so a cached
/// "charging" is wrong at exactly the moment it gets served: the bolt and the
/// finished-charge mark would sit there for the whole five minutes after the
/// cable came out. A level survives a dropped frame unchanged; a flag does not.
struct LastReading {
    percent: u8,
    at_ms: u64,
}

fn reading_cache() -> &'static Mutex<HashMap<(u16, u16), LastReading>> {
    static CACHE: OnceLock<Mutex<HashMap<(u16, u16), LastReading>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Consecutive polls a device has failed to answer.
fn quiet_polls() -> &'static Mutex<HashMap<(u16, u16), u32>> {
    static QUIET: OnceLock<Mutex<HashMap<(u16, u16), u32>>> = OnceLock::new();
    QUIET.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The write error last logged. A receiver whose keyboard is off refuses
/// every write the same way, poll after poll.
fn write_failure() -> &'static Mutex<Option<String>> {
    static LAST: OnceLock<Mutex<Option<String>>> = OnceLock::new();
    LAST.get_or_init(|| Mutex::new(None))
}

/// The diagnostics line a write outcome earns: a failure once, until it
/// changes or a write goes through again, and that recovery once.
fn note_write(last: &mut Option<String>, marker: u8, outcome: Result<(), String>) -> Option<String> {
    match outcome {
        Err(err) if last.as_deref() == Some(err.as_str()) => None,
        Err(err) => {
            let line = format!("[aula] write 0x{marker:02X} failed: {err} (repeats are not logged)");
            *last = Some(err);
            Some(line)
        }
        Ok(()) => last.take().map(|_| format!("[aula] write 0x{marker:02X} works again")),
    }
}

fn retries_for(ids: (u16, u16)) -> u32 {
    let quiet = quiet_polls()
        .lock()
        .ok()
        .and_then(|q| q.get(&ids).copied())
        .unwrap_or(0);
    if quiet >= QUIET_POLLS_BEFORE_BACKOFF {
        1
    } else {
        RETRIES
    }
}

fn note_answer(ids: (u16, u16), answered: bool) {
    if let Ok(mut quiet) = quiet_polls().lock() {
        let entry = quiet.entry(ids).or_insert(0);
        *entry = if answered { 0 } else { entry.saturating_add(1) };
    }
}

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn checksum(bytes: &[u8]) -> u8 {
    let sum = bytes
        .iter()
        .fold(REPORT_ID as u32, |acc, byte| acc + *byte as u32);
    (sum % 256) as u8
}

fn frame(command: &[u8]) -> [u8; PAYLOAD_LEN] {
    let mut payload = [0u8; PAYLOAD_LEN];
    for (slot, byte) in payload.iter_mut().zip(command) {
        *slot = *byte;
    }
    if let Some((last, rest)) = payload.split_last_mut() {
        *last = checksum(rest);
    }
    payload
}

/// Send one command and return the answer's data bytes.
///
/// The reply is only accepted when it echoes the opcode and its own checksum
/// adds up, so an unrelated report sitting in the queue cannot be read as a
/// state of charge.
fn ask(dev: &HidDevice, command: &[u8], marker: u8, retries: u32) -> Option<Vec<u8>> {
    let payload = frame(command);
    let mut out = Vec::with_capacity(PAYLOAD_LEN + 1);
    out.push(REPORT_ID);
    out.extend_from_slice(&payload);

    let mut seen = 0usize;
    let mut errors = 0usize;
    let mut empties = 0usize;
    for attempt in 0..retries {
        if attempt > 0 {
            thread::sleep(RETRY_GAP);
        }
        let written = dev.write(&out).map(|_| ()).map_err(|err| err.to_string());
        let failed = written.is_err();
        let mut last = write_failure().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(line) = note_write(&mut last, marker, written) {
            diagnostics::emit_line(&line);
        }
        drop(last);
        if failed {
            return None;
        }
        let deadline = Instant::now() + REPLY_WINDOW;
        while Instant::now() < deadline {
            let mut buf = [0u8; 64];
            // A read error here is the endpoint having nothing yet, not the
            // device refusing — keep waiting out the window.
            let Ok(read) = dev.read_timeout(&mut buf, READ_SLICE_MS) else {
                errors += 1;
                continue;
            };
            if read == 0 {
                empties += 1;
                continue;
            }
            seen += 1;
            // Numbered reports arrive with the ID in front of the frame.
            let Some(report) = buf.get(..read) else {
                continue;
            };
            let body = match report {
                [REPORT_ID, rest @ ..] => rest,
                _ => report,
            };
            // `data` is the frame without its checksum byte.
            let Some((&sum, data)) = body.get(..PAYLOAD_LEN).and_then(<[u8]>::split_last) else {
                continue;
            };
            let [first, _, _, length, ..] = *data else {
                continue;
            };
            if first != marker || sum != checksum(data) {
                continue;
            }
            let end = (4 + usize::from(length)).min(data.len());
            return Some(data.get(4..end).unwrap_or_default().to_vec());
        }
    }
    diagnostics::emit_line(&format!(
        "[aula] no reply to 0x{marker:02X} after {retries} tries          ({seen} report(s), {empties} empty, {errors} error(s))"
    ));
    None
}

/// State of charge and whether it is on the cable, or `None` when the keyboard
/// behind the receiver is off.
fn battery(dev: &HidDevice, retries: u32) -> Option<(u8, bool)> {
    let data = ask(dev, &[CMD_BATTERY, 0, 0, 0], CMD_BATTERY, retries)?;
    let percent = data.first().copied().filter(|p| (1..=100).contains(p))?;
    let charging = data
        .get(1)
        .is_some_and(|status| status & STATUS_CHARGING != 0);
    Some((percent, charging))
}

fn model(dev: &HidDevice) -> Option<&'static str> {
    let data = ask(dev, &[CMD_UUID, 0x01, 0, 0, 0, 0, 0], CMD_UUID, RETRIES)?;
    let id = data
        .get(..6)?
        .iter()
        .fold(0u64, |acc, byte| (acc << 8) | *byte as u64);
    KNOWN_MODELS
        .iter()
        .find(|(known, _)| *known == id)
        .map(|(_, name)| *name)
}

/// A receiver names itself after the radio, not after what is paired with it.
fn looks_like_a_receiver(product: &str) -> bool {
    let name = product.to_ascii_lowercase();
    ["receiver", "dongle", "2.4g", "2.4 g", "wireless"]
        .iter()
        .any(|hint| name.contains(hint))
}

fn label(dev: &HidDevice, info: &DeviceInfo) -> String {
    let key = (info.vendor_id(), info.product_id());
    if let Some(name) = model_cache().lock().ok().and_then(|c| c.get(&key).cloned()) {
        return name;
    }
    let name = match model(dev) {
        Some(model) => model.to_string(),
        None => match info.product_string().map(str::trim).unwrap_or_default() {
            product if !product.is_empty() && !looks_like_a_receiver(product) => {
                product.to_string()
            }
            _ => "Aula".to_string(),
        },
    };
    if let Ok(mut cache) = model_cache().lock() {
        cache.insert(key, name.clone());
    }
    name
}

fn cached_label(info: &DeviceInfo) -> String {
    model_cache()
        .lock()
        .ok()
        .and_then(|c| c.get(&(info.vendor_id(), info.product_id())).cloned())
        .unwrap_or_else(|| "Aula".to_string())
}

/// Every Aula radio currently plugged in — no PID table, so a keyboard bought
/// later is found the moment it is paired.
pub fn read_all() -> Vec<DeviceReading> {
    // Opened and read outside the shared HID lock; see `hid::infos`.
    let interfaces = hid::infos(|info| writes_to(&Target::from(info)));
    {
        let mut out = Vec::new();
        let mut queried: Vec<(u16, u16, i32)> = Vec::new();
        for info in &interfaces {
            let key = (info.vendor_id(), info.product_id(), info.interface_number());
            if queried.contains(&key) {
                continue;
            }
            queried.push(key);

            let Ok(dev) = hid::open(info.path()) else {
                continue;
            };
            let _ = dev.set_blocking_mode(false);

            let transport = hid::transport_label(info);
            let ids = (info.vendor_id(), info.product_id());
            let device_id = super::wireless_inventory::hid_device_id(info);
            let answer = battery(&dev, retries_for(ids));
            note_answer(ids, answer.is_some());
            let mfr = info.manufacturer_string().unwrap_or("");
            match answer {
                Some((percent, charging)) => {
                    let name = label(&dev, info);
                    let brand = Brand::identify(ids.0, mfr, &name);
                    // This vendor protocol belongs to the keyboard even when
                    // the receiver collection itself has a vendor HID usage.
                    // Inferring from that collection (or a fallback "Aula"
                    // label) leaves the card as a generic device.
                    let kind = DeviceKind::Keyboard;
                    if let Ok(mut cache) = reading_cache().lock() {
                        cache.insert(
                            ids,
                            LastReading {
                                percent,
                                at_ms: now_ms(),
                            },
                        );
                    }
                    out.push(
                        DeviceReading::ok(brand, name, transport, percent, charging)
                            .ranked(RANK_VENDOR)
                            .of_kind(kind)
                            .measured_on(ids.0, ids.1)
                            .identified_as(device_id.clone(), "", ""),
                    );
                }
                None => {
                    let recent = reading_cache().lock().ok().and_then(|cache| {
                        cache.get(&ids).and_then(|last| {
                            let age = now_ms().saturating_sub(last.at_ms);
                            (age < READING_TTL.as_millis() as u64).then_some((
                                last.percent,
                                false,
                                last.at_ms,
                            ))
                        })
                    });
                    let cached_name = cached_label(info);
                    let brand = Brand::identify(ids.0, mfr, &cached_name);
                    let kind = DeviceKind::Keyboard;
                    match recent {
                        Some((percent, charging, at_ms)) => out.push(
                            DeviceReading::ok(brand, cached_name, transport, percent, charging)
                                .ranked(RANK_VENDOR)
                                .of_kind(kind)
                                .measured_on(ids.0, ids.1)
                                .identified_as(device_id.clone(), "", "")
                                .measured_at(at_ms),
                        ),
                        None => out.push(
                            DeviceReading::failed(
                                brand,
                                cached_name,
                                transport,
                                "Receiver found; waiting for the wireless device to answer.",
                                true,
                            )
                            .of_kind(kind)
                            .measured_on(ids.0, ids.1)
                            .identified_as(device_id.clone(), "", ""),
                        ),
                    }
                }
            }
        }
        fold_cable_into_receiver(&mut out);
        out
    }
}

/// An F75 on its cable also enumerates as a BY Tech keyboard (258A:010C)
/// beside its own receiver. That interface only carries the configurator's
/// settings pipe and never answers the battery frame, so it is the same
/// keyboard, not a second card.
fn fold_cable_into_receiver(out: &mut Vec<DeviceReading>) {
    let cabled = out.iter().any(|r| r.vendor_id == 0x258A && !r.ok);
    let receiver = out
        .iter()
        .position(|r| r.vendor_id != 0x258A && r.transport == "2.4 GHz");
    let (true, Some(receiver)) = (cabled, receiver) else {
        return;
    };
    if let Some(reading) = out.get_mut(receiver).filter(|reading| !reading.ok) {
        reading.transport = "USB".to_string();
        reading.error = Some("On the cable; the keyboard reports its level over the 2.4 GHz link only.".into());
    }
    out.retain(|r| !(r.vendor_id == 0x258A && !r.ok));
}

pub fn receiver_present() -> bool {
    hid::with_api(|api| {
        api.device_list().any(|info| writes_to(&Target::from(info)))
    })
    .unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refused_write_is_logged_once_and_its_recovery_once() {
        let mut last = None;
        let refused = || Err::<(), _>("os error 1784".to_string());
        assert!(note_write(&mut last, 0x4A, refused()).is_some_and(|line| line.contains("1784")));
        assert_eq!(note_write(&mut last, 0x4A, refused()), None, "the same failure again");
        assert!(note_write(&mut last, 0x4A, Err("os error 31".into())).is_some(), "a different failure");
        assert_eq!(note_write(&mut last, 0x4A, Ok(())).as_deref(), Some("[aula] write 0x4A works again"));
        assert_eq!(note_write(&mut last, 0x4A, Ok(())), None);
        assert!(note_write(&mut last, 0x4A, refused()).is_some(), "failing again after a recovery");
    }
}
