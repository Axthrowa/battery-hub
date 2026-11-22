// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Logitech HID++ battery reader.
//!
//! PRO X2 SUPERSTRIKE (and similar) often expose a direct HID++ interface
//! (e.g. PID 0xC0A8) alongside the Lightspeed receiver (0xC54D). Accurate %
//! comes from UnifiedBattery (0x1004) function 1 on the long report collection
//! (usage 2). Reading only the receiver and treating HID++ error bytes as %
//! previously produced a false ~13% (register echo 0x0D).

use super::hid::{self, LOGITECH_VID};
use super::logitech_config::{self, Features};
use super::mouse::{self, MouseChange, MouseConfig};
#[cfg(test)]
use super::mouse::AnalogChange;
use super::{Brand, DeviceReading};
use hidapi::{DeviceInfo, HidDevice};
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::CString;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(super) const SHORT_ID: u8 = 0x10;
pub(super) const LONG_ID: u8 = 0x11;
const SHORT_LEN: usize = 7;
pub(super) const LONG_LEN: usize = 20;

const FEAT_BATTERY_STATUS: u16 = 0x1000;
const FEAT_UNIFIED_BATTERY: u16 = 0x1004;
const FEAT_DEVICE_NAME: u16 = 0x0005;
const SW_ID: u8 = 0x0A;
const VENDOR_PAGE_MIN: u16 = 0xFF00;
// A full receiver sweep can spend several seconds waiting on empty slots.
// Recheck them periodically, but query a known live slot on every poll so a
// mouse moving from its cable to the radio is reported promptly.
const FULL_SLOT_SWEEP_INTERVAL: Duration = Duration::from_secs(20);
const EMPTY_SLOT_RETRY_INTERVAL: Duration = Duration::from_secs(10);

struct ProbeMemory {
    indices: Vec<u8>,
    last_full: Instant,
}

fn probe_memory() -> &'static Mutex<HashMap<Vec<u8>, ProbeMemory>> {
    static MEMORY: OnceLock<Mutex<HashMap<Vec<u8>, ProbeMemory>>> = OnceLock::new();
    MEMORY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn last_interface_paths() -> &'static Mutex<Vec<Vec<u8>>> {
    static PATHS: OnceLock<Mutex<Vec<Vec<u8>>>> = OnceLock::new();
    PATHS.get_or_init(|| Mutex::new(Vec::new()))
}

fn reset_probe_memory_if_topology_changed(paths: impl IntoIterator<Item = Vec<u8>>) {
    let mut current: Vec<Vec<u8>> = paths.into_iter().collect();
    current.sort_unstable();
    let mut previous = last_interface_paths()
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    if *previous != current {
        *previous = current;
        probe_memory()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
        // A different device may now sit in a slot; learn its features again.
        feature_cache().lock().unwrap_or_else(|e| e.into_inner()).clear();
    }
}

fn probe_plan(memory: Option<&ProbeMemory>, now: Instant, all: &[u8]) -> (Vec<u8>, bool) {
    let Some(memory) = memory else {
        return (all.to_vec(), true);
    };
    let interval = if memory.indices.is_empty() {
        EMPTY_SLOT_RETRY_INTERVAL
    } else {
        FULL_SLOT_SWEEP_INTERVAL
    };
    if now.saturating_duration_since(memory.last_full) >= interval {
        (all.to_vec(), true)
    } else {
        (memory.indices.clone(), false)
    }
}

fn product_label(name: Option<&str>) -> String {
    name.filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .unwrap_or_else(|| "Logitech".to_string())
}

/// The receiver's own product string is useless as a device label.
fn fallback_label(product: &str) -> String {
    if product.is_empty() || is_receiver_name(product) {
        "Logitech Wireless Device".to_string()
    } else {
        product.to_string()
    }
}

pub(super) fn is_receiver_name(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n.contains("receiver") || n.contains("unifying") || n == "usb receiver"
}

pub(super) fn is_hidpp_interface(usage_page: u16, usage: u16) -> bool {
    (usage_page == 0xFF00 && (usage == 1 || usage == 2)) || usage_page > VENDOR_PAGE_MIN
}

pub(super) fn device_score(info: &DeviceInfo) -> i32 {
    let mut score = 0;
    let product = info.product_string().unwrap_or("");
    // Prefer the peripheral's own HID++ interface over the USB receiver.
    if !product.is_empty() && !is_receiver_name(product) {
        score += 200;
    }
    match (info.usage_page(), info.usage()) {
        // Long report (0x11) — required for HID++ 2.0 feature calls on Win.
        (0xFF00, 2) => score += 100,
        (0xFF00, 1) => score += 40,
        (page, _) if page >= VENDOR_PAGE_MIN => score += 20,
        _ => {}
    }
    let path = info.path().to_string_lossy().to_ascii_lowercase();
    if path.contains("mi_02") {
        score += 15;
    }
    if path.contains("col02") {
        score += 10;
    } else if path.contains("col01") {
        score += 2;
    }
    // Known direct mouse PID on this machine.
    if info.product_id() == 0xC0A8 {
        score += 50;
    }
    score
}

fn pid_allowed(pid: u16) -> bool {
    match hid::LOGITECH_PID_OVERRIDE {
        Some(only) => pid == only,
        None => true, // any Logitech device on an HID++ interface
    }
}

pub(super) fn drain(dev: &HidDevice) {
    let mut buf = [0u8; 64];
    for _ in 0..24 {
        match dev.read_timeout(&mut buf, 5) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

pub(super) fn write_msg(dev: &HidDevice, data: &[u8]) -> bool {
    matches!(dev.write(data), Ok(sent) if sent > 0)
}

/// Third byte of a HID++ 2.0 call: the function in the high nibble, the
/// software id in the low one. The reply echoes it whole, which is what
/// separates an answer from a notification the device sent unprompted.
fn call_byte(function: u8) -> u8 {
    (function << 4) | SW_ID
}

fn read_matching(
    dev: &HidDevice,
    report_id: u8,
    device_index: u8,
    feature_index: u8,
    fn_id: u8,
    timeout_ms: u64,
) -> Option<Vec<u8>> {
    read_matching_as(dev, report_id, device_index, feature_index, (fn_id << 4) | SW_ID, timeout_ms)
}

/// Wait for the reply to one call, identified by its whole third byte
/// (function and software id), skipping anything else on the pipe.
pub(super) fn read_matching_as(
    dev: &HidDevice,
    report_id: u8,
    device_index: u8,
    feature_index: u8,
    call: u8,
    timeout_ms: u64,
) -> Option<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; 64];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let wait = (remaining.as_millis() as i32).clamp(1, 200);
        let Ok(n) = dev.read_timeout(&mut buf, wait) else {
            continue;
        };
        if n == 0 {
            continue;
        }
        let msg = &buf[..n];
        let (id, body) = if msg[0] == report_id {
            (msg[0], &msg[1..])
        } else if matches!(report_id, LONG_ID | SHORT_ID) && msg[0] != 0x00 {
            (report_id, msg)
        } else if msg.len() > 1 && msg[1] == report_id {
            (msg[1], &msg[2..])
        } else {
            continue;
        };
        if id != report_id || body.len() < 3 {
            continue;
        }
        // HID++ error frame: [device, 0x8F, feature index, call byte, code].
        // Only an error about this call ends the wait; one about somebody
        // else's (another program on the same receiver) is not our answer.
        if body[1] == 0x8F {
            if body[0] == device_index
                && body.get(2) == Some(&feature_index)
                && body.get(3) == Some(&call)
            {
                return None;
            }
            continue;
        }
        if body[0] != device_index || body[1] != feature_index {
            continue;
        }
        // A reply echoes the software id it was asked with; a notification the
        // device sends on its own carries none. Matching on the function nibble
        // alone lets those through, and their payload lands in the same places
        // a battery answer would — which is how a mouse sitting at 100% came
        // back as 15% for a few polls after the real answer timed out.
        if body[2] != call {
            continue;
        }
        return Some(body.to_vec());
    }
}

fn get_feature_index(dev: &HidDevice, device_index: u8, feature_id: u16) -> Option<u8> {
    lookup_feature(dev, device_index, feature_id).ok().flatten()
}

/// `Ok(None)` is the device saying it lacks the feature; `Err` is no answer at
/// all, which says nothing about what the device carries.
fn lookup_feature(dev: &HidDevice, device_index: u8, feature_id: u16) -> Result<Option<u8>, ()> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = 0x00;
    msg[3] = call_byte(0x00);
    msg[4] = (feature_id >> 8) as u8;
    msg[5] = (feature_id & 0xFF) as u8;

    drain(dev);
    if !write_msg(dev, &msg) {
        return Err(());
    }
    let body = read_matching(dev, LONG_ID, device_index, 0x00, 0x00, 600).ok_or(())?;
    let index = *body.get(3).ok_or(())?;
    // Root is index 0 — a real feature must map elsewhere.
    Ok((index != 0).then_some(index))
}

/// State of charge from UnifiedBattery on a device addressed directly (a
/// headset's own dongle answers as device index 0xFF), for `logitech_headset`.
pub(super) fn unified_battery_direct(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    let index = get_feature_index(dev, device_index, FEAT_UNIFIED_BATTERY)?;
    read_unified_battery(dev, device_index, index)
}

/// 0x1004 UnifiedBattery.get_battery_info (function 1).
fn read_unified_battery(dev: &HidDevice, device_index: u8, feat_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = feat_index;
    msg[3] = call_byte(0x01);

    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching(dev, LONG_ID, device_index, feat_index, 0x01, 700)?;
    let percent = *body.get(3)?;
    if percent == 0 || percent > 100 {
        return None;
    }
    let status = body.get(5).copied().unwrap_or(0);
    // 1=charging, 2=charging nearly full, 3=charge complete (common mapping)
    let charging = matches!(status, 1..=3);
    Some((percent, charging))
}

/// 0x1000 Battery Level Status — percent or coarse bands.
fn read_battery_status(dev: &HidDevice, device_index: u8, feat_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = feat_index;
    msg[3] = call_byte(0x00);

    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching(dev, LONG_ID, device_index, feat_index, 0x00, 600)?;
    let discharge = *body.get(3)?;
    let status = body.get(5).copied().unwrap_or(0);
    let charging = matches!(status, 1..=3);
    if !(1..=100).contains(&discharge) {
        let pct = match discharge {
            0 => 5,
            1 => 20,
            2 => 40,
            3 => 60,
            4 => 80,
            5..=7 => 100,
            _ => return None,
        };
        return Some((pct, charging));
    }
    Some((discharge, charging))
}

/// HID++ 1.0 GetRegister(0x0D) — only accept real replies, never error frames.
fn read_hidpp10_battery(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; SHORT_LEN];
    msg[0] = SHORT_ID;
    msg[1] = device_index;
    msg[2] = 0x81;
    msg[3] = 0x0D;
    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(400);
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        let Ok(n) = dev.read_timeout(&mut buf, 80) else {
            continue;
        };
        if n < 5 {
            continue;
        }
        let body = if buf[0] == SHORT_ID || buf[0] == LONG_ID {
            &buf[1..n]
        } else {
            &buf[..n]
        };
        if body.len() < 4 {
            continue;
        }
        if body[0] != device_index && body[0] != 0xFF {
            continue;
        }
        // Error: [di, 0x8F, ...] — do NOT treat 0x0D address echo as percent.
        if body[1] == 0x8F {
            return None;
        }
        // Expected: [di, 0x81, 0x0D, discharge, next, status]
        if body[1] != 0x81 || body[2] != 0x0D {
            continue;
        }
        let level = body[3];
        if (1..=100).contains(&level) {
            let status = body.get(5).copied().unwrap_or(0);
            let charging = status != 0;
            return Some((level, charging));
        }
    }
    None
}

/// Last real level per receiver slot.
///
/// The 2.4 GHz link drops the odd exchange, and reporting "no answer" on those
/// polls takes the card off the panel and puts it back a poll later. Holding
/// the last true level bridges that.
///
/// It used to be held for five minutes, because the older battery features on
/// the same receiver would answer in place of a sleeping mouse and the cache
/// was the only thing standing between that and the panel. `carries_unified`
/// now stops those at the source, so the cache is back to the small job it was
/// meant for — and a mouse that has actually been put away leaves the panel in
/// a minute rather than five.
const READING_TTL: Duration = Duration::from_secs(60);

struct LastReading {
    percent: u8,
    at: Instant,
}

fn reading_cache() -> &'static Mutex<HashMap<u8, LastReading>> {
    static CACHE: OnceLock<Mutex<HashMap<u8, LastReading>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Receiver slots seen to carry UnifiedBattery.
///
/// Which feature a device answers on is a property of the device, not of the
/// poll, so it is worth remembering — and it is the only way to tell a mouse
/// that has gone off the link from one whose feature lookup merely stumbled.
fn unified_slots() -> &'static Mutex<HashSet<u8>> {
    static SLOTS: OnceLock<Mutex<HashSet<u8>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn note_unified(device_index: u8) {
    if let Ok(mut slots) = unified_slots().lock() {
        slots.insert(device_index);
    }
}

/// Resolved model name per receiver slot.
///
/// Asking costs three HID++ round trips and the answer does not change while
/// the mouse stays paired, so it is asked once. That also means a mouse that
/// has fallen asleep keeps the name it gave when it was awake, instead of
/// whatever its silence spells out.
fn name_cache() -> &'static Mutex<HashMap<u8, String>> {
    static CACHE: OnceLock<Mutex<HashMap<u8, String>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

fn cached_name(device_index: u8) -> Option<String> {
    name_cache().lock().ok()?.get(&device_index).cloned()
}

fn remember_name(device_index: u8, name: &str) {
    if let Ok(mut cache) = name_cache().lock() {
        cache.insert(device_index, name.to_string());
    }
}

fn carries_unified(device_index: u8) -> bool {
    unified_slots()
        .lock()
        .map(|slots| slots.contains(&device_index))
        .unwrap_or(false)
}

fn remember(device_index: u8, value: (u8, bool)) -> (u8, bool) {
    if let Ok(mut cache) = reading_cache().lock() {
        cache.insert(
            device_index,
            LastReading {
                percent: value.0,
                at: Instant::now(),
            },
        );
    }
    value
}

/// The level only — never the charging flag that came with it.
///
/// Falling silent is not a neutral event. Pulling the cable is one of the
/// commonest reasons a device stops answering, so a cached "charging" is wrong
/// at exactly the moment it gets served, and the panel goes on showing a bolt
/// and a finished charge for the whole five minutes. A level survives a nap
/// unchanged; a charging flag does not, so only the level is handed on.
fn recent(device_index: u8) -> Option<(u8, bool)> {
    reading_cache().lock().ok().and_then(|cache| {
        cache
            .get(&device_index)
            .filter(|last| last.at.elapsed() < READING_TTL)
            .map(|last| (last.percent, false))
    })
}

fn try_device_index(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    // Which of the three answered is worth recording: they disagree, and when
    // one of them starts returning nonsense the log is the only way to tell
    // them apart afterwards.
    let note = |source: &str, value: (u8, bool)| {
        super::diagnostics::emit_line(&format!(
            "[hidpp] dev{device_index} {source} -> {}% charging={}",
            value.0, value.1
        ));
        value
    };

    // A device that carries UnifiedBattery is answered by it and nothing else.
    // The older features stay reachable on such hardware but do not describe it
    // any more: on a PRO X2 SUPERSTRIKE sitting at 100%, 0x1000 answers "15%,
    // charging". Falling through to it whenever 0x1004 misses a poll turned
    // that into a reading, and into a low-battery toast for a full mouse.
    let unified = lookup_feature(dev, device_index, FEAT_UNIFIED_BATTERY);
    if let Ok(Some(idx)) = unified {
        note_unified(device_index);
        return read_unified_battery(dev, device_index, idx)
            .map(|v| remember(device_index, note("unified(0x1004)", v)))
            .or_else(|| recent(device_index));
    }
    // Only a device that says it lacks 0x1004 is asked the older features. An
    // unanswered lookup — the first poll after launch, before `carries_unified`
    // has learned anything, or the mouse moving onto its cable — gave the same
    // "15%, charging" from 0x1000 on a full PRO X2 SUPERSTRIKE.
    if unified.is_err() || carries_unified(device_index) {
        // This slot has answered on 0x1004 before and cannot now, which means
        // the mouse is off the link — switched off, or asleep. The receiver
        // will still answer for it on 0x1000, and what it says there describes
        // no device: on a PRO X2 SUPERSTRIKE it is "15%, charging", whatever
        // the mouse is really doing. That is how a switched-off mouse ends up
        // on the panel as a nearly flat battery on the cable.
        super::diagnostics::emit_line(&format!(
            "[hidpp] dev{device_index} 0x1004 silent — mouse off the link, not falling back"
        ));
        return recent(device_index);
    }
    if let Some(idx) = get_feature_index(dev, device_index, FEAT_BATTERY_STATUS) {
        if let Some(v) = read_battery_status(dev, device_index, idx) {
            return Some(remember(device_index, note("status(0x1000)", v)));
        }
    }
    // 0x1001 is BatteryVoltage: millivolts, not a percentage, so no use here.
    read_hidpp10_battery(dev, device_index)
        .map(|v| remember(device_index, note("hid++1.0(0x0D)", v)))
        .or_else(|| recent(device_index))
}

/// 0x0005 DeviceNameAndType — the peripheral's own model name. A mouse paired
/// through a LIGHTSPEED receiver inherits the receiver's "USB Receiver" product
/// string over USB, so the name has to be asked for over HID++ instead.
fn read_device_name(dev: &HidDevice, device_index: u8) -> Option<String> {
    let feat_index = get_feature_index(dev, device_index, FEAT_DEVICE_NAME)?;

    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = feat_index;
    msg[3] = call_byte(0x00); // getCount
    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching(dev, LONG_ID, device_index, feat_index, 0x00, 600)?;
    let length = (*body.get(3)? as usize).min(64);
    if length == 0 {
        return None;
    }

    // getDeviceName returns up to 16 characters per call.
    let mut name = String::with_capacity(length);
    while name.len() < length {
        let mut msg = [0u8; LONG_LEN];
        msg[0] = LONG_ID;
        msg[1] = device_index;
        msg[2] = feat_index;
        msg[3] = call_byte(0x01); // getDeviceName
        msg[4] = name.len() as u8;
        drain(dev);
        if !write_msg(dev, &msg) {
            break;
        }
        let Some(body) = read_matching(dev, LONG_ID, device_index, feat_index, 0x01, 600) else {
            break;
        };
        let Some(chunk) = body.get(3..) else {
            break;
        };
        let before = name.len();
        for &byte in chunk {
            if name.len() >= length || byte == 0 {
                break;
            }
            if byte.is_ascii_graphic() || byte == b' ' {
                name.push(byte as char);
            }
        }
        // No progress means the device stopped answering — do not spin.
        if name.len() == before {
            break;
        }
    }

    let trimmed = name.trim();
    looks_like_a_name(trimmed).then(|| trimmed.to_string())
}

/// Whether what came back reads as a product name at all.
///
/// The loop above keeps whatever printable bytes arrive, and a receiver
/// answering for a mouse that has gone to sleep returns a frame filled with one
/// repeated byte. Here that byte is `0x77`, which is how a PRO X2 SUPERSTRIKE
/// came to sit on the panel labelled `wwwwwwww`.
fn looks_like_a_name(name: &str) -> bool {
    let mut rest = name.chars();
    let Some(first) = rest.next() else {
        return false;
    };
    name.len() >= 3 && rest.any(|c| c != first)
}

fn probe_devices(
    dev: &HidDevice,
    product: &str,
    vendor_id: u16,
    product_id: u16,
    indices: &[u8],
) -> (Vec<DeviceReading>, Vec<u8>) {
    let mut out = Vec::new();
    let mut answered = Vec::new();
    for &index in indices {
        if let Some((percent, charging)) = try_device_index(dev, index) {
            answered.push(index);
            let name = cached_name(index)
                .or_else(|| {
                    read_device_name(dev, index)
                        .filter(|found| !is_receiver_name(found))
                        .inspect(|found| remember_name(index, found))
                })
                .unwrap_or_else(|| fallback_label(product));
            let brand = Brand::classify("Logitech", &name);
            let kind = crate::devices::DeviceKind::from_name(&name);
            let mut reading = DeviceReading::ok(brand, &name, "2.4 GHz", percent, charging)
                .ranked(crate::devices::RANK_VENDOR)
                .measured_on(vendor_id, product_id)
                .of_kind(kind);
            reading.mouse_config = mouse_config(dev, product_id, index);
            reading.firmware = features_for(dev, product_id, index).firmware;
            out.push(reading);
        } else if index == DIRECT_INDEX && !is_receiver_name(product) {
            // A wired mouse with no battery still has settings worth a card.
            // Only the device's own interface is asked: an empty receiver slot
            // would cost a timeout per feature lookup on every poll.
            if let Some(config) = mouse_config(dev, product_id, index) {
                answered.push(index);
                let name = cached_name(index)
                    .or_else(|| read_device_name(dev, index).inspect(|found| remember_name(index, found)))
                    .unwrap_or_else(|| fallback_label(product));
                let kind = match crate::devices::DeviceKind::from_name(&name) {
                    crate::devices::DeviceKind::Device if config.dpi.is_some() => crate::devices::DeviceKind::Mouse,
                    other => other,
                };
                let mut reading = DeviceReading::without_battery(Brand::classify("Logitech", &name), &name, "USB")
                    .ranked(crate::devices::RANK_VENDOR)
                    .measured_on(vendor_id, product_id)
                    .of_kind(kind);
                reading.mouse_config = Some(config);
                reading.firmware = features_for(dev, product_id, index).firmware;
                out.push(reading);
            }
        }
    }
    (out, answered)
}

/// The HID++ device index of a peripheral on its own cable or interface.
const DIRECT_INDEX: u8 = 0xFF;

pub(super) fn all_device_indices(product: &str) -> &'static [u8] {
    // Direct peripherals answer on 0xFF; receiver-attached slots use 1..6.
    if is_receiver_name(product) {
        &[1, 2, 3, 4, 5, 6, 0xFF]
    } else {
        &[0xFF, 1, 0, 2, 3, 4, 5, 6]
    }
}

/// Sensor features per (product ID, device slot), with when they were looked up.
fn feature_cache() -> &'static Mutex<HashMap<(u16, u8), (Features, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<(u16, u8), (Features, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Last sensor settings per target, with when they were read.
fn config_cache() -> &'static Mutex<HashMap<String, (MouseConfig, Instant)>> {
    static CACHE: OnceLock<Mutex<HashMap<String, (MouseConfig, Instant)>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Per target: the chosen settings and when they were last written.
type Wanted = HashMap<String, (MouseChange, Option<Instant>)>;

/// What the user chose, and when it was last pushed back to the mouse.
/// Host-mode values are gone after a power cycle; these bring them back.
fn wanted() -> &'static Mutex<Wanted> {
    static WANTED: OnceLock<Mutex<Wanted>> = OnceLock::new();
    WANTED.get_or_init(|| Mutex::new(HashMap::new()))
}

const REAPPLY_GAP: Duration = Duration::from_secs(60);
const CONFIG_TTL: Duration = Duration::from_secs(30);
/// An empty lookup is usually a timed-out one (a busy link, a sleeping
/// mouse), so it is asked again after this instead of being kept for good.
const EMPTY_FEATURES_RETRY: Duration = Duration::from_secs(60);

fn features_for(dev: &HidDevice, product_id: u16, index: u8) -> Features {
    let key = (product_id, index);
    if let Some((found, at)) = feature_cache().lock().unwrap_or_else(|e| e.into_inner()).get(&key) {
        if !found.is_empty() || at.elapsed() < EMPTY_FEATURES_RETRY {
            return found.clone();
        }
    }
    let found = logitech_config::features(dev, index);
    feature_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (found.clone(), Instant::now()));
    found
}

/// The part of `want` the mouse does not currently hold.
fn drift(config: &MouseConfig, want: &MouseChange) -> MouseChange {
    MouseChange {
        dpi: want.dpi.filter(|dpi| config.dpi != Some(*dpi)),
        stage: None,
        polling_hz: want.polling_hz.filter(|hz| config.polling_hz != Some(*hz)),
        button: None,
    }
}

fn mouse_config(dev: &HidDevice, product_id: u16, index: u8) -> Option<MouseConfig> {
    let features = features_for(dev, product_id, index);
    if features.is_empty() {
        return None;
    }
    let target = logitech_config::target(product_id, index);
    let cached = config_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&target)
        .cloned();
    if let Some((config, at)) = &cached {
        if at.elapsed() < CONFIG_TTL {
            return Some(config.clone());
        }
    }
    let mut config = logitech_config::read_config(dev, index, product_id, &features);
    if let Some(current) = &config {
        let mut wanted = wanted().lock().unwrap_or_else(|e| e.into_inner());
        if let Some((want, last)) = wanted.get_mut(&target) {
            let missing = drift(current, want);
            if !missing.is_empty() && last.is_none_or(|at| at.elapsed() >= REAPPLY_GAP) {
                *last = Some(Instant::now());
                if logitech_config::write(dev, index, &features, &missing).is_ok() {
                    config = logitech_config::read_config(dev, index, product_id, &features).or(config);
                }
            }
        }
    }
    match config {
        Some(config) => {
            config_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(target, (config.clone(), Instant::now()));
            Some(config)
        }
        None => cached.map(|(config, _)| config),
    }
}

/// Change a Logitech mouse's DPI or report rate, addressed by its target.
pub fn apply(product_id: u16, index: u8, change: &MouseChange) -> Result<MouseConfig, String> {
    hid::with_api(|api| {
        let path = api
            .device_list()
            .filter(|d| d.vendor_id() == LOGITECH_VID && d.product_id() == product_id)
            .filter(|d| is_hidpp_interface(d.usage_page(), d.usage()))
            .max_by_key(|d| device_score(d))
            .map(|d| d.path().to_owned())
            .ok_or("the mouse is not connected")?;
        let dev = api.open_path(&path).map_err(|e| e.to_string())?;
        let features = features_for(&dev, product_id, index);
        let current = logitech_config::read_config(&dev, index, product_id, &features)
            .ok_or("the mouse did not answer; is it awake?")?;
        mouse::validate(&current, change)?;
        logitech_config::write(&dev, index, &features, change)?;
        let target = logitech_config::target(product_id, index);
        {
            let mut wanted = wanted().lock().unwrap_or_else(|e| e.into_inner());
            let entry = wanted.entry(target.clone()).or_insert((MouseChange::default(), None));
            entry.0.dpi = change.dpi.or(entry.0.dpi);
            entry.0.polling_hz = change.polling_hz.or(entry.0.polling_hz);
            entry.1 = Some(Instant::now());
        }
        let updated = logitech_config::read_config(&dev, index, product_id, &features)
            .ok_or("the mouse did not answer after the change")?;
        config_cache()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(target, (updated.clone(), Instant::now()));
        Ok(updated)
    })?
}

pub fn receiver_present() -> bool {
    hid::with_api(|api| {
        api.device_list().any(|d| {
            d.vendor_id() == LOGITECH_VID
                && pid_allowed(d.product_id())
                && is_hidpp_interface(d.usage_page(), d.usage())
        })
    })
    .unwrap_or(false)
}

pub fn read_all() -> Vec<DeviceReading> {
    let ranked: Vec<(i32, CString, String, u16, u16)> = match hid::with_api(|api| {
        let mut ranked: Vec<(i32, CString, String, u16, u16)> = api
            .device_list()
            .filter(|d| d.vendor_id() == LOGITECH_VID)
            .filter(|d| pid_allowed(d.product_id()))
            .filter(|d| is_hidpp_interface(d.usage_page(), d.usage()))
            .map(|d| {
                (
                    device_score(d),
                    d.path().to_owned(),
                    product_label(d.product_string()),
                    d.vendor_id(),
                    d.product_id(),
                )
            })
            .collect();
        ranked.sort_by_key(|(score, _, _, _, _)| Reverse(*score));
        ranked
    }) {
        Ok(v) => v,
        Err(e) => {
            return vec![DeviceReading::failed(
                Brand::logitech(),
                "Logitech",
                "",
                e,
                false,
            )]
        }
    };

    if ranked.is_empty() {
        reset_probe_memory_if_topology_changed(std::iter::empty());
        return vec![DeviceReading::failed(
            Brand::logitech(),
            "Logitech",
            "",
            "No Logitech HID++ device found.",
            false,
        )];
    }

    reset_probe_memory_if_topology_changed(
        ranked
            .iter()
            .map(|(_, path, _, _, _)| path.to_bytes().to_vec()),
    );

    let mut out = Vec::new();
    // Each receiver is opened and probed outside the shared HID lock; its
    // HID++ timeouts must not hold up the other readers.
    {
        for (_, path, product, vid, pid) in &ranked {
            let key = path.to_bytes().to_vec();
            let now = Instant::now();
            let (indices, full) = {
                let cache = probe_memory().lock().unwrap_or_else(|e| e.into_inner());
                probe_plan(cache.get(&key), now, all_device_indices(product))
            };
            if indices.is_empty() {
                continue;
            }
            if let Ok(dev) = hid::open(path) {
                let (found, answered) = probe_devices(&dev, product, *vid, *pid, &indices);
                if full {
                    let mut cache = probe_memory().lock().unwrap_or_else(|e| e.into_inner());
                    cache.insert(
                        key,
                        ProbeMemory {
                            indices: answered,
                            last_full: now,
                        },
                    );
                }
                for d in found {
                    if !out
                        .iter()
                        .any(|existing: &DeviceReading| existing.product == d.product)
                    {
                        out.push(d);
                    }
                }
            }
        }
    }

    if out.is_empty() {
        let (_, _, product, vendor_id, product_id) = &ranked[0];
        vec![DeviceReading::failed(
            Brand::logitech(),
            product,
            "2.4 GHz",
            "HID++ device found but battery feature did not respond.",
            true,
        )
        .measured_on(*vendor_id, *product_id)]
    } else {
        out
    }
}

#[cfg(test)]
mod live_tests {
    use super::*;

    /// Against real hardware, and it writes: nudges DPI and report rate,
    /// checks each by reading back, then restores them.
    /// `cargo test logitech_live_write -- --ignored --nocapture --test-threads=1`
    #[test]
    #[ignore]
    fn logitech_live_write() {
        let (pid, index) = (0xC54D, 1);
        // An empty change is refused after the read, so nothing is written.
        assert!(apply(pid, index, &MouseChange::default()).is_err());
        let current = hid::with_api(|api| {
            let path = api
                .device_list()
                .filter(|d| d.vendor_id() == LOGITECH_VID && d.product_id() == pid)
                .filter(|d| is_hidpp_interface(d.usage_page(), d.usage()))
                .max_by_key(|d| device_score(d))
                .map(|d| d.path().to_owned())
                .unwrap();
            let dev = api.open_path(&path).unwrap();
            let features = logitech_config::features(&dev, index);
            logitech_config::read_config(&dev, index, pid, &features)
        })
        .unwrap()
        .expect("mouse asleep?");
        println!("before: dpi {:?} rate {:?}", current.dpi, current.polling_hz);
        let dpi = current.dpi.unwrap();
        let other_dpi = if dpi == 1650 { 1600 } else { 1650 };
        let rate = current.polling_hz.unwrap();
        let other_rate = if rate == 1000 { 500 } else { 1000 };

        let changed = apply(
            pid,
            index,
            &MouseChange { dpi: Some(other_dpi), polling_hz: Some(other_rate), ..Default::default() },
        );
        println!("changed: {changed:?}");
        let restored = apply(pid, index, &MouseChange { dpi: Some(dpi), polling_hz: Some(rate), ..Default::default() });
        println!("restored: {restored:?}");
        // Leave nothing behind for the re-apply logic of a later run.
        wanted().lock().unwrap().clear();
        let changed = changed.unwrap();
        assert_eq!((changed.dpi, changed.polling_hz), (Some(other_dpi), Some(other_rate)));
        let restored = restored.unwrap();
        assert_eq!((restored.dpi, restored.polling_hz), (Some(dpi), Some(rate)));

        // HITS on the left button: one actuation step and the haptics level.
        if let Some(left) = current.buttons.first().cloned() {
            println!("left before: {left:?}");
            let act = if left.actuation < left.max_actuation { left.actuation + 1 } else { left.actuation - 1 };
            let hap = if left.haptics > 0 { 0 } else { 1 };
            let set = |actuation, haptics| MouseChange {
                button: Some(AnalogChange { index: 0, actuation: Some(actuation), rapid_trigger: None, haptics: Some(haptics) }),
                ..Default::default()
            };
            let changed = apply(pid, index, &set(act, hap));
            println!("left changed: {:?}", changed.as_ref().map(|c| c.buttons.first().cloned()));
            let restored = apply(pid, index, &set(left.actuation, left.haptics));
            println!("left restored: {:?}", restored.as_ref().map(|c| c.buttons.first().cloned()));
            let changed = changed.unwrap().buttons[0].clone();
            assert_eq!((changed.actuation, changed.haptics), (act, hap));
            assert_eq!(changed.rapid_trigger, left.rapid_trigger, "rapid trigger untouched");
            assert_eq!(restored.unwrap().buttons[0], left);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{looks_like_a_name, probe_plan, ProbeMemory};
    use std::time::{Duration, Instant};

    #[test]
    fn known_slot_is_probed_without_waiting_for_empty_receiver_slots() {
        let now = Instant::now();
        let memory = ProbeMemory {
            indices: vec![1],
            last_full: now,
        };
        assert_eq!(probe_plan(Some(&memory), now, &[1, 2, 3]), (vec![1], false));
    }

    #[test]
    fn full_sweep_eventually_discovers_newly_paired_slots() {
        let now = Instant::now();
        let memory = ProbeMemory {
            indices: vec![1],
            last_full: now - Duration::from_secs(21),
        };
        assert_eq!(
            probe_plan(Some(&memory), now, &[1, 2, 3]),
            (vec![1, 2, 3], true)
        );
    }

    #[test]
    fn empty_receiver_slot_is_retried_after_short_pause() {
        let now = Instant::now();
        let memory = ProbeMemory {
            indices: vec![],
            last_full: now,
        };
        assert_eq!(probe_plan(Some(&memory), now, &[1, 2]), (vec![], false));
        assert_eq!(
            probe_plan(Some(&memory), now + Duration::from_secs(10), &[1, 2]),
            (vec![1, 2], true)
        );
    }

    #[test]
    fn a_real_model_name_passes() {
        assert!(looks_like_a_name("PRO X2 SUPERSTRIKE"));
        assert!(looks_like_a_name("MX Master 3S"));
    }

    /// What a sleeping mouse's receiver actually returned: one byte, repeated.
    #[test]
    fn a_filled_buffer_is_not_a_name() {
        assert!(!looks_like_a_name("wwwwwwww"));
        assert!(!looks_like_a_name("\u{7f}\u{7f}\u{7f}\u{7f}"));
        assert!(!looks_like_a_name("        ".trim()));
    }

    #[test]
    fn nothing_and_near_nothing_are_refused() {
        assert!(!looks_like_a_name(""));
        assert!(!looks_like_a_name("K"));
        assert!(
            !looks_like_a_name("ab"),
            "two characters is not a product name"
        );
    }
}
