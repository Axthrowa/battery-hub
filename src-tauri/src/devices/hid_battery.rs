// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Generic HID battery — vendor independent, driven by the report descriptor.
//!
//! Every HID interface is asked for its report descriptor; if it declares a
//! state-of-charge field (Battery System page `0x85`, or Generic Device
//! Controls `Battery Strength`) the exact bits are read. Devices whose
//! descriptor hides the field fall back to a byte scan, but only inside
//! collections that are supposed to carry a battery.
//!
//! Note: hidapi's `windows-native` backend compiles no `get_input_report`
//! (it is gated on the C library / Linux), so fields that live in an Input
//! report are captured from the interrupt endpoint and matched by report ID.

use super::hid;
use super::hid_descriptor::{self as desc, BatteryField, BatteryLayout, ReportKind};
use super::{Brand, DeviceReading};
use super::hid::HidDevice;
use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

/// HID_MAX_DESCRIPTOR_SIZE.
const DESCRIPTOR_MAX: usize = 4096;
/// Matches the report size the specialized readers use on this hardware.
const REPORT_MAX: usize = 64;
const READ_TIMEOUT_MS: i32 = 40;
/// Upper bound on waiting for a battery Input report to arrive.
const INPUT_BUDGET_MS: u64 = 120;
/// Report IDs commonly used by battery collections, 0x00 last (unnumbered).
const HEURISTIC_REPORT_IDS: [u8; 9] = [0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08, 0x00];

/// Report descriptors are static per interface, so each path is parsed once:
/// after the first poll only the devices in `worth_opening` are opened again.
/// A failed read is not kept: the device may just have been busy.
fn layout_cache() -> &'static Mutex<HashMap<String, BatteryLayout>> {
    static CACHE: OnceLock<Mutex<HashMap<String, BatteryLayout>>> = OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Whether an interface can have a level to read. `known` is its parsed
/// descriptor, once that was read.
fn worth_opening(known: Option<&BatteryLayout>, scannable: bool, sony_pad: bool) -> bool {
    scannable || sony_pad || known.is_none_or(BatteryLayout::has_battery)
}

fn layout_of(dev: &HidDevice) -> Option<BatteryLayout> {
    let mut raw = [0u8; DESCRIPTOR_MAX];
    let read = dev.get_report_descriptor(&mut raw).ok()?;
    let end = read.min(DESCRIPTOR_MAX);
    raw.get(..end).filter(|descriptor| !descriptor.is_empty()).map(desc::parse)
}

/// Feature reports come back with the report ID as byte 0 — even for
/// unnumbered devices, where it is `0x00`. The payload starts at byte 1.
fn feature_payload(dev: &HidDevice, report_id: u8) -> Option<Vec<u8>> {
    let mut buf = [0u8; REPORT_MAX];
    buf[0] = report_id;
    let read = dev.get_feature_report(&mut buf).ok()?;
    let end = read.min(REPORT_MAX);
    buf.get(1..end).filter(|payload| !payload.is_empty()).map(<[u8]>::to_vec)
}

/// Wait for one interrupt report belonging to `report_id`. Unlike feature
/// reports, an interrupt read carries the leading ID byte only when the
/// descriptor declares report IDs — reading it as data is the `0x02 → 2%` bug.
fn input_payload(dev: &HidDevice, report_id: u8, uses_report_ids: bool) -> Option<Vec<u8>> {
    let deadline = Instant::now() + Duration::from_millis(INPUT_BUDGET_MS);
    loop {
        let mut buf = [0u8; REPORT_MAX];
        let read = dev.read_timeout(&mut buf, READ_TIMEOUT_MS).ok()?;
        let end = read.min(REPORT_MAX);
        if end > 0 {
            let report = buf.get(..end).unwrap_or_default();
            if !uses_report_ids {
                return Some(report.to_vec());
            }
            // The endpoint also carries unrelated reports (mouse moves, keys).
            if let [id, payload @ ..] = report {
                if *id == report_id && !payload.is_empty() {
                    return Some(payload.to_vec());
                }
            }
        }
        if Instant::now() >= deadline {
            return None;
        }
    }
}

fn payload_for(dev: &HidDevice, field: &BatteryField, uses_report_ids: bool) -> Option<Vec<u8>> {
    match field.kind {
        ReportKind::Feature => feature_payload(dev, field.report_id),
        ReportKind::Input => input_payload(dev, field.report_id, uses_report_ids),
    }
}

/// Exact read: the descriptor told us the report, the offset and the range.
fn read_from_layout(
    dev: &HidDevice,
    layout: &BatteryLayout,
    uses_report_ids: bool,
) -> Option<(u8, bool)> {
    let charge = layout.charge?;
    let payload = payload_for(dev, &charge, uses_report_ids)?;
    let percent = desc::to_percent(desc::field_value(&payload, &charge)?, &charge)?;

    let charging = match layout.charging {
        // Same report as the SOC field — no second round trip.
        Some(flag) if flag.same_report(&charge) => {
            desc::field_value(&payload, &flag).unwrap_or(0) != 0
        }
        Some(flag) => {
            payload_for(dev, &flag, uses_report_ids)
                .and_then(|bytes| desc::field_value(&bytes, &flag))
                .unwrap_or(0)
                != 0
        }
        None => false,
    };

    Some((percent, charging))
}

/// Fallback for descriptors that declare no battery usage: probe the usual
/// report IDs and take the first byte that reads like a percentage.
fn read_heuristic(dev: &HidDevice, uses_report_ids: bool) -> Option<(u8, bool)> {
    for report_id in HEURISTIC_REPORT_IDS {
        let mut buf = [0u8; REPORT_MAX];
        buf[0] = report_id;
        if let Ok(read) = dev.get_feature_report(&mut buf) {
            if let Some(percent) = desc::plausible_percent(buf.get(..read).unwrap_or(buf.as_slice()), true) {
                return Some((percent, false));
            }
        }
    }

    // Some devices only publish battery on the interrupt endpoint.
    let mut buf = [0u8; REPORT_MAX];
    let read = dev.read_timeout(&mut buf, READ_TIMEOUT_MS).ok()?;
    desc::plausible_percent(buf.get(..read).unwrap_or(buf.as_slice()), uses_report_ids)
        .map(|percent| (percent, false))
}

fn is_wireless_receiver(info: &hidapi::DeviceInfo) -> bool {
    let name = format!(
        "{} {}",
        info.manufacturer_string().unwrap_or_default(),
        info.product_string().unwrap_or_default()
    )
    .to_ascii_lowercase();
    name.contains("receiver")
        || name.contains("dongle")
        || name.contains("2.4g")
        || name.contains("2.4 g")
        || name.contains("wireless")
}

/// Collections where a byte scan is defensible rather than reckless: only the
/// battery pages. A receiver's mouse, keyboard, consumer and vendor collections
/// carry movement, keys and config bytes, and the first one between 1 and 100
/// read as a battery level — a generic 2.4 GHz mouse showed 1%.
pub(super) fn battery_collection(usage_page: u16) -> bool {
    usage_page == desc::PAGE_BATTERY_SYSTEM || usage_page == desc::PAGE_GENERIC_DEVICE
}

/// Gamepads only: other 054C products (headsets) have no such report, and
/// asking them for one is a request they were never built to answer.
fn sony_gamepad(product_id: u16) -> bool {
    matches!(product_id, 0x05C4 | 0x09CC | 0x0BA0 | 0x0CE6 | 0x0DF2)
}

/// Battery nibble of a full input report: byte 30 on a DualShock 4, byte 53 on
/// a DualSense.
fn decode_sony(product_id: u16, report: &[u8]) -> Option<(u8, bool)> {
    let offset = match product_id {
        0x05C4 | 0x09CC | 0x0BA0 => 30,
        0x0CE6 | 0x0DF2 => 53,
        _ => return None,
    };
    let byte = *report.get(offset)?;
    let level = (byte & 0x0F).min(10);
    Some((level * 10, (byte & 0x10) != 0))
}

fn read_sony_gamepad(dev: &HidDevice, product_id: u16) -> Option<(u8, bool)> {
    let mut buf = [0u8; 64];
    buf[0] = 0x01;
    if let Ok(n) = dev.get_feature_report(&mut buf) {
        if let Some(found) = buf.get(..n).and_then(|report| decode_sony(product_id, report)) {
            return Some(found);
        }
    }
    let mut in_buf = [0u8; 64];
    let n = dev.read_timeout(&mut in_buf, 40).ok()?;
    in_buf.get(..n).filter(|report| report.first() == Some(&0x01)).and_then(|report| decode_sony(product_id, report))
}

/// Laptop / UPS batteries — Battery Hub is for peripherals.
fn is_system_battery(manufacturer: &str, product: &str) -> bool {
    let hay = format!("{manufacturer} {product}").to_ascii_lowercase();
    hay.contains("system")
        || hay.contains("acpi")
        || hay.contains("primary battery")
        || hay.contains("microsoft acpi")
}

/// HID collections of one USB device have different paths (and sometimes
/// different interface numbers). Keep the physical instance portion so a
/// battery found on a later collection can replace a weaker reading from an
/// earlier one without collapsing a second, identical device.
fn physical_instance_key(info: &hidapi::DeviceInfo) -> String {
    physical_instance_key_from_parts(
        info.vendor_id(),
        info.product_id(),
        info.serial_number(),
        &info.path().to_string_lossy(),
    )
}

fn physical_instance_key_from_parts(
    vendor_id: u16,
    product_id: u16,
    serial: Option<&str>,
    path: &str,
) -> String {
    let prefix = format!("{vendor_id:04x}:{product_id:04x}:");
    if let Some(serial) = serial.map(str::trim).filter(|s| !s.is_empty()) {
        return format!("{prefix}serial:{}", serial.to_ascii_lowercase());
    }

    let path = path.to_ascii_lowercase();
    let parts: Vec<&str> = path.split('#').collect();
    if let (true, [_, hardware, instance, ..]) = (path.starts_with(r"\\?\hid#"), parts.as_slice()) {
        let hardware = hardware
            .split('&')
            .filter(|part| !part.starts_with("mi_") && !part.starts_with("col"))
            .collect::<Vec<_>>()
            .join("&");
        let mut instance: Vec<&str> = instance.split('&').collect();
        if instance.len() > 1
            && instance
                .last()
                .is_some_and(|part| part.len() == 4 && part.chars().all(|c| c.is_ascii_hexdigit()))
        {
            instance.pop();
        }
        if !hardware.is_empty() && !instance.is_empty() {
            return format!("{prefix}{hardware}#{}", instance.join("&"));
        }
    }
    format!("{prefix}{path}")
}

fn reading_key(instance: &str, product: &str, kind: super::DeviceKind) -> String {
    // A multi-device receiver can expose a mouse and a keyboard under one USB
    // instance. Keep their HID usage-derived kinds separate when they differ.
    format!(
        "{instance}|{kind:?}|{}",
        product.trim().to_ascii_lowercase()
    )
}

fn keep_best_reading(
    out: &mut Vec<DeviceReading>,
    seen: &mut HashMap<String, (usize, u8)>,
    key: String,
    reading: DeviceReading,
    evidence: u8,
) {
    if let Some((index, previous_evidence)) = seen.get_mut(&key) {
        if evidence > *previous_evidence {
            if let Some(slot) = out.get_mut(*index) {
                *slot = reading;
            }
            *previous_evidence = evidence;
        }
    } else {
        seen.insert(key, (out.len(), evidence));
        out.push(reading);
    }
}

/// Probe every HID interface for a standard state-of-charge field.
pub fn read_all() -> Vec<DeviceReading> {
    // The list is copied out; each interface is opened and read without
    // holding the shared HID lock, so other readers are not kept waiting.
    let interfaces = hid::infos(|_| true);
    let mut seen: HashMap<String, (usize, u8)> = HashMap::new();
    let mut out = Vec::new();
    for info in &interfaces {
        let product = info
            .product_string()
            .filter(|s| !s.is_empty())
            .unwrap_or("HID Battery Device")
            .to_string();
        let mfr = info.manufacturer_string().unwrap_or("").to_string();
        if is_system_battery(&mfr, &product) {
            continue;
        }
        // A receiver whose vendor has its own reader answers through that
        // reader. The descriptor field on these reads a constant — 2 on a
        // Compx dongle, 1 on a Logitech one — which put a second, nearly
        // empty card beside the real device. The 258A cable interface of
        // an Aula board is the same keyboard as its dongle.
        if info.vendor_id() == 0x258A
            || (hid::covered_by_a_reader(info.vendor_id()) && is_wireless_receiver(info))
        {
            continue;
        }
        let path_key = info.path().to_string_lossy().into_owned();
        let cached = layout_cache()
            .lock()
            .ok()
            .and_then(|cache| cache.get(&path_key).cloned());
        let scannable = battery_collection(info.usage_page());
        let sony_pad = info.vendor_id() == 0x054C && sony_gamepad(info.product_id());
        if !worth_opening(cached.as_ref(), scannable, sony_pad) {
            continue;
        }

        let Ok(dev) = hid::open(info.path()) else {
            continue;
        };

        let layout = match cached {
            Some(known) => Some(known),
            None => {
                let parsed = layout_of(&dev);
                if let (Some(parsed), Ok(mut cache)) = (&parsed, layout_cache().lock()) {
                    cache.insert(path_key, parsed.clone());
                }
                parsed
            }
        };
        // Descriptor unavailable → assume numbered reports, matching the
        // feature-report convention, so the ID is never read as a percent.
        let uses_report_ids = layout.as_ref().map(|l| l.uses_report_ids).unwrap_or(true);

        let mut reading = match layout {
            Some(ref found) if found.has_battery() => {
                read_from_layout(&dev, found, uses_report_ids)
            }
            _ => None,
        };
        let mut evidence = if reading.is_some() { 3 } else { 0 };
        if reading.is_none() && sony_pad {
            reading = read_sony_gamepad(&dev, info.product_id());
            if reading.is_some() {
                evidence = 2;
            }
        }
        if reading.is_none() && scannable {
            reading = read_heuristic(&dev, uses_report_ids);
            if reading.is_some() {
                evidence = 1;
            }
        }

        if let Some((percent, charging)) = reading {
            let brand = Brand::identify(info.vendor_id(), &mfr, &product);
            let transport = hid::transport_label(info);
            let kind = super::DeviceKind::infer(info.usage_page(), info.usage(), &product);
            let key = reading_key(&physical_instance_key(info), &product, kind);
            keep_best_reading(
                &mut out,
                &mut seen,
                key,
                DeviceReading::ok(brand, &product, transport, percent, charging)
                    .ranked(super::RANK_DESCRIPTOR)
                    .measured_on(info.vendor_id(), info.product_id())
                    .identified_as(
                        super::wireless_inventory::hid_device_id(info),
                        &mfr,
                        &product,
                    )
                    .of_kind(kind),
                evidence,
            );
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{decode_sony, keep_best_reading, physical_instance_key_from_parts, reading_key};
    use crate::devices::{Brand, DeviceKind, DeviceReading};
    use std::collections::HashMap;

    #[test]
    fn probes_collections_without_conflating_identical_physical_devices() {
        let mouse = physical_instance_key_from_parts(
            0x1234,
            0x5678,
            None,
            r"\\?\hid#vid_1234&pid_5678&mi_00&col01#8&111111&0&0000#{guid}",
        );
        let battery = physical_instance_key_from_parts(
            0x1234,
            0x5678,
            None,
            r"\\?\hid#vid_1234&pid_5678&mi_01&col02#8&111111&0&0001#{guid}",
        );
        let second_device = physical_instance_key_from_parts(
            0x1234,
            0x5678,
            None,
            r"\\?\hid#vid_1234&pid_5678&mi_01&col02#8&222222&0&0001#{guid}",
        );
        assert_eq!(mouse, battery);
        assert_ne!(battery, second_device);
    }

    #[test]
    fn descriptor_reading_replaces_heuristic_from_same_device() {
        let mut out = Vec::new();
        let mut seen = HashMap::new();
        let key = reading_key("physical-a", "Wireless Mouse", DeviceKind::Mouse);
        keep_best_reading(
            &mut out,
            &mut seen,
            key.clone(),
            DeviceReading::ok(Brand::new("test"), "Wireless Mouse", "2.4 GHz", 20, false),
            1,
        );
        keep_best_reading(
            &mut out,
            &mut seen,
            key,
            DeviceReading::ok(Brand::new("test"), "Wireless Mouse", "2.4 GHz", 80, false),
            3,
        );
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].percent, Some(80));
    }

    #[test]
    fn an_interface_without_a_battery_is_not_opened_again() {
        use super::{desc, worth_opening};
        let battery = desc::parse(&[
            0x05, 0x06, 0x09, 0x20, 0x15, 0x00, 0x26, 0x64, 0x00, 0x75, 0x08, 0x95, 0x01, 0x81, 0x02,
        ]);
        let none = desc::parse(&[0x05, 0x01, 0x09, 0x02, 0xA1, 0x01, 0xC0]);
        assert!(battery.has_battery() && !none.has_battery());
        assert!(worth_opening(None, false, false), "not read yet, or the read failed");
        assert!(worth_opening(Some(&battery), false, false));
        assert!(!worth_opening(Some(&none), false, false));
        assert!(worth_opening(Some(&none), true, false), "a battery page is scanned");
        assert!(worth_opening(Some(&none), false, true), "a pad has its level in the input report");
    }

    #[test]
    fn sony_pads_are_read_at_their_own_offsets() {
        let mut report = [0u8; 64];
        report[0] = 0x01;
        report[30] = 0x18; // DS4: level 8, cable
        report[53] = 0x05; // DualSense: level 5
        assert_eq!(decode_sony(0x05C4, &report), Some((80, true)));
        assert_eq!(decode_sony(0x09CC, &report), Some((80, true)));
        assert_eq!(decode_sony(0x0CE6, &report), Some((50, false)));
        assert_eq!(decode_sony(0x0CE6, &report[..40]), None, "too short");
        assert_eq!(decode_sony(0x0D58, &report), None, "a headset is not a gamepad");
    }
}
