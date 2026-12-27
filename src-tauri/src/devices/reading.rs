// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What a reader reports about one device, the snapshot of all of them, and
//! the rank that decides which of two readings of one device wins.


use std::collections::BTreeMap;

use serde::Serialize;

use super::{now_ms, stepped, Brand, DeviceKind, MouseConfig};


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
    /// Read from another source while the device's own reader must leave it
    /// alone (see `hid::pause`): shown, but nothing is concluded from it.
    #[serde(skip)]
    pub unasked: bool,
    /// 0-100: how far the level can be believed, from what it does (see
    /// `plausibility`). `None` without a level.
    pub confidence: Option<u8>,
    /// Why the confidence is lowered: `jump`, `sourcesDisagree`, `stale`.
    pub doubts: Vec<&'static str>,
    /// Which kind of source produced this, one of the `RANK_*` constants.
    pub rank: u8,
    /// How far the reading can be trusted, for the badge on the card.
    pub trust: super::trust::Trust,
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
    /// That drain by the mouse's report rate: Hz to (points, ms).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub drain_by_rate: BTreeMap<u16, (u32, u64)>,
    /// That drain while each game ran, by executable (lower case).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub drain_by_game: BTreeMap<String, (u32, u64)>,
    /// True once the device has begun its next charge and the runtime is final.
    pub battery_runtime_complete: bool,
    /// The key its charge history and battery history are kept under, so the
    /// WebView can ask for them and set this device's own warning level.
    pub history_key: Option<String>,
    /// The keys this device had in an older version, for the dashboard to move
    /// its pictures and settings from.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub moved_from: Option<crate::history::CardKeys>,
    /// The level this device warns below: its own, or its kind's default.
    pub low_threshold: Option<u8>,
    /// Hours of use per full charge over the last measured cycles, and the
    /// capacity that implies against the first ones. Estimates; `None` until
    /// enough cycles have been measured.
    pub hours_per_full: Option<f32>,
    pub health_percent: Option<u8>,
    /// When capacity is expected to fall below 80%, from the cycle trend.
    pub health_fade_at_ms: Option<u64>,
    /// Firmware version, where the vendor protocol reports one.
    pub firmware: Option<String>,
    /// Sensor settings read back from a mouse that exposes them.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mouse_config: Option<MouseConfig>,
    /// The brand's own app is installed, so firmware updates can go through it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub vendor_app: bool,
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
            drain_by_rate: BTreeMap::new(),
            drain_by_game: BTreeMap::new(),
            trust: Default::default(),
            battery_runtime_complete: false,
            history_key: None,
            moved_from: None,
            low_threshold: None,
            hours_per_full: None,
            health_percent: None,
            health_fade_at_ms: None,
            firmware: None,
            mouse_config: None,
            vendor_app: false,
            transport: transport.into(),
            product,
            error: None,
            present: true,
            taught: false,
            unverified: false,
            unasked: false,
            confidence: None,
            doubts: Vec::new(),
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
        // A generic Windows class name is no maker; the brand label stays.
        if super::brand::credible_manufacturer(&manufacturer).is_some() {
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
            drain_by_rate: BTreeMap::new(),
            drain_by_game: BTreeMap::new(),
            trust: Default::default(),
            battery_runtime_complete: false,
            history_key: None,
            moved_from: None,
            low_threshold: None,
            hours_per_full: None,
            health_percent: None,
            health_fade_at_ms: None,
            firmware: None,
            mouse_config: None,
            vendor_app: false,
            transport: transport.into(),
            product,
            error: Some(error.into()),
            present,
            taught: false,
            unverified: false,
            unasked: false,
            confidence: None,
            doubts: Vec::new(),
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Brand;

    #[test]
    fn a_generic_windows_class_is_not_shown_as_the_maker() {
        let keyboard = DeviceReading::ok(Brand::new("Device"), "F108Pro Dongle", "2.4 GHz", 50, false)
            .identified_as("id", "(Standart sistem aygıtları)", "F108Pro Dongle");
        assert_eq!(keyboard.manufacturer, "Device");
        let mouse = DeviceReading::ok(Brand::new("YXT"), "2.4G Gaming Mouse", "2.4 GHz", 50, false)
            .identified_as("id", "YXT", "2.4G Gaming Mouse");
        assert_eq!(mouse.manufacturer, "YXT");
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
}
