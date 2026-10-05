// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Multi-brand battery hub — specialized readers + generic Windows/BLE/HID discovery.

mod ajazz;
mod ajazz_config;
mod aula;
pub mod ble_gatt;
mod brand;
mod corsair;
mod catalog;
pub mod diagnostics;
pub mod discover;
pub mod hid;
mod hid_battery;
mod headsets;
mod hid_descriptor;
mod hyperx;
mod kind;
pub mod learned;
mod logitech;
mod logitech_config;
mod logitech_headset;
mod mouse;
mod razer;
mod razer_config;
pub mod report;
pub mod soundcore;
#[cfg(windows)]
mod soundcore_rfcomm;
mod known;
mod steelseries;
pub mod stepped;
mod windows_battery;
mod wireless_inventory;

pub use brand::Brand;
pub use kind::DeviceKind;
pub use mouse::{MouseChange, MouseConfig};

use serde::Serialize;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

/// What a reading is worth when two sources describe the same product.
///
/// Several readers can reach the same device at once — the vendor's own frame,
/// the battery field in its descriptor, a byte the user pointed at, a value
/// Windows cached when it last paired. They do not deserve equal weight, and
/// picking by transport alone cannot separate two sources that share a radio.
pub const RANK_GENERIC: u8 = 10;
pub const RANK_TAUGHT: u8 = 20;
pub const RANK_DESCRIPTOR: u8 = 30;
pub const RANK_VENDOR: u8 = 40;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceReading {
    pub brand: Brand,
    pub brand_label: String,
    /// Stable Windows endpoint / receiver identity where the platform exposes
    /// one.  Empty on legacy vendor readers that cannot distinguish two
    /// identical peripherals behind the same receiver yet.
    pub device_id: String,
    /// Reported vendor and model are kept apart from the display name so the
    /// UI does not have to guess where the brand ends and the model begins.
    pub manufacturer: String,
    pub model: String,
    /// Windows device metadata thumbnail, encoded as a data URI.  `None`
    /// falls back to the bundled kind illustration in the UI.
    pub image: Option<String>,
    /// Curated identity and offline artwork, when a specific model matches.
    pub catalog_id: Option<String>,
    /// `hardware` for a model-specific VID/PID, `name` for an exact name alias.
    pub identity_confidence: Option<String>,
    pub catalog_logo: Option<String>,
    pub catalog_image: Option<String>,
    /// Internal marker for a USB receiver placeholder. It is intentionally
    /// not part of the frontend contract; it only narrows VID/PID merging so
    /// two real peripherals behind the same receiver are never collapsed.
    #[serde(skip)]
    pub receiver_only: bool,
    pub ok: bool,
    pub percent: Option<u8>,
    /// For a device that only reports coarse steps (a Soundcore speaker
    /// counts 0–5), the range its step covers; `percent` is then the middle.
    pub percent_range: Option<[u8; 2]>,
    pub charging: bool,
    pub transport: String,
    pub product: String,
    pub error: Option<String>,
    /// Dongle / receiver / paired radio is present even if SOC could not be read.
    pub present: bool,
    /// Read from a byte the user confirmed by sight (see `learned`).
    pub taught: bool,
    /// A taught byte that has stopped looking like a reading: same report, poll
    /// after poll, for hours. Shown, but not as a measurement.
    pub unverified: bool,
    /// Which kind of source produced this, one of the `RANK_*` constants.
    pub rank: u8,
    /// USB ids of the hardware behind the reading, `0` where a reader cannot
    /// say (Bluetooth names, COM ports). Two sources describing the same ids
    /// are the same device however differently they spell its name.
    pub vendor_id: u16,
    pub product_id: u16,
    /// Keyboard, mouse, headset — what to draw when nobody has given the
    /// device artwork and its brand has no logo.
    pub kind: DeviceKind,
    /// On the cable with nothing left to take. Devices keep reporting that they
    /// are charging while they sit at full, so "charging" alone would leave a
    /// finished device looking like it is still filling up.
    pub full: bool,
    /// When Battery Hub observed this device complete its latest charge.
    pub full_charged_at_ms: Option<u64>,
    /// Wall-clock time from that full charge until the next charge began.
    /// While the cycle is still open this is refreshed on every poll.
    pub battery_runtime_ms: Option<u64>,
    /// Duration of the most recently completed full-to-recharge cycle.
    pub previous_battery_runtime_ms: Option<u64>,
    /// Percentage points used since the recorded full charge.
    /// While the cycle is open this follows the live level; once the next
    /// charge starts it stays at the amount that cycle actually used.
    pub consumed_percent: Option<u8>,
    /// Percentage points used during the previous completed cycle.
    pub previous_consumed_percent: Option<u8>,
    /// Time the device was actually on since that full charge: polls that
    /// found it awake and off the cable, a few minutes apart at most. Sleep,
    /// switched-off hours and the app being closed do not count.
    pub battery_active_ms: Option<u64>,
    /// The same for the most recently completed cycle.
    pub previous_battery_active_ms: Option<u64>,
    /// Points used per time in use over the device's recent life (any
    /// discharge, not only from a full charge): the learned drain rate.
    pub drain_points: Option<u32>,
    pub drain_ms: Option<u64>,
    /// True once the device has begun its next charge and the runtime is final.
    pub battery_runtime_complete: bool,
    /// Sensor settings read back from a mouse that exposes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouse_config: Option<MouseConfig>,
    pub updated_at_ms: u64,
}

impl DeviceReading {
    pub fn ok(
        brand: Brand,
        product: impl Into<String>,
        transport: impl Into<String>,
        percent: u8,
        charging: bool,
    ) -> Self {
        let brand_label = brand.label();
        let product = product.into();
        Self {
            brand,
            manufacturer: brand_label.clone(),
            model: product.clone(),
            brand_label,
            device_id: String::new(),
            image: None,
            catalog_id: None,
            identity_confidence: None,
            catalog_logo: None,
            catalog_image: None,
            receiver_only: false,
            ok: true,
            percent: Some(percent.min(100)),
            percent_range: None,
            charging,
            full: charging && percent >= 100,
            full_charged_at_ms: None,
            battery_runtime_ms: None,
            previous_battery_runtime_ms: None,
            consumed_percent: None,
            previous_consumed_percent: None,
            battery_active_ms: None,
            previous_battery_active_ms: None,
            drain_points: None,
            drain_ms: None,
            battery_runtime_complete: false,
            mouse_config: None,
            transport: transport.into(),
            product,
            error: None,
            present: true,
            taught: false,
            unverified: false,
            rank: RANK_GENERIC,
            vendor_id: 0,
            product_id: 0,
            kind: DeviceKind::Device,
            updated_at_ms: now_ms(),
        }
    }

    /// A connected device with no battery to report — a wired mouse — shown
    /// for its settings rather than a level.
    pub fn without_battery(brand: Brand, product: impl Into<String>, transport: impl Into<String>) -> Self {
        Self {
            percent: None,
            charging: false,
            full: false,
            ..Self::ok(brand, product, transport, 0, false)
        }
    }

    /// A stepped level estimated inside its step (see `stepped`): the
    /// percentage is the estimate, the range what the device itself said.
    pub fn estimated(mut self, estimate: stepped::Estimate) -> Self {
        self.percent = Some(estimate.percent);
        self.percent_range = Some([estimate.low, estimate.high]);
        self.full = estimate.full;
        self
    }

    /// The level as shown: `~%84` for an estimate inside a step, `%64`
    /// otherwise.
    pub fn level_text(&self) -> Option<String> {
        match (self.percent_range, self.percent) {
            (Some([low, high]), Some(percent)) if low != high && !self.full => Some(format!("~%{percent}")),
            (_, Some(percent)) => Some(format!("%{percent}")),
            _ => None,
        }
    }

    /// Raise a reading above the generic default — see the `RANK_*` constants.
    pub fn ranked(mut self, rank: u8) -> Self {
        self.rank = rank;
        self
    }

    /// Name the hardware this was read from, so sources can be matched by ids
    /// rather than by how each of them happens to spell the product.
    pub fn measured_on(mut self, vendor_id: u16, product_id: u16) -> Self {
        self.vendor_id = vendor_id;
        self.product_id = product_id;
        self
    }

    /// Attach platform identity and the uncombined manufacturer/model labels.
    pub fn identified_as(
        mut self,
        device_id: impl Into<String>,
        manufacturer: impl Into<String>,
        model: impl Into<String>,
    ) -> Self {
        self.device_id = device_id.into();
        let manufacturer = manufacturer.into();
        let model = model.into();
        if !manufacturer.trim().is_empty() {
            self.manufacturer = manufacturer;
        }
        if !model.trim().is_empty() {
            self.model = model;
        }
        self
    }

    pub fn with_image(mut self, image: Option<String>) -> Self {
        self.image = image;
        self
    }

    pub fn with_receiver_presence(mut self) -> Self {
        self.receiver_only = true;
        self
    }

    /// When the value was actually measured, for readings served from a cache.
    pub fn measured_at(mut self, at_ms: u64) -> Self {
        self.updated_at_ms = at_ms;
        self
    }

    /// What the device is, for the placeholder artwork.
    pub fn of_kind(mut self, kind: DeviceKind) -> Self {
        self.kind = kind;
        self
    }

    /// A reading from a location the user taught. It outranks what Windows
    /// cached and what a byte scan guessed, but not a vendor's own frame: a
    /// confirmed byte is still a byte someone recognised by sight.
    pub fn taught(
        brand: Brand,
        product: impl Into<String>,
        transport: impl Into<String>,
        percent: u8,
        verified: bool,
    ) -> Self {
        Self {
            taught: true,
            unverified: !verified,
            rank: RANK_TAUGHT,
            ..Self::ok(brand, product, transport, percent, false)
        }
    }

    pub fn failed(
        brand: Brand,
        product: impl Into<String>,
        transport: impl Into<String>,
        error: impl Into<String>,
        present: bool,
    ) -> Self {
        let brand_label = brand.label();
        let product = product.into();
        Self {
            brand,
            manufacturer: brand_label.clone(),
            model: product.clone(),
            brand_label,
            device_id: String::new(),
            image: None,
            catalog_id: None,
            identity_confidence: None,
            catalog_logo: None,
            catalog_image: None,
            receiver_only: false,
            ok: false,
            percent: None,
            percent_range: None,
            charging: false,
            full: false,
            full_charged_at_ms: None,
            battery_runtime_ms: None,
            previous_battery_runtime_ms: None,
            consumed_percent: None,
            previous_consumed_percent: None,
            battery_active_ms: None,
            previous_battery_active_ms: None,
            drain_points: None,
            drain_ms: None,
            battery_runtime_complete: false,
            mouse_config: None,
            transport: transport.into(),
            product,
            error: Some(error.into()),
            present,
            taught: false,
            unverified: false,
            rank: RANK_GENERIC,
            vendor_id: 0,
            product_id: 0,
            kind: DeviceKind::Device,
            updated_at_ms: now_ms(),
        }
    }

    /// Canonical label for user-facing notifications and tray lines. Keep
    /// `product` unchanged because it also keys saved user artwork and charge
    /// state across versions.
    pub fn display_name(&self) -> String {
        if self.catalog_id.is_some() {
            return format!("{} {}", self.brand_label, self.model);
        }
        if self.product.trim().is_empty() {
            self.brand_label.clone()
        } else {
            self.product.clone()
        }
    }

    /// Tray / tooltip line, e.g. `Razer: %80`.
    pub fn tray_line(&self) -> String {
        let display = self.display_name();
        let p = display.trim();
        let label = if p.chars().count() > 18 {
            format!("{}…", p.chars().take(16).collect::<String>())
        } else {
            p.to_string()
        };
        match (self.ok, self.level_text()) {
            (true, Some(level)) => format!("{label}: {level}"),
            _ if self.present => format!("{label}: —"),
            _ => format!("{label}: offline"),
        }
    }
}

fn normalize_name(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn comparable_names(device: &DeviceReading) -> Vec<String> {
    let brand = normalize_name(&device.brand_label);
    let mut names = Vec::new();
    for value in [&device.product, &device.model] {
        if generic_model(value) {
            continue;
        }
        let normalized = normalize_name(value);
        if normalized.len() < 6 {
            continue;
        }
        names.push(normalized.clone());
        if brand != "device" {
            if let Some(without_brand) = normalized.strip_prefix(&brand) {
                if without_brand.len() >= 6 {
                    names.push(without_brand.to_string());
                }
            }
        }
    }
    names
}

fn same_device(existing: &DeviceReading, incoming: &DeviceReading) -> bool {
    if !existing.device_id.is_empty() && !incoming.device_id.is_empty() {
        // Two endpoints that merely report the same model are still two
        // physical devices. Name matching is only a legacy fallback when one
        // of the readers has no stable platform identity.
        if existing.device_id != incoming.device_id {
            return false;
        }
        // A USB receiver identifies the dongle, not necessarily the
        // peripheral. It may carry independent mouse and keyboard battery
        // reports, or two differently named devices. Do not turn those into
        // a single battery card just because their receiver ID is shared.
        if existing.device_id.starts_with("receiver:") && existing.ok && incoming.ok {
            if existing.kind != DeviceKind::Device
                && incoming.kind != DeviceKind::Device
                && existing.kind != incoming.kind
            {
                return false;
            }
            let existing_names = comparable_names(existing);
            let incoming_names = comparable_names(incoming);
            if !existing_names.is_empty()
                && !incoming_names.is_empty()
                && !existing_names
                    .iter()
                    .any(|name| incoming_names.contains(name))
            {
                return false;
            }
        }
        return true;
    }
    if existing.vendor_id != 0
        && incoming.vendor_id != 0
        && (existing.vendor_id, existing.product_id) != (incoming.vendor_id, incoming.product_id)
    {
        return false;
    }

    // A USB receiver generally reports a generic name while the vendor
    // protocol reports the peripheral's real model.  Collapse only the
    // presence-only half by VID/PID; two successful peripherals behind one
    // receiver must remain two cards.
    if existing.vendor_id != 0
        && existing.vendor_id == incoming.vendor_id
        && existing.product_id == incoming.product_id
        && (existing.receiver_only || incoming.receiver_only)
    {
        return true;
    }

    if existing.brand_label != "Device"
        && incoming.brand_label != "Device"
        && !existing
            .brand_label
            .eq_ignore_ascii_case(&incoming.brand_label)
    {
        return false;
    }
    let incoming_names = comparable_names(incoming);
    comparable_names(existing)
        .iter()
        .any(|name| incoming_names.contains(name))
}

fn generic_model(model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    model.is_empty()
        || model == "device"
        || model == "bluetooth device"
        || model == "wireless device"
        || model == "wireless mouse"
        || model == "wireless keyboard"
        || model == "bluetooth mouse"
        || model == "bluetooth keyboard"
        || model == "hid battery device"
        || model == "usb gaming mouse"
        || model.contains("wireless receiver")
        || model.contains("usb receiver")
        || model.contains("2.4g receiver")
}

fn enrich_identity(target: &mut DeviceReading, source: &DeviceReading) {
    if target.device_id.is_empty() && !source.device_id.is_empty() {
        target.device_id = source.device_id.clone();
    }
    if (target.manufacturer.trim().is_empty() || target.manufacturer == "Device")
        && !source.manufacturer.trim().is_empty()
    {
        target.manufacturer = source.manufacturer.clone();
    }
    if generic_model(&target.model) && !generic_model(&source.model) {
        target.model = source.model.clone();
    }
    if target.image.is_none() {
        target.image = source.image.clone();
    }
    if target.kind == DeviceKind::Device && source.kind != DeviceKind::Device {
        target.kind = source.kind;
    }
    if target.vendor_id == 0 && source.vendor_id != 0 {
        target.vendor_id = source.vendor_id;
        target.product_id = source.product_id;
    }
    if target.brand_label == "Device" && source.brand_label != "Device" {
        target.brand = source.brand.clone();
        target.brand_label = source.brand_label.clone();
    }
}

/// Asleep, a receiver still enumerates but only knows its own name: the Aula
/// dongle answers as plain "Aula", the Logitech one as "USB Receiver". The
/// card's picture and the charge record are both keyed by the model, so that
/// name must not replace the one the device gave while it was awake.
fn sleeping_name(reading: &DeviceReading) -> bool {
    generic_model(&reading.model)
        || reading.model.trim().eq_ignore_ascii_case(reading.brand_label.trim())
}

/// What is written to disk of an awake identity: enough to name the card and
/// find its picture after a restart that happens while the device sleeps,
/// which is the usual state of things when the app starts with Windows.
#[derive(Clone, PartialEq, Serialize, serde::Deserialize)]
struct KnownName {
    vendor_id: u16,
    model: String,
    product: String,
    manufacturer: String,
    kind: DeviceKind,
}

struct KnownNames {
    saved: HashMap<String, KnownName>,
    /// This run's awake readings, for the artwork that is not worth a file.
    seen: HashMap<String, DeviceReading>,
}

const KNOWN_NAMES_FILE: &str = "known-names.json";

fn known_names_path() -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(std::path::PathBuf::from)?;
    let dir = base.join("Battery Hub");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(KNOWN_NAMES_FILE))
}

fn load_known_names() -> HashMap<String, KnownName> {
    known_names_path()
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|raw| serde_json::from_str(&raw).ok())
        .unwrap_or_default()
}

static KNOWN_NAMES: Mutex<Option<KnownNames>> = Mutex::new(None);

/// Keep each receiver's last awake identity and hand it back while it sleeps.
pub fn keep_known_names(snapshot: &mut DeviceSnapshot) {
    let mut guard = KNOWN_NAMES.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let known = guard.get_or_insert_with(|| KnownNames {
        saved: load_known_names(),
        seen: HashMap::new(),
    });
    let mut changed = false;
    for reading in &mut snapshot.devices {
        let id = reading.device_id.trim().to_string();
        if id.is_empty() {
            continue;
        }
        if !sleeping_name(reading) {
            if reading.ok {
                let name = KnownName {
                    vendor_id: reading.vendor_id,
                    model: reading.model.clone(),
                    product: reading.product.clone(),
                    manufacturer: reading.manufacturer.clone(),
                    kind: reading.kind,
                };
                if known.saved.get(&id) != Some(&name) {
                    known.saved.insert(id.clone(), name);
                    changed = true;
                }
                known.seen.insert(id, reading.clone());
            }
            continue;
        }
        let Some(awake) = known.saved.get(&id) else {
            continue;
        };
        if awake.vendor_id != reading.vendor_id {
            continue;
        }
        reading.model = awake.model.clone();
        reading.product = awake.product.clone();
        if reading.kind == DeviceKind::Device || awake.kind != DeviceKind::Device {
            reading.kind = awake.kind;
        }
        if reading.manufacturer.trim().is_empty() {
            reading.manufacturer = awake.manufacturer.clone();
        }
        if let Some(seen) = known.seen.get(&id) {
            if reading.image.is_none() {
                reading.image = seen.image.clone();
            }
            if reading.catalog_id.is_none() {
                reading.catalog_id = seen.catalog_id.clone();
                reading.identity_confidence = seen.identity_confidence.clone();
                reading.catalog_logo = seen.catalog_logo.clone();
                reading.catalog_image = seen.catalog_image.clone();
            }
        }
    }
    if changed {
        if let (Some(path), Ok(json)) = (known_names_path(), serde_json::to_string_pretty(&known.saved)) {
            let _ = std::fs::write(path, json);
        }
    }
}

/// A fresh reading is built without charge history. Keep the last record on
/// the card until the completed poll writes the new one, or the statistics
/// vanish for every reader that answers early.
fn carry_charge_record(target: &mut DeviceReading, source: &DeviceReading) {
    if target.full_charged_at_ms.is_some() || source.full_charged_at_ms.is_none() {
        return;
    }
    target.full_charged_at_ms = source.full_charged_at_ms;
    target.battery_runtime_ms = source.battery_runtime_ms;
    target.previous_battery_runtime_ms = source.previous_battery_runtime_ms;
    target.consumed_percent = source.consumed_percent;
    target.previous_consumed_percent = source.previous_consumed_percent;
    target.battery_runtime_complete = source.battery_runtime_complete;
}

/// Backward-compatible single-device shape (primary = first online).
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BatteryReading {
    pub ok: bool,
    pub percent: Option<u8>,
    pub charging: bool,
    pub transport: String,
    pub product: String,
    pub error: Option<String>,
    pub dongle_present: bool,
    pub updated_at_ms: u64,
}

impl From<&DeviceReading> for BatteryReading {
    fn from(d: &DeviceReading) -> Self {
        Self {
            ok: d.ok,
            percent: d.percent,
            charging: d.charging,
            transport: d.transport.clone(),
            product: d.product.clone(),
            error: d.error.clone(),
            dongle_present: d.present,
            updated_at_ms: d.updated_at_ms,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceSnapshot {
    pub devices: Vec<DeviceReading>,
    pub online: Vec<DeviceReading>,
    pub updated_at_ms: u64,
    pub primary: BatteryReading,
}

/// Only report per-reader timings when a poll is slow enough to matter.
const SLOW_POLL_SECONDS: f32 = 3.0;

type Timings = Arc<Mutex<Vec<(&'static str, f32)>>>;

fn record(timings: &Timings, reader: &'static str, started: Instant) {
    if let Ok(mut list) = timings.lock() {
        list.push((reader, started.elapsed().as_secs_f32()));
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

fn push_unique(out: &mut Vec<DeviceReading>, device: DeviceReading) {
    if !device.ok && !device.present {
        return;
    }
    if let Some(existing) = out.iter_mut().find(|d| same_device(d, &device)) {
        // Prefer a successful SOC reading over presence-only / weaker sources.
        let replace = match (existing.ok, device.ok) {
            (false, true) => true,
            (true, true) if existing.unverified != device.unverified => {
                // A byte the evidence has turned against loses to anything that
                // actually asked the hardware.
                !device.unverified
            }
            (true, true) if existing.rank != device.rank => device.rank > existing.rank,
            (true, true) => {
                // Same kind of source: prefer a dedicated radio over Bluetooth.
                let ex_spec = is_specialized_transport(&existing.transport);
                let new_spec = is_specialized_transport(&device.transport);
                new_spec && !ex_spec
            }
            _ => false,
        };
        if replace {
            let mut replacement = device;
            enrich_identity(&mut replacement, existing);
            *existing = replacement;
        } else {
            enrich_identity(existing, &device);
        }
        return;
    }
    out.push(device);
}

/// A taught byte is a stand-in for a reader that did not exist yet. Once one
/// does and it answers for the same hardware, drop the stand-in.
///
/// USB ids identify a receiver, which may carry multiple peripherals. A
/// generic receiver placeholder can be dropped once a real reading answers,
/// but a separately identified mouse must not erase a taught keyboard.
fn drop_superseded_taught(readings: &mut Vec<DeviceReading>) {
    let answered: Vec<DeviceReading> = readings
        .iter()
        .filter(|d| d.ok && !d.taught && d.vendor_id != 0)
        .cloned()
        .collect();
    readings.retain(|d| {
        !(d.taught
            && d.vendor_id != 0
            && answered.iter().any(|measured| {
                if (measured.vendor_id, measured.product_id) != (d.vendor_id, d.product_id) {
                    return false;
                }
                if measured.kind != DeviceKind::Device
                    && d.kind != DeviceKind::Device
                    && measured.kind != d.kind
                {
                    return false;
                }
                let measured_names = comparable_names(measured);
                let taught_names = comparable_names(d);
                measured_names.is_empty()
                    || taught_names.is_empty()
                    || measured_names
                        .iter()
                        .any(|name| taught_names.contains(name))
            }))
    });
}

fn is_specialized_transport(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.contains("2.4") || t.contains("hid++") || (t.contains("usb") && !t.contains("bluetooth"))
}

/// Poll specialized brands + generic Windows/BLE/HID discovery, then merge.
/// USB/vendor readings can be shown while Windows Bluetooth metadata is still
/// loading, which may otherwise leave a newly opened window empty for a minute.
pub fn read_all_with_partial<F: FnMut(DeviceSnapshot)>(
    emit_partials: bool,
    mut on_partial: F,
) -> DeviceSnapshot {
    let poll_started = Instant::now();
    let timings: Timings = Arc::new(Mutex::new(Vec::new()));
    const READER_COUNT: usize = 16;
    const BLUETOOTH_INVENTORY: usize = READER_COUNT - 1;
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Vec<DeviceReading>)>();
    let mut handles = Vec::with_capacity(READER_COUNT);

    // One channel delivers whichever reader finishes first. Preserve the old
    // reader precedence when merging so the final snapshot stays deterministic.
    macro_rules! spawn_reader {
        ($index:expr, $name:literal, $read:expr) => {{
            let tx = tx.clone();
            let timings = timings.clone();
            handles.push(thread::spawn(move || {
                let started = Instant::now();
                let readings = $read;
                record(&timings, $name, started);
                let _ = tx.send(($index, readings));
            }));
        }};
    }

    spawn_reader!(0, "razer", razer::read_all());
    spawn_reader!(1, "logitech", logitech::read_all());
    spawn_reader!(2, "ajazz", ajazz::read_all());
    spawn_reader!(3, "steelseries", steelseries::read_all());
    spawn_reader!(4, "corsair", corsair::read_all());
    spawn_reader!(5, "hyperx", hyperx::read_all());
    spawn_reader!(6, "logitech_headset", logitech_headset::read_all());
    spawn_reader!(7, "headsets", headsets::read_all());
    spawn_reader!(8, "soundcore", soundcore::read());
    spawn_reader!(9, "windows", windows_battery::read_all());
    spawn_reader!(10, "ble", ble_gatt::read_all_devices());
    spawn_reader!(11, "hid", hid_battery::read_all());
    spawn_reader!(12, "aula", aula::read_all());
    spawn_reader!(13, "learned", learned::read_all());
    spawn_reader!(
        14,
        "usb_inventory",
        wireless_inventory::read_usb_receivers()
    );
    spawn_reader!(
        BLUETOOTH_INVENTORY,
        "bluetooth_inventory",
        wireless_inventory::read_bluetooth()
    );
    drop(tx);

    let mut batches: Vec<Option<Vec<DeviceReading>>> = vec![None; READER_COUNT];
    let mut last_published = None;
    for (index, readings) in rx {
        // Bluetooth inventory is a cached presence list, not a new battery
        // measurement. Do not let that old cache alone complete a manual
        // refresh before any live reader has answered.
        let useful = !readings.is_empty() && index != BLUETOOTH_INVENTORY;
        batches[index] = Some(readings);
        if emit_partials && useful {
            let snapshot = snapshot_from_readings(merge_batches(&batches));
            if snapshot.devices.is_empty() {
                continue;
            }
            // Duplicate receiver interfaces often contribute no new card or
            // identity. Avoid re-emitting an unchanged partial snapshot.
            let fingerprint = serde_json::to_vec(&snapshot.devices).unwrap_or_default();
            if last_published.as_ref() != Some(&fingerprint) {
                last_published = Some(fingerprint);
                on_partial(snapshot);
            }
        }
    }

    for handle in handles {
        let _ = handle.join();
    }

    let merged = merge_batches(&batches);

    let elapsed = poll_started.elapsed().as_secs_f32();
    if elapsed > SLOW_POLL_SECONDS {
        let mut list = timings.lock().map(|l| l.clone()).unwrap_or_default();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let detail = list
            .iter()
            .map(|(reader, secs)| format!("{reader} {secs:.1}s"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics::emit_line(&format!("[timing] slow poll {elapsed:.1}s — {detail}"));
    }

    snapshot_from_readings(merged)
}

fn merge_batches(batches: &[Option<Vec<DeviceReading>>]) -> Vec<DeviceReading> {
    let mut merged = Vec::new();
    for batch in batches.iter().flatten() {
        for reading in batch {
            push_unique(&mut merged, reading.clone());
        }
    }
    merged
}

/// A mouse charging on its cable enumerates under its own wired PID and
/// answers there, while its dongle is still listed by the USB inventory as an
/// empty "USB Receiver". That placeholder says nothing the live card does not.
fn drop_answered_receiver_placeholders(readings: &mut Vec<DeviceReading>) {
    let answered: Vec<u16> = readings
        .iter()
        .filter(|d| d.ok && d.vendor_id != 0)
        .map(|d| d.vendor_id)
        .collect();
    readings.retain(|d| {
        let placeholder = !d.ok && {
            let name = d.product.to_ascii_lowercase();
            name.contains("receiver") || name.contains("dongle")
        };
        !(placeholder && answered.contains(&d.vendor_id))
    });
}

fn snapshot_from_readings(mut merged: Vec<DeviceReading>) -> DeviceSnapshot {
    drop_superseded_taught(&mut merged);
    drop_answered_receiver_placeholders(&mut merged);

    for reading in &mut merged {
        catalog::enrich(reading);
    }

    // Stable-ish order: OK first, then by brand label.
    merged.sort_by(|a, b| {
        b.ok.cmp(&a.ok)
            .then_with(|| a.brand_label.cmp(&b.brand_label))
            .then_with(|| a.product.cmp(&b.product))
    });

    // `online` is retained for compatibility, but the UI now renders
    // `devices`. Do not serialize every thumbnail twice in one snapshot.
    let online: Vec<DeviceReading> = merged
        .iter()
        .filter(|d| d.ok)
        .cloned()
        .map(|mut device| {
            device.image = None;
            device
        })
        .collect();
    let primary = online
        .first()
        .or_else(|| merged.first())
        .map(BatteryReading::from)
        .unwrap_or_else(|| BatteryReading {
            ok: false,
            percent: None,
            charging: false,
            transport: String::new(),
            product: "Battery Hub".into(),
            error: Some("No devices".into()),
            dongle_present: false,
            updated_at_ms: now_ms(),
        });

    DeviceSnapshot {
        devices: merged,
        online,
        updated_at_ms: now_ms(),
        primary,
    }
}

/// Keep cards from the last complete poll visible while reader batches arrive.
/// A failed interim probe must not erase a previously measured percentage;
/// the final snapshot is published separately and may remove disconnected
/// devices once all readers have answered.
/// A headset or mouse put on its cable while the dongle stays in re-enumerates
/// under the wired PID of the same vendor. The card left from the dongle poll
/// is the same device, not a second one to keep on screen.
fn moved_to_another_link(fresh: &DeviceReading, old: &DeviceReading) -> bool {
    if !fresh.ok
        || fresh.vendor_id == 0
        || fresh.vendor_id != old.vendor_id
        || fresh.product_id == old.product_id
    {
        return false;
    }
    if fresh.kind != DeviceKind::Device && old.kind != DeviceKind::Device && fresh.kind != old.kind {
        return false;
    }
    let old_names = comparable_names(old);
    comparable_names(fresh)
        .iter()
        .any(|name| old_names.contains(name))
}

pub fn overlay_previous(
    partial: DeviceSnapshot,
    previous: Option<&DeviceSnapshot>,
) -> DeviceSnapshot {
    let Some(previous) = previous else {
        return partial;
    };
    let mut readings = partial.devices;
    for old in &previous.devices {
        if let Some(fresh) = readings.iter_mut().find(|fresh| moved_to_another_link(fresh, old)) {
            enrich_identity(fresh, old);
            carry_charge_record(fresh, old);
            continue;
        }
        if let Some(fresh) = readings.iter_mut().find(|fresh| same_device(fresh, old)) {
            if !fresh.ok && old.ok {
                let mut retained = old.clone();
                enrich_identity(&mut retained, fresh);
                *fresh = retained;
            } else {
                enrich_identity(fresh, old);
                carry_charge_record(fresh, old);
            }
        } else {
            readings.push(old.clone());
        }
    }
    snapshot_from_readings(readings)
}

pub fn on_bluetooth_inventory_update(callback: impl Fn() + Send + Sync + 'static) {
    wireless_inventory::set_bluetooth_update_notifier(Arc::new(callback));
}

/// Vendor protocols built from published documentation but not proven on
/// hardware here (Razer today) stay off until the user opts in.
static EXPERIMENTAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_experimental(enabled: bool) {
    EXPERIMENTAL.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn experimental() -> bool {
    EXPERIMENTAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// Change a mouse's DPI, stage or report rate. `target` is the one the mouse
/// reported in its `MouseConfig`; the returned config is read back from it.
pub fn apply_mouse_change(target: &str, change: &MouseChange) -> Result<MouseConfig, String> {
    let parts: Vec<&str> = target.split(':').collect();
    let hex = |s: &str| u16::from_str_radix(s, 16).map_err(|_| format!("bad target {target}"));
    match parts.as_slice() {
        ["ajazz", pid] => ajazz::apply(hex(pid)?, change),
        ["logitech", pid, index] => {
            let index: u8 = index.parse().map_err(|_| format!("bad target {target}"))?;
            logitech::apply(hex(pid)?, index, change)
        }
        ["razer", pid] if experimental() => razer_config::apply(hex(pid)?, change),
        ["razer", _] => Err("experimental device support is off".into()),
        _ => Err(format!("unknown mouse {target}")),
    }
}

pub fn any_radio_present() -> bool {
    razer::dongle_present()
        || logitech::receiver_present()
        || ajazz::receiver_present()
        || aula::receiver_present()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// What the vendor readers report on this machine, read-only.
    /// `cargo test readers_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn readers_live() {
        for reading in logitech::read_all().into_iter().chain(ajazz::read_all()) {
            println!(
                "{:<26} ok={} percent={:?} transport={} config={}",
                reading.product,
                reading.ok,
                reading.percent,
                reading.transport,
                reading
                    .mouse_config
                    .as_ref()
                    .map(|c| format!("{:?} DPI {:?} Hz", c.dpi, c.polling_hz))
                    .unwrap_or_else(|| "-".into())
            );
        }
    }

    #[test]
    fn a_step_estimate_reads_as_approximate_until_full() {
        let estimate = |percent, full| stepped::Estimate { percent, low: 80, high: 100, full };
        let reading = DeviceReading::ok(Brand::soundcore(), "Select 4 Go", "Bluetooth", 100, false).estimated(estimate(84, false));
        assert_eq!(reading.percent, Some(84));
        assert_eq!(reading.percent_range, Some([80, 100]));
        assert_eq!(reading.level_text().as_deref(), Some("~%84"));
        let full = DeviceReading::ok(Brand::soundcore(), "Select 4 Go", "Bluetooth", 100, true).estimated(estimate(100, true));
        assert!(full.full);
        assert_eq!(full.level_text().as_deref(), Some("%100"));
    }

    fn taught_reading(percent: u8, verified: bool) -> DeviceReading {
        DeviceReading::taught(Brand::new("aula"), "Aula F75", "2.4 GHz", percent, verified)
    }

    fn vendor_reading(percent: u8) -> DeviceReading {
        DeviceReading::ok(Brand::new("aula"), "Aula F75", "2.4 GHz", percent, false)
            .ranked(RANK_VENDOR)
    }

    fn windows_reading(percent: u8) -> DeviceReading {
        DeviceReading::ok(Brand::new("aula"), "Aula F75", "Bluetooth", percent, false)
    }

    #[test]
    fn completed_batches_keep_reader_precedence_regardless_of_arrival_order() {
        let mut batches = vec![None, None];
        batches[1] = Some(vec![DeviceReading::ok(
            Brand::ajazz(),
            "AJ159 Apex",
            "2.4 GHz",
            80,
            false,
        )]);
        assert_eq!(merge_batches(&batches)[0].percent, Some(80));

        batches[0] = Some(vec![DeviceReading::ok(
            Brand::ajazz(),
            "AJ159 Apex",
            "2.4 GHz",
            70,
            false,
        )]);
        let merged = merge_batches(&batches);
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(70));
    }

    /// The vendor frame is the hardware answering for itself; a taught byte is
    /// a location someone recognised by sight. Order must not depend on which
    /// reader happened to finish first.
    #[test]
    fn vendor_frame_beats_a_taught_byte_either_way_round() {
        let mut merged = Vec::new();
        push_unique(&mut merged, vendor_reading(80));
        push_unique(&mut merged, taught_reading(92, true));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(80));

        let mut merged = Vec::new();
        push_unique(&mut merged, taught_reading(92, true));
        push_unique(&mut merged, vendor_reading(80));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(80));
    }

    /// What the user confirmed still beats a value Windows cached when the
    /// device last paired — that is the case teaching exists for.
    #[test]
    fn a_taught_byte_beats_a_cached_windows_value() {
        let mut merged = Vec::new();
        push_unique(&mut merged, windows_reading(50));
        push_unique(&mut merged, taught_reading(92, true));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(92));
    }

    /// Once the evidence says the taught byte never moves, it stops winning.
    #[test]
    fn an_unverified_byte_loses_to_everything() {
        let mut merged = Vec::new();
        push_unique(&mut merged, taught_reading(92, false));
        push_unique(&mut merged, windows_reading(50));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(50));
    }

    /// The case the user hit: a receiver names itself one thing, the person who
    /// taught it typed another, so nothing merges by name and both cards stay.
    #[test]
    fn a_taught_byte_goes_once_its_hardware_answers_even_under_another_name() {
        let mut readings = vec![
            DeviceReading::ok(Brand::new("aula"), "Aula F75", "2.4 GHz", 78, false)
                .ranked(RANK_VENDOR)
                .measured_on(0x3554, 0xFA09),
            DeviceReading::taught(
                Brand::new("aula"),
                "2.4G Wireless Receiver",
                "2.4 GHz",
                92,
                true,
            )
            .measured_on(0x3554, 0xFA09),
        ];
        drop_superseded_taught(&mut readings);
        assert_eq!(readings.len(), 1);
        assert_eq!(readings[0].percent, Some(78));
    }

    /// Teaching still carries hardware nothing else can read.
    #[test]
    fn a_taught_byte_stays_when_nothing_answers_for_it() {
        let mut readings = vec![
            DeviceReading::ok(Brand::new("razer"), "Headset", "2.4 GHz", 40, false)
                .ranked(RANK_VENDOR)
                .measured_on(0x1532, 0x0565),
            DeviceReading::taught(Brand::new("aula"), "Keyboard", "2.4 GHz", 92, true)
                .measured_on(0x3554, 0xFA09),
        ];
        drop_superseded_taught(&mut readings);
        assert_eq!(readings.len(), 2);
    }

    #[test]
    fn a_taught_keyboard_survives_a_mouse_answering_on_the_same_receiver() {
        let mut readings = vec![
            DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
                .measured_on(0x046D, 0xC54D)
                .of_kind(DeviceKind::Mouse),
            DeviceReading::taught(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, true)
                .measured_on(0x046D, 0xC54D)
                .of_kind(DeviceKind::Keyboard),
        ];
        drop_superseded_taught(&mut readings);
        assert_eq!(readings.len(), 2);
    }

    #[test]
    fn a_reading_replaces_a_presence_only_entry() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::failed(Brand::new("aula"), "Aula F75", "2.4 GHz", "asleep", true),
        );
        push_unique(&mut merged, vendor_reading(80));
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(80));
    }

    #[test]
    fn named_vendor_reading_merges_a_generic_receiver_by_hardware() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::failed(
                Brand::razer(),
                "2.4G Wireless Receiver",
                "2.4 GHz",
                "battery unavailable",
                true,
            )
            .measured_on(0x1532, 0x0565)
            .with_receiver_presence(),
        );
        push_unique(
            &mut merged,
            DeviceReading::ok(
                Brand::razer(),
                "Razer BlackShark V2 HyperSpeed",
                "2.4 GHz",
                79,
                false,
            )
            .measured_on(0x1532, 0x0565),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(79));
    }

    #[test]
    fn failed_logitech_probe_merges_its_usb_receiver_presence() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::failed(
                Brand::logitech(),
                "USB Receiver",
                "2.4 GHz",
                "HID++ battery unavailable",
                true,
            )
            .measured_on(0x046D, 0xC54D),
        );
        push_unique(
            &mut merged,
            DeviceReading::failed(
                Brand::logitech(),
                "USB Receiver",
                "Wireless USB",
                "battery unavailable",
                true,
            )
            .measured_on(0x046D, 0xC54D)
            .identified_as("receiver:046d:c54d:container:one", "", "")
            .with_receiver_presence(),
        );
        assert_eq!(merged.len(), 1);
    }

    #[test]
    fn battery_reading_keeps_inventory_identity_and_artwork() {
        let inventory = DeviceReading::failed(
            Brand::new("logitech"),
            "MX Master 3S",
            "Bluetooth LE",
            "battery unavailable",
            true,
        )
        .identified_as("bluetooth:mx-master", "Logitech", "MX Master 3S")
        .with_image(Some("data:image/png;base64,AA==".into()));

        let mut merged = vec![inventory];
        push_unique(
            &mut merged,
            DeviceReading::ok(
                Brand::new("logitech"),
                "MX Master 3S",
                "Bluetooth LE",
                64,
                false,
            ),
        );

        assert_eq!(merged.len(), 1);
        assert!(merged[0].ok);
        assert_eq!(merged[0].device_id, "bluetooth:mx-master");
        assert_eq!(merged[0].manufacturer, "Logitech");
        assert!(merged[0].image.is_some());
    }

    #[test]
    fn model_prefixes_and_generic_names_do_not_merge_different_devices() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::failed(
                Brand::logitech(),
                "MX Master 3",
                "Bluetooth",
                "battery unavailable",
                true,
            )
            .identified_as("bluetooth:first", "Logitech", "MX Master 3"),
        );
        push_unique(
            &mut merged,
            DeviceReading::ok(Brand::logitech(), "MX Master 3S", "Bluetooth", 80, false),
        );
        assert_eq!(merged.len(), 2);

        let mut generic = Vec::new();
        push_unique(
            &mut generic,
            DeviceReading::failed(
                Brand::generic(),
                "Wireless Mouse",
                "Bluetooth",
                "battery unavailable",
                true,
            )
            .identified_as("bluetooth:first", "", "Wireless Mouse"),
        );
        push_unique(
            &mut generic,
            DeviceReading::ok(Brand::generic(), "Wireless Mouse", "Bluetooth", 65, false),
        );
        assert_eq!(generic.len(), 2);
    }

    #[test]
    fn brand_prefixed_and_unprefixed_exact_model_names_merge() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::failed(
                Brand::logitech(),
                "Logitech PRO X2 SUPERSTRIKE",
                "Bluetooth LE",
                "battery unavailable",
                true,
            )
            .identified_as(
                "bluetooth:mouse",
                "Logitech",
                "Logitech PRO X2 SUPERSTRIKE",
            ),
        );
        push_unique(
            &mut merged,
            DeviceReading::ok(
                Brand::logitech(),
                "PRO X2 SUPERSTRIKE",
                "Bluetooth LE",
                77,
                false,
            ),
        );
        assert_eq!(merged.len(), 1);
        assert_eq!(merged[0].percent, Some(77));
    }

    #[test]
    fn two_successful_peripherals_are_not_collapsed_by_receiver_ids() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
                .measured_on(0x046D, 0xC54D),
        );
        push_unique(
            &mut merged,
            DeviceReading::ok(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, false)
                .measured_on(0x046D, 0xC54D),
        );
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn receiver_platform_id_does_not_collapse_distinct_battery_readings() {
        let mut merged = Vec::new();
        push_unique(
            &mut merged,
            DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
                .identified_as("receiver:046d:c54d:abc", "Logitech", "Wireless Mouse")
                .of_kind(DeviceKind::Mouse),
        );
        push_unique(
            &mut merged,
            DeviceReading::ok(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, false)
                .identified_as("receiver:046d:c54d:abc", "Logitech", "Wireless Keyboard")
                .of_kind(DeviceKind::Keyboard),
        );
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn identical_models_with_distinct_platform_ids_stay_separate() {
        let first = DeviceReading::failed(
            Brand::logitech(),
            "MX Master 3S",
            "Bluetooth LE",
            "battery unavailable",
            true,
        )
        .identified_as("bluetooth:001122334455", "Logitech", "MX Master 3S");
        let second = DeviceReading::failed(
            Brand::logitech(),
            "MX Master 3S",
            "Bluetooth LE",
            "battery unavailable",
            true,
        )
        .identified_as("bluetooth:aabbccddeeff", "Logitech", "MX Master 3S");

        let mut merged = Vec::new();
        push_unique(&mut merged, first);
        push_unique(&mut merged, second);
        assert_eq!(merged.len(), 2);
    }

    #[test]
    fn interim_poll_updates_answered_card_without_hiding_other_cards() {
        let previous = snapshot_from_readings(vec![
            DeviceReading::ok(Brand::razer(), "Razer Headset", "2.4 GHz", 79, false),
            DeviceReading::ok(Brand::ajazz(), "Ajazz Mouse", "2.4 GHz", 85, false),
        ]);
        let partial = snapshot_from_readings(vec![DeviceReading::ok(
            Brand::razer(),
            "Razer Headset",
            "2.4 GHz",
            78,
            false,
        )]);
        let displayed = overlay_previous(partial, Some(&previous));
        assert_eq!(displayed.devices.len(), 2);
        assert_eq!(
            displayed
                .devices
                .iter()
                .find(|device| device.product == "Razer Headset")
                .and_then(|device| device.percent),
            Some(78)
        );
        assert!(displayed
            .devices
            .iter()
            .any(|device| device.product == "Ajazz Mouse"));
    }

    #[test]
    fn failed_interim_probe_does_not_flicker_a_known_percentage() {
        let previous = snapshot_from_readings(vec![DeviceReading::ok(
            Brand::razer(),
            "Razer Headset",
            "2.4 GHz",
            79,
            false,
        )]);
        let partial = snapshot_from_readings(vec![DeviceReading::failed(
            Brand::razer(),
            "Razer Headset",
            "2.4 GHz",
            "no response",
            true,
        )]);
        let displayed = overlay_previous(partial, Some(&previous));
        assert_eq!(displayed.devices[0].percent, Some(79));
    }

    #[test]
    fn an_interim_reading_keeps_the_charge_record_already_on_the_card() {
        let mut previous_device =
            DeviceReading::ok(Brand::razer(), "Razer Headset", "2.4 GHz", 100, false);
        previous_device.full_charged_at_ms = Some(5_000);
        previous_device.battery_runtime_ms = Some(60_000);
        previous_device.consumed_percent = Some(0);
        let previous = snapshot_from_readings(vec![previous_device]);
        let partial = snapshot_from_readings(vec![DeviceReading::ok(
            Brand::razer(),
            "Razer Headset",
            "2.4 GHz",
            100,
            false,
        )]);
        let displayed = overlay_previous(partial, Some(&previous));
        assert_eq!(displayed.devices[0].percent, Some(100));
        assert_eq!(displayed.devices[0].full_charged_at_ms, Some(5_000));
        assert_eq!(displayed.devices[0].battery_runtime_ms, Some(60_000));
        assert_eq!(displayed.devices[0].consumed_percent, Some(0));
    }

    #[test]
    fn a_headset_moving_from_dongle_to_cable_stays_one_interim_card() {
        let headset = |pid: u16, charging: bool| {
            DeviceReading::ok(
                Brand::new("razer"),
                "Razer BlackShark V2 HyperSpeed",
                "2.4 GHz",
                100,
                charging,
            )
            .ranked(RANK_VENDOR)
            .measured_on(0x1532, pid)
            .of_kind(DeviceKind::Headset)
        };
        let previous = snapshot_from_readings(vec![headset(0x0565, false)]);
        let partial = snapshot_from_readings(vec![headset(0x056E, true)]);
        let shown = overlay_previous(partial, Some(&previous));
        assert_eq!(shown.devices.len(), 1);
        assert_eq!(shown.devices[0].product_id, 0x056E);
        assert!(shown.devices[0].charging);
    }

    #[test]
    fn aula_name_change_on_one_receiver_stays_one_interim_card() {
        let previous = snapshot_from_readings(vec![DeviceReading::failed(
            Brand::new("aula"),
            "Aula F75",
            "2.4 GHz",
            "asleep",
            true,
        )
        .measured_on(0x258A, 0x010C)
        .identified_as("receiver:258a:010c:container:one", "", "")
        .of_kind(DeviceKind::Keyboard)]);
        let partial = snapshot_from_readings(vec![DeviceReading::failed(
            Brand::new("aula"),
            "Aula",
            "2.4 GHz",
            "asleep",
            true,
        )
        .measured_on(0x258A, 0x010C)
        .identified_as("receiver:258a:010c:container:one", "", "")
        .of_kind(DeviceKind::Keyboard)]);
        let displayed = overlay_previous(partial, Some(&previous));
        assert_eq!(displayed.devices.len(), 1);
        assert_eq!(displayed.devices[0].kind, DeviceKind::Keyboard);
    }

    #[test]
    fn two_aula_receivers_with_the_same_model_keep_separate_cards() {
        let mut merged = Vec::new();
        for id in [
            "receiver:258a:010c:container:one",
            "receiver:258a:010c:container:two",
        ] {
            push_unique(
                &mut merged,
                DeviceReading::failed(Brand::new("aula"), "Aula", "2.4 GHz", "asleep", true)
                    .measured_on(0x258A, 0x010C)
                    .identified_as(id, "", "")
                    .of_kind(DeviceKind::Keyboard),
            );
        }
        assert_eq!(merged.len(), 2);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local AJ159 receiver and Aula keyboard"]
    fn local_ajazz_and_aula_render_as_one_mouse_and_a_keyboard() {
        let started = Instant::now();
        let snapshot = read_all_with_partial(true, |partial| {
            eprintln!(
                "partial snapshot in {:.1}s ({} devices)",
                started.elapsed().as_secs_f32(),
                partial.devices.len()
            );
        });
        eprintln!(
            "complete snapshot in {:.1}s ({} devices)",
            started.elapsed().as_secs_f32(),
            snapshot.devices.len()
        );
        let ajazz: Vec<_> = snapshot
            .devices
            .iter()
            .filter(|device| (device.vendor_id, device.product_id) == (0x3151, 0x5007))
            .collect();
        assert_eq!(ajazz.len(), 1, "AJ159 receiver produced duplicate cards");
        assert_eq!(ajazz[0].kind, DeviceKind::Mouse);

        let aula = snapshot
            .devices
            .iter()
            .find(|device| (device.vendor_id, device.product_id) == (0x258A, 0x010C))
            .expect("local Aula keyboard was not found");
        assert_eq!(aula.kind, DeviceKind::Keyboard);
    }

    #[cfg(windows)]
    #[test]
    #[ignore = "requires the local wireless receivers"]
    fn local_interim_snapshots_keep_one_card_per_receiver() {
        let previous = read_all_with_partial(false, |_| {});
        eprintln!("previous:");
        for device in &previous.devices {
            eprintln!(
                "  {} {:04x}:{:04x} id={} ok={}",
                device.product, device.vendor_id, device.product_id, device.device_id, device.ok
            );
        }
        read_all_with_partial(true, |partial| {
            let shown = overlay_previous(partial, Some(&previous));
            eprintln!("partial with previous ({} cards):", shown.devices.len());
            for device in &shown.devices {
                eprintln!(
                    "  {} {:04x}:{:04x} id={} ok={}",
                    device.product,
                    device.vendor_id,
                    device.product_id,
                    device.device_id,
                    device.ok
                );
            }
            let ajazz = shown
                .devices
                .iter()
                .filter(|device| (device.vendor_id, device.product_id) == (0x3151, 0x5007))
                .count();
            assert_eq!(ajazz, 1, "AJ159 has duplicate interim cards");
            let aula = shown
                .devices
                .iter()
                .filter(|device| (device.vendor_id, device.product_id) == (0x258A, 0x010C))
                .count();
            assert_eq!(aula, 1, "Aula has duplicate interim cards");
        });
    }
}
