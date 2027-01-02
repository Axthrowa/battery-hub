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
use super::mouse::{self, MouseChange, MouseConfig, NO_ONBOARD_MODE};
#[cfg(test)]
use super::mouse::AnalogChange;
use super::{write_gate, Brand, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::{drain, HidDevice};
use super::target::Target;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::ffi::{CStr, CString};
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

/// Receivers and mice stuck in a bootloader (fwupd's logitech-hidpp.quirk)
/// enumerate with the same vendor page and answer HID++ with a firmware
/// update, not a battery: nothing is sent to them.
const BOOTLOADER_PIDS: &[u16] = &[0xAAAA, 0xAAAC, 0xAAAD, 0xAAAE, 0xAAE5, 0xAAF8, 0xAB07];

pub(super) fn writes_to(t: &Target) -> bool {
    t.vendor_id == LOGITECH_VID
        && pid_allowed(t.product_id)
        && !BOOTLOADER_PIDS.contains(&t.product_id)
        && is_hidpp_interface(t.usage_page, t.usage)
}

fn pid_allowed(pid: u16) -> bool {
    match hid::LOGITECH_PID_OVERRIDE {
        Some(only) => pid == only,
        None => true, // any Logitech device on an HID++ interface
    }
}

mod hidpp;
pub(super) use hidpp::{read_answer_as, unified_battery_direct, write_msg};
use hidpp::*;

/// Last real level per device slot.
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

fn reading_cache() -> &'static Mutex<HashMap<Slot, LastReading>> {
    static CACHE: OnceLock<Mutex<HashMap<Slot, LastReading>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Receiver slots seen to carry UnifiedBattery.
///
/// Which feature a device answers on is a property of the device, not of the
/// poll, so it is worth remembering — and it is the only way to tell a mouse
/// that has gone off the link from one whose feature lookup merely stumbled.
fn unified_slots() -> &'static Mutex<HashSet<Slot>> {
    static SLOTS: OnceLock<Mutex<HashSet<Slot>>> = OnceLock::new();
    SLOTS.get_or_init(|| Mutex::new(HashSet::new()))
}

fn note_unified(key: &Slot) {
    if let Ok(mut slots) = unified_slots().lock() {
        slots.insert(key.clone());
    }
}

type NameCache = HashMap<Slot, (String, Option<Features>)>;

/// Resolved model name per device slot, with the features it was given along with.
///
/// Asking costs three HID++ round trips and the answer does not change while
/// the mouse stays paired, so it is asked once. That also means a mouse that
/// has fallen asleep keeps the name it gave when it was awake, instead of
/// whatever its silence spells out.
fn name_cache() -> &'static Mutex<NameCache> {
    static CACHE: OnceLock<Mutex<NameCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// The features the slot's device answered with last; `None` while it is silent.
fn answered_features(key: &Slot) -> Option<Features> {
    feature_cache().lock().unwrap_or_else(|e| e.into_inner()).get(key)?.0.clone().ok()
}

/// The name kept for this slot, unless another device answers there by now.
fn cached_name(key: &Slot) -> Option<String> {
    let (name, had) = name_cache().lock().ok()?.get(key).cloned()?;
    let replaced = had.zip(answered_features(key)).is_some_and(|(had, has)| had.is_other_mouse(&has));
    (!replaced).then_some(name)
}

fn remember_name(key: &Slot, name: &str) {
    let features = answered_features(key);
    if let Ok(mut cache) = name_cache().lock() {
        cache.insert(key.clone(), (name.to_string(), features));
    }
}

fn carries_unified(key: &Slot) -> bool {
    unified_slots()
        .lock()
        .map(|slots| slots.contains(key))
        .unwrap_or(false)
}

fn remember(key: &Slot, value: (u8, bool)) -> (u8, bool) {
    if let Ok(mut cache) = reading_cache().lock() {
        cache.insert(
            key.clone(),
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
fn recent(key: &Slot) -> Option<(u8, bool)> {
    reading_cache().lock().ok().and_then(|cache| {
        cache
            .get(key)
            .filter(|last| last.at.elapsed() < READING_TTL)
            .map(|last| (last.percent, false))
    })
}

fn try_device_index(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    let key = slot(dev, device_index);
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
        note_unified(&key);
        return read_unified_battery(dev, device_index, idx)
            .map(|v| remember(&key, note("unified(0x1004)", v)))
            .or_else(|| recent(&key));
    }
    // Only a device that says it lacks 0x1004 is asked the older features. An
    // unanswered lookup — the first poll after launch, before `carries_unified`
    // has learned anything, or the mouse moving onto its cable — gave the same
    // "15%, charging" from 0x1000 on a full PRO X2 SUPERSTRIKE.
    if unified.is_err() || carries_unified(&key) {
        // This slot has answered on 0x1004 before and cannot now, which means
        // the mouse is off the link — switched off, or asleep. The receiver
        // will still answer for it on 0x1000, and what it says there describes
        // no device: on a PRO X2 SUPERSTRIKE it is "15%, charging", whatever
        // the mouse is really doing. That is how a switched-off mouse ends up
        // on the panel as a nearly flat battery on the cable.
        super::diagnostics::emit_line(&format!(
            "[hidpp] dev{device_index} 0x1004 silent — mouse off the link, not falling back"
        ));
        return recent(&key);
    }
    if let Some(idx) = get_feature_index(dev, device_index, FEAT_BATTERY_STATUS) {
        if let Some(v) = read_battery_status(dev, device_index, idx) {
            return Some(remember(&key, note("status(0x1000)", v)));
        }
    }
    // 0x1001 is BatteryVoltage: millivolts, not a percentage, so no use here.
    read_hidpp10_battery(dev, device_index)
        .map(|v| remember(&key, note("hid++1.0(0x0D)", v)))
        .or_else(|| recent(&key))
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
        let key = slot(dev, index);
        if let Some((percent, charging)) = try_device_index(dev, index) {
            answered.push(index);
            // Before the name: they tell whether it is still the same device.
            let mouse_config = mouse_config(dev, product_id, index);
            let firmware = features_for(dev, index).firmware;
            let name = cached_name(&key)
                .or_else(|| {
                    read_device_name(dev, index)
                        .filter(|found| !is_receiver_name(found))
                        .inspect(|found| remember_name(&key, found))
                })
                .unwrap_or_else(|| fallback_label(product));
            let brand = Brand::classify("Logitech", &name);
            let kind = crate::devices::DeviceKind::from_name(&name);
            let mut reading = DeviceReading::ok(brand, &name, "2.4 GHz", percent, charging)
                .ranked(crate::devices::RANK_VENDOR)
                .measured_on(vendor_id, product_id)
                .of_kind(kind);
            reading.mouse_config = mouse_config;
            reading.firmware = firmware;
            out.push(reading);
        } else if index == DIRECT_INDEX && !is_receiver_name(product) {
            // A wired mouse with no battery still has settings worth a card.
            // Only the device's own interface is asked: an empty receiver slot
            // would cost a timeout per feature lookup on every poll.
            if let Some(config) = mouse_config(dev, product_id, index) {
                answered.push(index);
                let name = cached_name(&key)
                    .or_else(|| read_device_name(dev, index).inspect(|found| remember_name(&key, found)))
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
                reading.firmware = features_for(dev, index).firmware;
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

/// One device: the HID path of the interface it answers on and its index
/// there. The product ID would not do, two identical receivers share it.
type Slot = (CString, u8);

fn slot(dev: &HidDevice, index: u8) -> Slot {
    (dev.path().to_owned(), index)
}

/// What a device was learned to have, or why it could not be.
type Learned = Result<Features, &'static str>;
type FeatureCache = HashMap<Slot, (Learned, Instant)>;

/// Sensor features per device slot, with when they were looked up.
fn feature_cache() -> &'static Mutex<FeatureCache> {
    static CACHE: OnceLock<Mutex<FeatureCache>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Sensor settings, and when they were read; `None` has the next poll ask.
type ReadConfig = (MouseConfig, Option<Instant>);

/// Last sensor settings per device slot.
fn config_cache() -> &'static Mutex<HashMap<Slot, ReadConfig>> {
    static CACHE: OnceLock<Mutex<HashMap<Slot, ReadConfig>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// What the user chose, and when it was last pushed back to the mouse.
struct Wanted {
    change: MouseChange,
    /// Of the mouse it was chosen on. A slot outlives the mouse paired to it,
    /// and what was chosen on one is not pushed to the next.
    features: Features,
    last: Option<Instant>,
}

/// The chosen settings per device slot. Host-mode values are gone after a
/// power cycle; these bring them back.
fn wanted() -> &'static Mutex<HashMap<Slot, Wanted>> {
    static WANTED: OnceLock<Mutex<HashMap<Slot, Wanted>>> = OnceLock::new();
    WANTED.get_or_init(|| Mutex::new(HashMap::new()))
}

const REAPPLY_GAP: Duration = Duration::from_secs(60);
const CONFIG_TTL: Duration = Duration::from_secs(30);
/// A lookup that came back empty or went unanswered, in whole or in part (a
/// busy link, a sleeping mouse), is asked again after this instead of being
/// kept for good.
const EMPTY_FEATURES_RETRY: Duration = Duration::from_secs(60);

/// What was learned before; an empty or failed result only until `retry`. An
/// incomplete one can be used, so it always waits out the full time: a mouse
/// that never answers everything would be learned anew for each change.
fn known_features(key: &Slot, retry: Duration) -> Option<Learned> {
    let cache = feature_cache().lock().unwrap_or_else(|e| e.into_inner());
    let (learned, at) = cache.get(key)?;
    let keep = match learned {
        Ok(found) if found.incomplete => at.elapsed() < EMPTY_FEATURES_RETRY,
        Ok(found) if !found.is_empty() => true,
        _ => at.elapsed() < retry,
    };
    keep.then(|| learned.clone())
}

fn learn_features(dev: &HidDevice, index: u8) -> Learned {
    let found = logitech_config::features(dev, index);
    feature_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(slot(dev, index), (found.clone(), Instant::now()));
    found
}

/// The features as last seen, to show. Talking through their indices takes
/// `confirmed_features`.
fn features_for(dev: &HidDevice, index: u8) -> Features {
    known_features(&slot(dev, index), EMPTY_FEATURES_RETRY)
        .unwrap_or_else(|| learn_features(dev, index))
        .unwrap_or_default()
}

/// The features for a conversation on this handle: just looked up, or
/// remembered and confirmed. `TABLE_CHANGED` says that another mouse sits in
/// the slot now, seen by its table or by a choice made on a different one;
/// what was remembered is forgotten, and the next call goes on with the new
/// mouse. A mouse that does not answer stays known.
fn confirmed_features(dev: &HidDevice, index: u8, retry: Duration) -> Learned {
    let key = slot(dev, index);
    let features = match known_features(&key, retry) {
        None => learn_features(dev, index)?,
        Some(known) => {
            let known = known?;
            let confirmed = logitech_config::confirm(dev, index, &known);
            if confirmed == Err(logitech_config::TABLE_CHANGED) {
                feature_cache().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
                config_cache().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
            }
            confirmed?;
            known
        }
    };
    // Also catches a mouse paired while its receiver was unplugged: the
    // features were forgotten then, so there was nothing to confirm. Empty
    // ones are never written to, so they decide nothing.
    if features.is_empty() {
        return Ok(features);
    }
    let mut wanted = wanted().lock().unwrap_or_else(|e| e.into_inner());
    if wanted.get(&key).is_some_and(|want| want.features.is_other_mouse(&features)) {
        wanted.remove(&key);
        config_cache().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        return Err(logitech_config::TABLE_CHANGED);
    }
    // A choice made on an incomplete look gets the full one to compare with.
    if let Some(want) = wanted.get_mut(&key).filter(|want| want.features.incomplete) {
        want.features = features.clone();
    }
    Ok(features)
}

fn last_config(key: &Slot) -> Option<ReadConfig> {
    config_cache().lock().unwrap_or_else(|e| e.into_inner()).get(key).cloned()
}

/// The part of `want` the mouse does not currently hold.
fn drift(config: &MouseConfig, want: &MouseChange) -> MouseChange {
    MouseChange {
        dpi: want.dpi.filter(|dpi| config.dpi != Some(*dpi)),
        stage: None,
        polling_hz: want.polling_hz.filter(|hz| config.polling_hz != Some(*hz)),
        button: None,
        onboard: false,
    }
}

fn mouse_config(dev: &HidDevice, product_id: u16, index: u8) -> Option<MouseConfig> {
    let key = slot(dev, index);
    if let Some((config, at)) = last_config(&key) {
        if at.is_some_and(|at| at.elapsed() < CONFIG_TTL) {
            return Some(config);
        }
    }
    let mut features = confirmed_features(dev, index, EMPTY_FEATURES_RETRY);
    // Another mouse can be noticed twice: by its table, then by the old choice.
    for _ in 0..2 {
        if features == Err(logitech_config::TABLE_CHANGED) {
            features = confirmed_features(dev, index, EMPTY_FEATURES_RETRY);
        }
    }
    let Ok(features) = features else {
        return last_config(&key).map(|(config, _)| config);
    };
    if features.is_empty() {
        return None;
    }
    let mut config = logitech_config::read_config(dev, index, product_id, &features);
    let mut read_at = Some(Instant::now());
    if let Some(current) = &config {
        // Nobody asked for this write just now, so it waits for a full look.
        let missing = wanted()
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&key)
            .filter(|_| !features.incomplete)
            .map(|want| drift(current, &want.change))
            .unwrap_or_default();
        if !missing.is_empty() {
            // shortcut: G HUB opened and closed again between two reads goes
            // unnoticed, and the old choice is written over what was set there.
            // That is up to a minute (`CONFIG_TTL`, and the tray's poll interval
            // while a receiver is in), and longer while the mouse does not
            // answer. Watch for G HUB's process to start if it matters.
            //
            // Asked even when the re-apply is not due yet: G HUB can be closed
            // again by then, and what the user set there would be overwritten.
            let refused = write_gate::check(LOGITECH_VID).is_err();
            let due = {
                let mut wanted = wanted().lock().unwrap_or_else(|e| e.into_inner());
                if refused {
                    wanted.remove(&key);
                }
                wanted
                    .get_mut(&key)
                    .filter(|want| want.last.is_none_or(|at| at.elapsed() >= REAPPLY_GAP))
                    .map(|want| want.last = Some(Instant::now()))
                    .is_some()
            };
            // What was chosen stays chosen however this ends.
            let chosen = &mut MouseChange::default();
            if due {
                // Part of a failed one may have reached the mouse.
                read_at = None;
                if logitech_config::write(dev, index, &features, &missing, chosen).is_ok() {
                    if let Some(updated) = logitech_config::read_config(dev, index, product_id, &features) {
                        config = Some(updated);
                        read_at = Some(Instant::now());
                    }
                }
            }
        }
    }
    match config {
        Some(config) => {
            config_cache()
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(key, (config.clone(), read_at));
            Some(config)
        }
        None => last_config(&key).map(|(config, _)| config),
    }
}

/// Which of its device's interfaces and collections a path opens. The rest of
/// the path cannot say whether two belong to one device: the instance part
/// differs per interface, and over Bluetooth there is an address in it. But no
/// device has the same interface and collection twice.
fn collection(path: &CStr) -> Vec<String> {
    let path = path.to_string_lossy().to_ascii_lowercase();
    path.split(['#', '&']).filter(|part| part.starts_with("mi_") || part.starts_with("col")).map(str::to_owned).collect()
}

/// The best-scored interface of one product. Only the path tells two receivers
/// of one model apart and the target does not carry it, so with both connected
/// the change is refused rather than sent to a guess.
fn best_path(candidates: Vec<(i32, CString)>) -> Result<CString, String> {
    let best = candidates.iter().map(|(score, _)| *score).max();
    let top: Vec<CString> =
        candidates.into_iter().filter(|(score, _)| Some(*score) == best).map(|(_, path)| path).collect();
    let mut seen = HashSet::new();
    if !top.iter().all(|path| seen.insert(collection(path))) {
        return Err("two identical receivers are connected; unplug one to change settings".into());
    }
    // The first of equals, which is also the one `read_all` shows.
    top.into_iter().next().ok_or_else(|| "the mouse is not connected".into())
}

/// Change a Logitech mouse's DPI or report rate, or return it to its onboard
/// profile, addressed by its target.
pub fn apply(product_id: u16, index: u8, change: &MouseChange) -> Result<MouseConfig, String> {
    let candidates = hid::with_api(|api| {
        api.device_list()
            .filter(|d| writes_to(&Target::from(*d)) && d.product_id() == product_id)
            .map(|d| (device_score(d), d.path().to_owned()))
            .collect()
    })?;
    change_settings(&hid::open(&best_path(candidates)?)?, product_id, index, change)
}

fn change_settings(dev: &HidDevice, product_id: u16, index: u8, change: &MouseChange) -> Result<MouseConfig, String> {
    // Someone is waiting for this one, so a failed learning is not left for later.
    let features = confirmed_features(dev, index, Duration::ZERO)?;
    let current = logitech_config::read_config(dev, index, product_id, &features)
        .ok_or("the mouse did not answer; is it awake?")?;
    mouse::validate(&current, change)?;
    let key = slot(dev, index);
    if change.onboard && features.onboard.is_none() {
        return Err(NO_ONBOARD_MODE.into());
    }
    // Part of a change that fails may have reached the mouse, so until one has
    // gone through the next poll asks it again.
    if let Some((_, read_at)) = config_cache().lock().unwrap_or_else(|e| e.into_inner()).get_mut(&key) {
        *read_at = None;
    }
    if change.onboard {
        // Before the release: one that timed out may still have worked, and
        // the re-apply would take the mouse back to host mode.
        wanted().lock().unwrap_or_else(|e| e.into_inner()).remove(&key);
        logitech_config::release(dev, index, &features)?;
    } else {
        // The lease on the device keeps the slot's choice as it is meanwhile.
        let earlier =
            wanted().lock().unwrap_or_else(|e| e.into_inner()).get(&key).map(|want| want.change.clone()).unwrap_or_default();
        let mut chosen = earlier.clone();
        let written = logitech_config::write(dev, index, &features, change, &mut chosen);
        if written.is_ok() || chosen != earlier {
            let mut wanted = wanted().lock().unwrap_or_else(|e| e.into_inner());
            let entry = wanted.entry(key.clone()).or_insert_with(|| Wanted {
                change: MouseChange::default(),
                features: features.clone(),
                last: None,
            });
            entry.change = chosen;
            entry.last = Some(Instant::now());
        }
        written?;
    }
    let updated = logitech_config::read_config(dev, index, product_id, &features)
        .ok_or("the mouse did not answer after the change")?;
    config_cache()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(key, (updated.clone(), Some(Instant::now())));
    Ok(updated)
}

pub fn receiver_present() -> bool {
    hid::with_api(|api| {
        api.device_list().any(|d| writes_to(&Target::from(d)))
    })
    .unwrap_or(false)
}

pub fn read_all() -> Vec<DeviceReading> {
    let ranked: Vec<(i32, CString, String, u16, u16)> = match hid::with_api(|api| {
        let mut ranked: Vec<(i32, CString, String, u16, u16)> = api
            .device_list()
            .filter(|d| writes_to(&Target::from(*d)))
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

    match (out.is_empty(), ranked.first()) {
        (true, Some((_, _, product, vendor_id, product_id))) => vec![DeviceReading::failed(
            Brand::logitech(),
            product,
            "2.4 GHz",
            "HID++ device found but battery feature did not respond.",
            true,
        )
        .measured_on(*vendor_id, *product_id)],
        _ => out,
    }
}

#[cfg(test)]
mod live_tests;

#[cfg(test)]
mod tests;
