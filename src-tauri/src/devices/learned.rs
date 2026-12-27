// Copyright (c) 2026 AxthrowA. All rights reserved.
//! User-taught devices.
//!
//! Hardware that exposes no standard battery field still tends to publish the
//! state of charge as a plain byte inside a vendor feature report. Guessing
//! which byte is unsafe on its own — see `hid_battery` — but once the user has
//! confirmed the value they see on their device, the exact location can be
//! stored and read back precisely on every poll.

use super::hid;
use super::{Brand, DeviceReading};
use hidapi::DeviceInfo;
use crate::history::{charge_history_key, CardKeys};
use crate::now_ms;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const STORE_FILE: &str = "devices.json";
const REPORT_MAX: usize = 64;
const MAX_TAUGHT: usize = 128;
/// A state of charge moves. Nothing says how fast, so the window is generous:
/// a keyboard resting at 92% through a working day is ordinary. A vendor report
/// that has not changed one bit in six hours of polling is not a measurement —
/// it is a constant the scan mistook for a percentage, because two samples
/// 180 ms apart cannot tell the two apart.
const STALE_AFTER_MS: u64 = 6 * 60 * 60 * 1000;
/// Guards against flagging a device on the single read that follows a long
/// suspend, where the clock has moved but the hardware has barely been asked.
const STALE_AFTER_POLLS: u32 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LearnedDevice {
    /// `VID:PID:USAGEPAGE:REPORTID:OFFSET`, stable across reboots.
    pub id: String,
    pub name: String,
    pub vendor_id: u16,
    pub product_id: u16,
    pub usage_page: u16,
    pub report_id: u8,
    /// Byte index inside the report payload (after the leading report ID).
    pub byte_offset: usize,
    /// Raw value that means 100% — 0 falls back to a plain percentage.
    #[serde(default)]
    pub max_value: u8,
    /// USB interface the scan actually probed. `None` on entries taught before
    /// the interface was recorded; those still match on VID/PID/usage page.
    #[serde(default)]
    pub interface: Option<i32>,
    /// HID usage inside the collection, paired with `usage_page`.
    #[serde(default)]
    pub usage: Option<u16>,
    /// Evidence that the taught location really is telemetry: the report as it
    /// last read, and when it last differed. Persisted so the verdict survives
    /// restarts instead of starting over every launch.
    #[serde(default)]
    pub last_payload: Option<Vec<u8>>,
    #[serde(default)]
    pub last_change_ms: Option<u64>,
    #[serde(default, skip_serializing)]
    pub polls: u32,
}

impl LearnedDevice {
    pub fn key(
        vendor_id: u16,
        product_id: u16,
        usage_page: u16,
        report_id: u8,
        offset: usize,
    ) -> String {
        format!("{vendor_id:04X}:{product_id:04X}:{usage_page:04X}:{report_id:02X}:{offset}")
    }

    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.id
            != Self::key(
                self.vendor_id,
                self.product_id,
                self.usage_page,
                self.report_id,
                self.byte_offset,
            )
        {
            return Err("Device identity does not match its hardware fields".into());
        }
        let name = self.name.trim();
        if name.is_empty() || name.chars().count() > 120 || name.chars().any(char::is_control) {
            return Err("Device name must be 1-120 printable characters".into());
        }
        if self.byte_offset >= 16 || self.max_value > 100 {
            return Err("Battery field is outside the supported report range".into());
        }
        if self
            .interface
            .is_some_and(|number| !(-1..=64).contains(&number))
        {
            return Err("HID interface number is invalid".into());
        }
        if self
            .last_payload
            .as_ref()
            .is_some_and(|payload| payload.len() >= REPORT_MAX)
        {
            return Err("Stored HID report is too large".into());
        }
        Ok(())
    }

    /// What the card this device makes is kept under; its name decides that.
    pub(crate) fn card_keys(&self) -> CardKeys {
        let kind = super::DeviceKind::infer(self.usage_page, self.usage.unwrap_or(0), &self.name);
        let mut card = DeviceReading::failed(Brand::identify(self.vendor_id, "", &self.name), self.name.clone(), "", "", false)
            .measured_on(self.vendor_id, self.product_id)
            .of_kind(kind);
        super::catalog::enrich(&mut card);
        CardKeys { identity: crate::hud::identity(&card), history_key: charge_history_key(&card, &[]) }
    }

    /// Every collection the taught byte could live in.
    fn matches(&self, info: &DeviceInfo) -> bool {
        info.vendor_id() == self.vendor_id
            && info.product_id() == self.product_id
            && info.usage_page() == self.usage_page
    }

    /// The one collection the scan read the byte from.
    fn is_exact(&self, info: &DeviceInfo) -> bool {
        self.interface
            .is_some_and(|number| number == info.interface_number())
            && self.usage.is_none_or(|usage| usage == info.usage())
    }

    fn percent(&self, raw: u8) -> Option<u8> {
        let max = if self.max_value == 0 {
            100
        } else {
            self.max_value
        };
        if max == 100 {
            return (raw <= 100).then_some(raw);
        }
        Some(((raw as u32 * 100) / max as u32).min(100) as u8)
    }
}

fn store_path() -> Option<PathBuf> {
    Some(crate::store::data_folder()?.join(STORE_FILE))
}

fn cache() -> &'static Mutex<Vec<LearnedDevice>> {
    static CACHE: OnceLock<Mutex<Vec<LearnedDevice>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(load_from_disk()))
}

fn load_from_disk() -> Vec<LearnedDevice> {
    let Some(path) = store_path() else {
        return Vec::new();
    };
    if fs::metadata(&path).is_ok_and(|metadata| metadata.len() > 2 * 1024 * 1024) {
        return Vec::new();
    }
    let Ok(raw) = fs::read_to_string(&path) else {
        return Vec::new();
    };
    let mut devices: Vec<LearnedDevice> = serde_json::from_str(&raw).unwrap_or_default();
    devices.retain(|device| device.validate().is_ok());
    devices.truncate(MAX_TAUGHT);
    devices
}

fn save_to_disk(devices: &[LearnedDevice]) -> Result<(), String> {
    let path = store_path().ok_or("No writable app data directory.")?;
    let json = serde_json::to_string_pretty(devices).map_err(|e| e.to_string())?;
    crate::store::write_whole(&path, json.as_bytes()).map_err(|e| e.to_string())
}

pub fn all() -> Vec<LearnedDevice> {
    cache().lock().map(|list| list.clone()).unwrap_or_default()
}

fn remote() -> &'static Mutex<Vec<LearnedDevice>> {
    static REMOTE: OnceLock<Mutex<Vec<LearnedDevice>>> = OnceLock::new();
    REMOTE.get_or_init(|| Mutex::new(Vec::new()))
}

/// What a catalog may describe: a valid location on a vendor page (from
/// `0xFF00`). The rules file may name an interface instead of a page; a
/// catalog entry has no such way in, because a standard page carries the
/// keyboards and mice of every maker.
/// Returns the entries kept and how many were dropped.
pub(crate) fn catalog_entries(mut devices: Vec<LearnedDevice>) -> (Vec<LearnedDevice>, usize) {
    let before = devices.len();
    devices.retain(|device| device.validate().is_ok() && device.usage_page >= 0xFF00);
    let dropped = before - devices.len();
    (devices, dropped)
}

/// Locations from the signed catalog (`remote_catalog`); each is checked as
/// if the user had taught it, and the bad ones are dropped. What the user
/// teaches by hand or imports is not held to the vendor-page rule.
pub(crate) fn set_remote(devices: Vec<LearnedDevice>) {
    set_remote_logged(devices, crate::devices::diagnostics::emit_line);
}

fn set_remote_logged(devices: Vec<LearnedDevice>, log: impl Fn(&str)) {
    let (devices, dropped) = catalog_entries(devices);
    if dropped > 0 {
        log(&format!("[catalog] {dropped} entries dropped: not a valid location on a vendor page"));
    }
    if let Ok(mut list) = remote().lock() {
        *list = devices;
    }
}

/// Adding the same location twice just updates the name.
pub fn add(device: LearnedDevice) -> Result<Vec<LearnedDevice>, String> {
    add_all(vec![device])
}

/// Adds all of them, or none when one is refused.
pub(crate) fn add_all(devices: Vec<LearnedDevice>) -> Result<Vec<LearnedDevice>, String> {
    let mut list = cache().lock().map_err(|_| "device list is poisoned")?;
    if !devices.is_empty() {
        let next = with_added(&list, devices)?;
        save_to_disk(&next)?;
        *list = next;
    }
    Ok(list.clone())
}

fn with_added(list: &[LearnedDevice], devices: Vec<LearnedDevice>) -> Result<Vec<LearnedDevice>, String> {
    let mut next = list.to_vec();
    for device in devices {
        put(&mut next, device)?;
    }
    Ok(next)
}

fn put(next: &mut Vec<LearnedDevice>, mut device: LearnedDevice) -> Result<(), String> {
    device.validate()?;
    match next.iter_mut().find(|existing| existing.id == device.id) {
        Some(existing) => {
            // Telemetry evidence belongs to the hardware observations, never
            // to a WebView-supplied rename or add request.
            device.last_payload = existing.last_payload.clone();
            device.last_change_ms = existing.last_change_ms;
            device.polls = existing.polls;
            *existing = device;
        }
        None => {
            if next.len() >= MAX_TAUGHT {
                return Err("Too many taught devices".into());
            }
            device.last_payload = None;
            device.last_change_ms = None;
            device.polls = 0;
            next.push(device);
        }
    }
    Ok(())
}

pub fn remove(id: &str) -> Result<Vec<LearnedDevice>, String> {
    let mut list = cache().lock().map_err(|_| "device list is poisoned")?;
    let mut next = list.clone();
    next.retain(|device| device.id != id);
    save_to_disk(&next)?;
    *list = next.clone();
    Ok(next)
}

/// Record what the report actually held this poll.
///
/// Returns whether the taught location still looks like a reading. The whole
/// report is compared, not just the taught byte: a live report almost always
/// carries something that moves next to the value — a counter, a status flag, a
/// checksum — while a frozen block of bytes is a constant the firmware answers
/// with and never updates.
fn note_observation(id: &str, payload: &[u8]) -> bool {
    let mut list = match cache().lock() {
        Ok(list) => list,
        Err(poisoned) => poisoned.into_inner(),
    };
    let Some(device) = list.iter_mut().find(|device| device.id == id) else {
        return true;
    };

    let now = now_ms();
    let mut changed = false;
    if device.last_payload.as_deref() == Some(payload) {
        device.polls = device.polls.saturating_add(1);
    } else {
        device.last_payload = Some(payload.to_vec());
        device.last_change_ms = Some(now);
        device.polls = 0;
        changed = true;
    }

    let unchanged_for = device
        .last_change_ms
        .map_or(0, |since| now.saturating_sub(since));
    let verified = device.polls < STALE_AFTER_POLLS || unchanged_for < STALE_AFTER_MS;

    // A live report changes at nearly every poll. A written one that is hours
    // old does no harm: the next read differs from it, and that is a change too.
    static WRITTEN_MS: AtomicU64 = AtomicU64::new(0);
    if changed && crate::store::records_due(WRITTEN_MS.load(Ordering::Relaxed), now) {
        WRITTEN_MS.store(now, Ordering::Relaxed);
        let snapshot = list.clone();
        drop(list);
        let _ = save_to_disk(&snapshot);
    }
    verified
}

/// Read every taught device. Ones that are not currently connected are
/// reported as absent so they drop out of the snapshot instead of going stale.
pub fn read_all() -> Vec<DeviceReading> {
    let mut devices = all();
    // What the user taught wins over the catalog for the same hardware.
    let catalog: Vec<LearnedDevice> = remote()
        .lock()
        .map(|list| list.clone())
        .unwrap_or_default()
        .into_iter()
        .filter(|entry| {
            !devices
                .iter()
                .any(|own| own.vendor_id == entry.vendor_id && own.product_id == entry.product_id)
        })
        .collect();
    if devices.is_empty() && catalog.is_empty() {
        return Vec::new();
    }

    // Opened and read outside the shared HID lock; see `hid::infos`.
    let interfaces = hid::infos(|info| {
        devices.iter().chain(catalog.iter()).any(|device| device.matches(info))
    });
    // A catalog entry is a card only while its hardware is here; a catalog
    // of hundreds must not become hundreds of "not connected" cards.
    devices.extend(
        catalog
            .into_iter()
            .filter(|entry| interfaces.iter().any(|info| entry.matches(info))),
    );
    if devices.is_empty() {
        return Vec::new();
    }
    let result: Vec<DeviceReading> = {
        let mut out = Vec::with_capacity(devices.len());
        for device in &devices {
            // Hardware a dedicated reader speaks for is not merely better read
            // that way — polling the taught byte actively breaks it. An Aula
            // receiver answers its charge over one vendor collection and holds
            // the taught constant in another, and a feature request to the
            // second leaves the first unable to reply: the keyboard reads as
            // absent while the byte that is not a charge level reports on.
            if hid::covered_by_a_reader(device.vendor_id) {
                continue;
            }
            // One product usually publishes several collections behind the same
            // usage page, and only one of them carries the report the scan read.
            // Picking whichever the enumeration happened to list first lands on
            // a static vendor report: a percentage that never moves again.
            let mut collections: Vec<&DeviceInfo> = interfaces
                .iter()
                .filter(|info| device.matches(info))
                .collect();
            collections.sort_by_key(|info| !device.is_exact(info));

            let mut reading = None;
            for info in collections {
                let Ok(handle) = hid::open(info.path()) else {
                    continue;
                };
                let mut buf = [0u8; REPORT_MAX];
                buf[0] = device.report_id;
                let Ok(read) = handle.get_feature_report(&mut buf) else {
                    continue;
                };
                // Byte 0 is the report ID; the payload starts after it. A read
                // that short means this collection does not answer the report
                // at all — slicing it would panic, and `panic = "abort"` in the
                // release profile takes the whole tray app down with it.
                let end = read.min(REPORT_MAX);
                if end <= 1 {
                    continue;
                }
                let Some(payload) = buf.get(1..end) else {
                    continue;
                };
                let Some(raw) = payload.get(device.byte_offset).copied() else {
                    continue;
                };
                if let Some(percent) = device.percent(raw) {
                    let verified = note_observation(&device.id, payload);
                    reading = Some(
                        DeviceReading::taught(
                            Brand::identify(device.vendor_id, "", &device.name),
                            device.name.clone(),
                            hid::transport_label(info),
                            percent,
                            verified,
                        )
                        .measured_on(device.vendor_id, device.product_id)
                        .of_kind(super::DeviceKind::infer(
                            info.usage_page(),
                            info.usage(),
                            &device.name,
                        )),
                    );
                    break;
                }
            }
            out.push(reading.unwrap_or_else(|| {
                DeviceReading::failed(
                    Brand::identify(device.vendor_id, "", &device.name),
                    device.name.clone(),
                    "HID",
                    "Taught device is not connected.",
                    false,
                )
            }));
        }
        out
    };

    result
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> LearnedDevice {
        LearnedDevice {
            id: LearnedDevice::key(0x1234, 0x5678, 0xff00, 1, 2),
            name: "Test keyboard".into(),
            vendor_id: 0x1234,
            product_id: 0x5678,
            usage_page: 0xff00,
            report_id: 1,
            byte_offset: 2,
            max_value: 100,
            interface: Some(1),
            usage: Some(1),
            last_payload: None,
            last_change_ms: None,
            polls: 0,
        }
    }

    #[test]
    fn a_remote_entry_on_a_standard_page_is_dropped() {
        let on_page = |page: u16| {
            let mut device = sample();
            device.usage_page = page;
            device.id = LearnedDevice::key(0x1234, 0x5678, page, 1, 2);
            device
        };
        let mut invalid = on_page(0xff00);
        invalid.byte_offset = 99;
        let (kept, dropped) = catalog_entries(vec![on_page(0x0001), on_page(0x000c), on_page(0xfeff), on_page(0xff00), on_page(0xff02), invalid]);
        let pages: Vec<u16> = kept.iter().map(|device| device.usage_page).collect();
        assert_eq!((pages, dropped), (vec![0xff00, 0xff02], 4));
        // What the user teaches is held to `validate` only.
        assert!(on_page(0x0001).validate().is_ok());
    }

    #[test]
    fn set_remote_keeps_vendor_pages_only_and_says_how_many_it_dropped() {
        let on_page = |page: u16| {
            let mut device = sample();
            device.usage_page = page;
            device.id = LearnedDevice::key(0x1234, 0x5678, page, 1, 2);
            device
        };
        let lines = std::cell::RefCell::new(Vec::new());
        set_remote_logged(vec![on_page(0x0001), on_page(0x0006), on_page(0xff02)], |line| lines.borrow_mut().push(line.to_string()));
        let kept: Vec<u16> = remote().lock().unwrap().iter().map(|device| device.usage_page).collect();
        set_remote_logged(Vec::new(), |_| {});
        assert_eq!(kept, [0xff02]);
        assert_eq!(lines.borrow().len(), 1, "one line, not one per entry");
        assert!(lines.borrow()[0].contains('2'));
    }

    #[test]
    fn a_new_name_gives_a_taught_device_other_keys() {
        let keys = |name: &str| LearnedDevice { name: name.into(), ..sample() }.card_keys();
        let old = keys("Rampage Desk");
        assert_eq!((old.identity.as_str(), old.history_key.as_str()), ("Rampage Rampage Desk", "model:rampage:rampagedesk"));
        let new = keys("Masa Klavyesi");
        assert_eq!((new.identity.as_str(), new.history_key.as_str()), ("Masa Masa Klavyesi", "model:masa:masaklavyesi"));
    }

    #[test]
    fn devices_are_added_all_or_none() {
        let at = |offset: usize| LearnedDevice {
            id: LearnedDevice::key(0x1234, 0x5678, 0xff00, 1, offset),
            byte_offset: offset,
            ..sample()
        };
        let known = LearnedDevice { last_change_ms: Some(7), ..at(2) };
        let renamed = LearnedDevice { name: "New name".into(), ..at(2) };
        let list = with_added(&[known], vec![renamed, at(3)]).unwrap();
        assert_eq!((list.len(), list[0].name.as_str(), list[0].last_change_ms), (2, "New name", Some(7)));

        let product = |id: u16| LearnedDevice { id: LearnedDevice::key(0x1234, id, 0xff00, 1, 2), product_id: id, ..sample() };
        let full: Vec<_> = (0..MAX_TAUGHT as u16).map(product).collect();
        assert!(with_added(&full, vec![product(0)]).is_ok(), "one already there needs no room");
        assert!(with_added(&full, vec![product(9_000)]).is_err());
    }

    #[test]
    fn accepted_device_matches_the_scanned_report_shape() {
        assert!(sample().validate().is_ok());
    }

    #[test]
    fn forged_or_oversized_device_records_are_rejected() {
        let mut device = sample();
        device.id = "other".into();
        assert!(device.validate().is_err());
        let mut device = sample();
        device.name = "\n".into();
        assert!(device.validate().is_err());
        let mut device = sample();
        device.byte_offset = 1000;
        device.id = LearnedDevice::key(0x1234, 0x5678, 0xff00, 1, 1000);
        assert!(device.validate().is_err());
        let mut device = sample();
        device.last_payload = Some(vec![0; REPORT_MAX]);
        assert!(device.validate().is_err());
    }
}
