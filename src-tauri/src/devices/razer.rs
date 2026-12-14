// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Razer BlackShark V2 HyperSpeed — vendor HID over the HyperSpeed dongle.

use super::hid::{self, RAZER_PID_DONGLE, RAZER_PID_WIRED, RAZER_VID};
use super::{Brand, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use std::cmp::Reverse;
use std::ffi::CString;
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub(super) const REPORT_LEN: usize = 64;
pub(super) const REPORT_ID: u8 = 0x02;
const RF_WAKE: u8 = 0x05;
const CHANNEL: u8 = 0x60;
const CRC_INDEX: usize = 62;
const CLASS_HEADSET: u8 = 0x80;
const CMD_BATTERY: u8 = 0x21;
const CMD_CHARGING: u8 = 0x2A;
const CMD_LINK: u8 = 0x20;

/// Windows splits the dongle's MI_03 interface into several top-level
/// collections; battery replies only ever arrive on the 0xFF14 vendor page
/// (Col04 in the device path), never on 0xFF13.
const PREFERRED_USAGE_PAGE: u16 = 0xFF14;
const VENDOR_USAGE_PAGE_MIN: u16 = 0xFF00;

const PRODUCT_NAME: &str = "Razer BlackShark V2 HyperSpeed";

fn xor_checksum(buf: &[u8]) -> u8 {
    buf.iter().take(CRC_INDEX).fold(0u8, |crc, byte| crc ^ byte)
}

fn build_query(cmd: u8, dongle: bool) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[2] = CHANNEL;
    buf[6] = 0x04;
    buf[10] = cmd;
    buf[12] = 0x00;
    if dongle {
        buf[9] = CLASS_HEADSET;
        buf[CRC_INDEX] = xor_checksum(&buf);
    }
    buf
}

fn parse_reply(data: &[u8], expected_cmd: u8) -> Option<u8> {
    // hidapi may or may not prefix the report id depending on the collection.
    let payload = match data {
        [REPORT_ID, ..] => data,
        [_, rest @ ..] if data.len() > 14 && rest.first() == Some(&REPORT_ID) => rest,
        _ => return None,
    };
    match payload.get(10..14) {
        Some(&[cmd, 0x01, _, value]) if cmd == expected_cmd => Some(value),
        _ => None,
    }
}

/// One conversation with the headset at a time: the poll and a settings
/// change would otherwise read each other's replies.
pub(super) static IO: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub(super) fn device_score(info: &DeviceInfo) -> i32 {
    let mut score = if info.product_id() == RAZER_PID_DONGLE {
        1
    } else {
        0
    };
    match info.usage_page() {
        PREFERRED_USAGE_PAGE => score += 100,
        page if page >= VENDOR_USAGE_PAGE_MIN => score += 40,
        _ => {}
    }
    let path = info.path().to_string_lossy().to_ascii_lowercase();
    if path.contains("col04") {
        score += 10;
    } else if path.contains("mi_03") {
        score += 4;
    }
    score
}

pub(super) fn write_report(dev: &HidDevice, data: &[u8]) -> bool {
    match dev.write(data) {
        Ok(n) if n > 0 => true,
        _ => dev.send_feature_report(data).is_ok(),
    }
}

pub(super) fn drain(dev: &HidDevice) {
    let mut buf = [0u8; REPORT_LEN + 1];
    for _ in 0..24 {
        match dev.read_timeout(&mut buf, 5) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

fn query_byte(dev: &HidDevice, cmd: u8, dongle: bool, timeout_ms: u64) -> Option<u8> {
    let report = build_query(cmd, dongle);
    drain(dev);
    if !write_report(dev, &report) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; REPORT_LEN + 1];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return None;
        }
        let wait = (remaining.as_millis() as i32).clamp(1, 250);
        if let Ok(n) = dev.read_timeout(&mut buf, wait) {
            if n > 0 {
                if let Some(v) = parse_reply(buf.get(..n).unwrap_or(buf.as_slice()), cmd) {
                    return Some(v);
                }
            }
        }
    }
}

/// Consecutive polls the headset has stayed silent.
///
/// A dongle left plugged into a desktop is the normal case, and a headset that
/// is switched off answers none of these queries: at full timeouts that is
/// three seconds burned on every poll, which is most of what the refresh button
/// waits for. Once it is clearly off the same queries are asked briefly, and a
/// single answer puts the full budget back.
static SILENT_POLLS: AtomicU32 = AtomicU32::new(0);
const SILENT_POLLS_BEFORE_BACKOFF: u32 = 3;

/// Milliseconds to wait for one reply, given how long the headset has been off.
fn budget(full: u64) -> u64 {
    if SILENT_POLLS.load(Ordering::Relaxed) >= SILENT_POLLS_BEFORE_BACKOFF {
        (full / 8).max(60)
    } else {
        full
    }
}

fn try_open(dev: &HidDevice, product_id: u16, product: &str) -> Option<DeviceReading> {
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    // Other BlackShark dongles speak the same framing; the wired form is the fallback below.
    let dongle = product_id != RAZER_PID_WIRED;
    let name = if product_id == RAZER_PID_DONGLE || product_id == RAZER_PID_WIRED || product.is_empty() {
        PRODUCT_NAME
    } else {
        product
    };

    let mut wake = [0u8; REPORT_LEN];
    wake[0] = RF_WAKE;
    let _ = write_report(dev, &wake);
    thread::sleep(Duration::from_millis(40));

    let _ = query_byte(dev, CMD_LINK, dongle, budget(500));

    let mut percent = query_byte(dev, CMD_BATTERY, dongle, budget(1200));
    if percent.is_none() && dongle {
        percent = query_byte(dev, CMD_BATTERY, false, budget(800));
    }
    let percent = percent?;
    let charging = query_byte(dev, CMD_CHARGING, dongle, budget(800)).unwrap_or(0) > 0;

    Some(
        DeviceReading::ok(
            Brand::razer(),
            name,
            if dongle { "2.4 GHz" } else { "USB" },
            percent.min(100),
            charging,
        )
        .ranked(crate::devices::RANK_VENDOR)
        .measured_on(RAZER_VID, product_id)
        .of_kind(crate::devices::DeviceKind::Headset),
    )
}

fn build_razer_frame(cmd_class: u8, cmd_id: u8, data_len: u8) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[0] = 0x00; // Report ID
    buf[1] = 0x00; // Status
    buf[2] = 0x1F; // Transaction ID
    buf[3] = 0x00;
    buf[4] = 0x00;
    buf[5] = 0x00;
    buf[6] = data_len;
    buf[7] = cmd_class;
    buf[8] = cmd_id;
    let mut crc = 0u8;
    for b in &buf[3..=88] {
        crc ^= b;
    }
    buf[89] = crc;
    buf[90] = 0x00;
    buf
}

fn query_openrazer_battery(dev: &HidDevice) -> Option<(u8, bool)> {
    let req = build_razer_frame(0x07, 0x80, 0x02);
    if dev.send_feature_report(&req).is_err() && dev.write(&req).is_err() {
        return None;
    }
    let mut buf = [0u8; 91];
    buf[0] = 0x00;
    if let Ok(n) = dev.get_feature_report(&mut buf) {
        if n >= 11 && buf[7] == 0x07 && buf[8] == 0x80 {
            // OpenRazer reports the level on a 0-255 scale, always.
            let pct = ((u32::from(buf[10]) * 100 + 127) / 255) as u8;
            if (1..=100).contains(&pct) {
                let chg_req = build_razer_frame(0x07, 0x84, 0x02);
                let mut chg_buf = [0u8; 91];
                let charging = if (dev.send_feature_report(&chg_req).is_ok()
                    || dev.write(&chg_req).is_ok())
                    && dev.get_feature_report(&mut chg_buf).is_ok()
                {
                    chg_buf[10] > 0
                } else {
                    false
                };
                return Some((pct, charging));
            }
        }
    }
    None
}

/// Cheap presence probe: enumerates our VID/PIDs without talking to the headset.
pub fn dongle_present() -> bool {
    hid::with_api(|api| api.device_list().any(|d| d.vendor_id() == RAZER_VID)).unwrap_or(false)
}

pub fn read_all() -> Vec<DeviceReading> {
    let devices: Vec<(CString, u16, String, String)> = match hid::with_api(|api| {
        let mut list: Vec<(i32, CString, u16, String, String)> = api
            .device_list()
            .filter(|d| d.vendor_id() == RAZER_VID)
            .map(|d| {
                let prod = d
                    .product_string()
                    .unwrap_or("Razer Device")
                    .trim()
                    .to_string();
                let transport = hid::transport_label(d).to_string();
                (
                    device_score(d),
                    d.path().to_owned(),
                    d.product_id(),
                    prod,
                    transport,
                )
            })
            .collect();
        list.sort_by_key(|(score, _, _, _, _)| Reverse(*score));
        list.into_iter()
            .map(|(_, path, pid, prod, transport)| (path, pid, prod, transport))
            .collect()
    }) {
        Ok(v) => v,
        Err(e) => {
            return vec![DeviceReading::failed(
                Brand::razer(),
                "Razer Device",
                "",
                e,
                false,
            )]
        }
    };

    if devices.is_empty() {
        return vec![DeviceReading::failed(
            Brand::razer(),
            "Razer Device",
            "",
            "No Razer wireless devices found.",
            false,
        )];
    }

    let mut out = Vec::new();
    // Opened and read outside the shared HID lock; see `hid::infos`.
    {
        for (path, pid, product, transport) in &devices {
            let Ok(dev) = hid::open(path) else {
                continue;
            };

            // 1. Razer's headset protocol, for the BlackShark ids and any other headset by name.
            if *pid == RAZER_PID_DONGLE
                || *pid == RAZER_PID_WIRED
                || crate::devices::DeviceKind::from_name(product) == crate::devices::DeviceKind::Headset
            {
                if let Some(ok) = try_open(&dev, *pid, product) {
                    if !out.iter().any(|d: &DeviceReading| d.product == ok.product) {
                        out.push(ok);
                        continue;
                    }
                }
            }

            // 2. Try OpenRazer generic battery protocol
            if let Some((percent, charging)) = query_openrazer_battery(&dev) {
                let name = if product.is_empty() || product == "Razer Device" {
                    "Razer Wireless Device".to_string()
                } else {
                    product.clone()
                };
                if !out.iter().any(|d: &DeviceReading| d.product == name) {
                    let kind = crate::devices::DeviceKind::from_name(&name);
                    let mut reading = DeviceReading::ok(
                        Brand::classify("Razer", &name),
                        name,
                        transport.clone(),
                        percent,
                        charging,
                    )
                    .ranked(crate::devices::RANK_VENDOR)
                    .measured_on(RAZER_VID, *pid)
                    .of_kind(kind);
                    let may_configure =
                        kind == crate::devices::DeviceKind::Mouse || kind == crate::devices::DeviceKind::Device;
                    if may_configure && crate::devices::experimental() {
                        reading.mouse_config = super::razer_config::mouse_config(&dev, *pid);
                    }
                    out.push(reading);
                }
            }
        }
    }

    if out.is_empty() {
        // The dongle stays enumerated while the headset is off. Name it as the
        // headset it serves and carry its ids, or it shows up as a second card
        // beside the one the headset left when it answered.
        let (pid, product) = devices
            .first()
            .map(|(_, pid, p, _)| (*pid, p.as_str()))
            .unwrap_or((0, "Razer Device"));
        let headset = pid == RAZER_PID_DONGLE
            || pid == RAZER_PID_WIRED
            || product.to_ascii_lowercase().contains("blackshark");
        let mut reading = DeviceReading::failed(
            Brand::razer(),
            if headset { PRODUCT_NAME } else { product },
            "2.4 GHz",
            "Dongle found but device did not respond.",
            true,
        )
        .measured_on(RAZER_VID, pid);
        if headset {
            reading = reading.of_kind(crate::devices::DeviceKind::Headset);
        }
        vec![reading]
    } else {
        out
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_panic_on_any_reply() {
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = parse_reply(&input, 0x80);
        }
    }

    use super::*;

    #[test]
    fn dongle_battery_query_matches_known_frame() {
        let report = build_query(CMD_BATTERY, true);
        assert_eq!(report[0], 0x02);
        assert_eq!(report[2], 0x60);
        assert_eq!(report[6], 0x04);
        assert_eq!(report[9], 0x80);
        assert_eq!(report[10], CMD_BATTERY);
        assert_eq!(report[CRC_INDEX], xor_checksum(&report));
        assert_eq!(report[CRC_INDEX], 0xC7);
    }

    #[test]
    fn wired_query_carries_no_class_or_checksum() {
        let report = build_query(CMD_BATTERY, false);
        assert_eq!(report[9], 0x00);
        assert_eq!(report[CRC_INDEX], 0x00);
    }

    fn reply(cmd: u8, ack: u8, value: u8) -> [u8; REPORT_LEN] {
        let mut buf = [0u8; REPORT_LEN];
        buf[0] = REPORT_ID;
        buf[10] = cmd;
        buf[11] = ack;
        buf[12] = 0x01;
        buf[13] = value;
        buf
    }

    #[test]
    fn parses_acked_reply() {
        assert_eq!(
            parse_reply(&reply(CMD_BATTERY, 0x01, 73), CMD_BATTERY),
            Some(73)
        );
    }

    #[test]
    fn rejects_wrong_command_missing_ack_and_short_frames() {
        assert_eq!(
            parse_reply(&reply(CMD_CHARGING, 0x01, 73), CMD_BATTERY),
            None
        );
        assert_eq!(
            parse_reply(&reply(CMD_BATTERY, 0x00, 73), CMD_BATTERY),
            None
        );
        assert_eq!(parse_reply(&[], CMD_BATTERY), None);
        assert_eq!(parse_reply(&[REPORT_ID, 0, 0], CMD_BATTERY), None);
    }

    #[test]
    fn accepts_a_leading_pad_byte_before_the_report_id() {
        let mut padded = vec![0x00];
        padded.extend_from_slice(&reply(CMD_BATTERY, 0x01, 42));
        assert_eq!(parse_reply(&padded, CMD_BATTERY), Some(42));
    }
}
