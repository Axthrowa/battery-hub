// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Razer BlackShark V2 HyperSpeed — vendor HID over the HyperSpeed dongle.

use super::hid::{self, RAZER_PID_DONGLE, RAZER_PID_WIRED, RAZER_VID};
use super::{Brand, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use super::target::Target;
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

fn build_razer_frame(tid: u8, cmd_class: u8, cmd_id: u8, data_len: u8) -> [u8; 91] {
    let mut buf = [0u8; 91];
    buf[0] = 0x00; // Report ID
    buf[1] = 0x00; // Status
    buf[2] = tid;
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

/// Transaction ID the firmware of each product answers to, from OpenRazer's
/// `razer_attr_read_charge_level` (read from the source 2026-12-20). A frame
/// with another ID is not answered, or is taken for something else, so a model
/// not listed here is only asked when the experimental switch is on, with the
/// ID most models use.
pub(super) fn openrazer_id(product_id: u16, experimental: bool) -> Option<u8> {
    const TID_3F: &[u16] = &[0x0059, 0x005A, 0x0072, 0x0073, 0x007C, 0x007D, 0x025A];
    const TID_FF: &[u16] = &[
        0x001F, 0x0024, 0x0025, 0x0032, 0x003E, 0x003F, 0x0044, 0x0045, 0x007A, 0x007B, 0x0083,
    ];
    const TID_9F: &[u16] = &[0x025C, 0x0271, 0x02BA, 0x0290, 0x0296, 0x02D5, 0x02D2];
    const TID_1F: &[u16] = &[
        0x008F, 0x0090, 0x0088, 0x0086, 0x006F, 0x0070, 0x0062, 0x0094, 0x0095, 0x00E0, 0x0077, 0x0080,
        0x009C, 0x00A6, 0x00A5, 0x009E, 0x009F, 0x00DB, 0x00DA, 0x00B0, 0x00AF, 0x00B7, 0x00B6, 0x00C3,
        0x00C2, 0x00C4, 0x00C5, 0x00B3, 0x00AA, 0x00AB, 0x00CB, 0x00CC, 0x00CD, 0x00D6, 0x00D7, 0x009A,
        0x00A7, 0x00A8, 0x00B4, 0x00B8, 0x00B9, 0x00D4, 0x00D3, 0x00BE, 0x00BF, 0x00E5, 0x00E6, 0x00C0,
        0x00C1, 0x00DE, 0x00DF, 0x00C8, 0x00C7, 0x00D0, 0x00D1, 0x0258, 0x02B9, 0x02CD, 0x0292, 0x0298,
        0x02D7, 0x02D4,
    ];
    if TID_3F.contains(&product_id) {
        Some(0x3F)
    } else if TID_FF.contains(&product_id) {
        Some(0xFF)
    } else if TID_9F.contains(&product_id) {
        Some(0x9F)
    } else if TID_1F.contains(&product_id) || experimental {
        Some(0x1F)
    } else {
        None
    }
}

/// Razer's own headset protocol is for the BlackShark ids and for any other
/// Razer product whose name says it is a headset.
pub(super) fn is_headset(t: &Target) -> bool {
    t.vendor_id == RAZER_VID
        && (t.product_id == RAZER_PID_DONGLE
            || t.product_id == RAZER_PID_WIRED
            || crate::devices::DeviceKind::from_name(t.product) == crate::devices::DeviceKind::Headset)
}

const STATUS_BUSY: u8 = 0x01;
const STATUS_OK: u8 = 0x02;

/// One OpenRazer command and its reply. A mouse that is still busy with an
/// earlier request says so in the status byte, and is asked again; only an
/// answer with our transaction ID and command counts.
fn openrazer_query(dev: &HidDevice, tid: u8, cmd_id: u8) -> Option<[u8; 91]> {
    let req = build_razer_frame(tid, 0x07, cmd_id, 0x02);
    if dev.send_feature_report(&req).is_err() && dev.write(&req).is_err() {
        return None;
    }
    for _ in 0..6 {
        thread::sleep(Duration::from_millis(4));
        let mut buf = [0u8; 91];
        let n = dev.get_feature_report(&mut buf).ok()?;
        match buf[1] {
            STATUS_BUSY => continue,
            STATUS_OK if n >= 11 && buf[2] == tid && buf[7] == 0x07 && buf[8] == cmd_id => return Some(buf),
            _ => return None,
        }
    }
    None
}

fn query_openrazer_battery(dev: &HidDevice, tid: u8) -> Option<(u8, bool)> {
    let reply = openrazer_query(dev, tid, 0x80)?;
    // OpenRazer reports the level on a 0-255 scale, always.
    let pct = ((u32::from(reply[10]) * 100 + 127) / 255) as u8;
    if !(1..=100).contains(&pct) {
        return None;
    }
    let charging = openrazer_query(dev, tid, 0x84).is_some_and(|r| r[10] > 0);
    Some((pct, charging))
}

/// Cheap presence probe: enumerates our VID/PIDs without talking to the headset.
pub fn dongle_present() -> bool {
    hid::with_api(|api| api.device_list().any(|d| d.vendor_id() == RAZER_VID)).unwrap_or(false)
}

pub fn read_all() -> Vec<DeviceReading> {
    let experimental = crate::devices::experimental();
    // (path, product id, name, link, headset protocol, OpenRazer transaction id)
    let devices: Vec<(CString, u16, String, String, bool, Option<u8>)> = match hid::with_api(|api| {
        let mut list: Vec<_> = api
            .device_list()
            .filter(|d| d.vendor_id() == RAZER_VID)
            .filter_map(|d| {
                let target = Target::from(d);
                let headset = is_headset(&target);
                let tid = openrazer_id(d.product_id(), experimental);
                // Nothing is written to a Razer device neither protocol knows.
                if !headset && tid.is_none() {
                    return None;
                }
                let prod = d
                    .product_string()
                    .unwrap_or("Razer Device")
                    .trim()
                    .to_string();
                let transport = hid::transport_label(d).to_string();
                Some((
                    device_score(d),
                    d.path().to_owned(),
                    d.product_id(),
                    prod,
                    transport,
                    headset,
                    tid,
                ))
            })
            .collect();
        list.sort_by_key(|(score, ..)| Reverse(*score));
        list.into_iter()
            .map(|(_, path, pid, prod, transport, headset, tid)| (path, pid, prod, transport, headset, tid))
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
        for (path, pid, product, transport, headset, tid) in &devices {
            let Ok(dev) = hid::open(path) else {
                continue;
            };

            // 1. Razer's headset protocol, for the BlackShark ids and any other headset by name.
            if *headset {
                if let Some(ok) = try_open(&dev, *pid, product) {
                    if !out.iter().any(|d: &DeviceReading| d.product == ok.product) {
                        out.push(ok);
                        continue;
                    }
                }
            }

            // 2. Try OpenRazer generic battery protocol, for a model it has an ID for
            let Some(tid) = *tid else {
                continue;
            };
            if let Some((percent, charging)) = query_openrazer_battery(&dev, tid) {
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
                    if may_configure && experimental {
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
            .map(|(_, pid, p, ..)| (*pid, p.as_str()))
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

#[cfg(test)]
mod transaction_tests {
    use super::*;

    #[test]
    fn each_razer_model_gets_its_own_transaction_id() {
        assert_eq!(openrazer_id(0x007D, false), Some(0x3F));
        assert_eq!(openrazer_id(0x00C1, false), Some(0x1F));
        assert_eq!(openrazer_id(0x007B, false), Some(0xFF));
        assert_eq!(openrazer_id(0x0271, false), Some(0x9F));
        assert_eq!(openrazer_id(0x0F1F, false), None);
        assert_eq!(openrazer_id(0x0F1F, true), Some(0x1F), "unlisted models only when experimental is on");
    }
}
