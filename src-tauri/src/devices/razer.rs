// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Razer BlackShark V2 HyperSpeed — vendor HID over the HyperSpeed dongle.

use super::hid::{self, RAZER_PID_DONGLE, RAZER_PID_WIRED, RAZER_VID};
use super::{quiet, Brand, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use super::target::Target;
use std::cmp::Reverse;
use std::collections::HashMap;
use std::ffi::CString;
use std::sync::{LazyLock, Mutex};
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

/// This reader's name in `quiet`.
const READER: &str = "razer";

/// Milliseconds to wait for one reply, given how long the headset has been off.
///
/// A dongle left plugged into a desktop is the normal case, and a headset that
/// is switched off answers none of these queries: at full timeouts that is
/// five seconds burned on every poll, which is most of what the refresh button
/// waits for. Once it is clearly off the same queries are asked briefly, except
/// on one poll in five, and a single answer puts the full budget back.
fn budget(full: u64, silent: bool) -> u64 {
    if silent {
        (full / 8).max(60)
    } else {
        full
    }
}

/// One round of questions, up to the level.
fn headset_level(dev: &HidDevice, dongle: bool, silent: bool) -> Option<u8> {
    let _ = query_byte(dev, CMD_LINK, dongle, budget(500, silent));

    let mut percent = query_byte(dev, CMD_BATTERY, dongle, budget(1200, silent));
    if percent.is_none() && dongle {
        percent = query_byte(dev, CMD_BATTERY, false, budget(800, silent));
    }
    percent
}

fn try_open(dev: &HidDevice, product_id: u16, product: &str) -> Option<DeviceReading> {
    // Other BlackShark dongles speak the same framing; the wired form is the fallback below.
    let dongle = product_id != RAZER_PID_WIRED;
    let name = if product_id == RAZER_PID_DONGLE || product_id == RAZER_PID_WIRED || product.is_empty() {
        PRODUCT_NAME
    } else {
        product
    };

    // Asked once, so that both rounds wait equally long. A spared headset is
    // asked too seldom for a brief question to save anything.
    let silent = !is_spared(product_id) && quiet::silent(&quiet::key(READER, RAZER_VID, product_id));
    // The wake frame goes out over the air, so only to a headset that needs it.
    let percent = headset_level(dev, dongle, silent).or_else(|| {
        let mut wake = [0u8; REPORT_LEN];
        wake[0] = RF_WAKE;
        let _ = write_report(dev, &wake);
        thread::sleep(Duration::from_millis(40));
        headset_level(dev, dongle, silent)
    })?;
    // It has just answered, so this is worth the full wait: a miss says "not charging".
    let charging = query_byte(dev, CMD_CHARGING, dongle, 800).unwrap_or(0) > 0;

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

/// Asks one collection of a headset and notes whether it answered. A silent
/// headset is still asked on every poll, only most of them are brief (see `budget`).
fn ask_headset(poll: &mut quiet::Poll, dev: &HidDevice, product_id: u16, product: &str) -> Option<DeviceReading> {
    let reading = try_open(dev, product_id, product);
    poll.note(RAZER_VID, product_id, reading.is_some());
    reading
}

/// How often a headset other than the BlackShark V2 HyperSpeed is asked. Some
/// drop their radio link, and restart, when asked every few seconds; that was
/// measured on a BlackShark V3 (openrazer/openrazer pull request 2794). None of
/// them has been tried here, so all of them are spared.
const HEADSET_GAP: Duration = Duration::from_secs(5 * 60);

/// Oldest level still shown, so that none outlives a sleep or an unplugged
/// receiver: two whole cycles at a poll interval of up to the gap.
const HEADSET_KEPT: Duration = Duration::from_secs(4 * HEADSET_GAP.as_secs());

fn is_spared(product_id: u16) -> bool {
    !matches!(product_id, RAZER_PID_DONGLE | RAZER_PID_WIRED)
}

/// When each spared headset was last asked, and the level it last gave. One lost
/// answer would otherwise leave a headset in use without a level for a whole
/// gap, long enough to be reported disconnected and to have the sound moved off
/// it, so the level is kept until a second question in a row goes unanswered.
/// The cost: a headset that was switched off is shown until then, about ten
/// minutes. Neither a refresh nor replugging clears this: the headset would be
/// asked just as often.
#[derive(Default)]
struct Spared(HashMap<u16, Rest>);

struct Rest {
    /// When the last question ended.
    asked: Instant,
    /// Start of the poll that asked it.
    polled: Instant,
    /// The last level, and when it was heard.
    last: Option<(Instant, DeviceReading)>,
    /// The last question got no answer.
    missed: bool,
}

impl Spared {
    /// Its kept level while the headset is to be left alone, `None` when it may be asked.
    fn resting(&self, product_id: u16, now: Instant) -> Option<Option<DeviceReading>> {
        let rest = self.0.get(&product_id)?;
        (now.saturating_duration_since(rest.asked) < HEADSET_GAP).then(|| self.kept(product_id, now))
    }

    fn kept(&self, product_id: u16, now: Instant) -> Option<DeviceReading> {
        let (heard, reading) = self.0.get(&product_id)?.last.as_ref()?;
        (now.saturating_duration_since(*heard) < HEADSET_KEPT).then(|| reading.clone())
    }

    /// What one collection said, until `asked`, in the poll that started at
    /// `polled`. The silent collections of one poll are one unanswered question.
    fn note(&mut self, product_id: u16, polled: Instant, asked: Instant, reading: Option<&DeviceReading>) {
        if !is_spared(product_id) {
            return;
        }
        let rest = self.0.entry(product_id).or_insert(Rest { asked, polled, last: None, missed: false });
        if let Some(reading) = reading {
            rest.last = Some((asked, reading.clone()));
            rest.missed = false;
        } else if rest.polled != polled {
            if rest.missed {
                rest.last = None;
            }
            rest.missed = true;
        }
        rest.asked = asked;
        rest.polled = polled;
    }
}

/// Adds the kept level of a headset. One card per name: of two, the one
/// measured later stays.
fn show_kept(out: &mut Vec<DeviceReading>, kept: Option<DeviceReading>) {
    let Some(kept) = kept else {
        return;
    };
    match out.iter_mut().find(|d| d.product == kept.product) {
        Some(card) if card.updated_at_ms < kept.updated_at_ms => *card = kept,
        Some(_) => {}
        None => out.push(kept),
    }
}

static SPARED: LazyLock<Mutex<Spared>> = LazyLock::new(Mutex::default);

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

/// Transaction ID the firmware of each product answers a battery query on, from
/// OpenRazer's `razer_attr_read_charge_level` (read from the source 2026-12-20);
/// `openrazer_settings_id` has the one for settings. A frame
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

/// A headset speaks its own protocol and is never asked OpenRazer's, whatever
/// the experimental switch says.
pub(super) fn openrazer_target_id(t: &Target, experimental: bool) -> Option<u8> {
    if is_headset(t) {
        None
    } else {
        openrazer_id(t.product_id, experimental)
    }
}

/// Transaction ID for DPI and report rate, given the one for the battery.
/// OpenRazer uses the same for both, except on the Lancehead Wireless.
/// Left as they are, and refused by the mouse if OpenRazer is right: setting
/// the rate of 0x0044/0x0045 (0x3F there), reading that of 0x0086/0x0088 (0xFF).
pub(super) fn openrazer_settings_id(product_id: u16, battery_id: u8) -> u8 {
    if matches!(product_id, 0x006F | 0x0070) {
        0x3F
    } else {
        battery_id
    }
}

const STATUS_BUSY: u8 = 0x01;
const STATUS_OK: u8 = 0x02;

/// How long a model takes to fill its reply. OpenRazer waits 31 ms before the
/// first read on most receivers, 59.9 ms on some, and 400 ms on the Atheris and
/// Orochi V2.
pub(super) fn openrazer_wait(product_id: u16) -> Duration {
    if matches!(product_id, 0x0062 | 0x0094 | 0x0095 | 0x00E0) {
        Duration::from_millis(450)
    } else {
        Duration::from_millis(100)
    }
}

enum Reply {
    Done,
    /// Still working on it, but it is our frame and it carries a value.
    Busy,
    Wait,
    Failed,
}

fn judge(buf: &[u8; 91], n: usize, req: &[u8; 91]) -> Reply {
    let ours = n >= 11 && buf[2] == req[2] && buf[7] == req[7] && buf[8] == req[8];
    match buf[1] {
        STATUS_OK if ours => Reply::Done,
        STATUS_BUSY if ours && buf[10] != 0 => Reply::Busy,
        // Failure, timeout, not supported: the firmware answered our frame.
        0x03..=0x05 if ours => Reply::Failed,
        // New, busy, or somebody else's reply left over: not ready yet.
        _ => Reply::Wait,
    }
}

/// Reads until the reply to our frame `req` is ready. A busy reply that carries a
/// value counts at the deadline when `accept_busy` (OpenRazer counts it as
/// success); nothing is sent again while waiting.
fn await_reply(
    mut read: impl FnMut() -> Option<([u8; 91], usize)>,
    req: &[u8; 91],
    within: Duration,
    accept_busy: bool,
) -> Option<[u8; 91]> {
    let deadline = Instant::now() + within;
    loop {
        let (buf, n) = read()?;
        let mut busy = None;
        match judge(&buf, n, req) {
            Reply::Done => return Some(buf),
            Reply::Failed => return None,
            Reply::Busy => busy = Some(buf),
            Reply::Wait => {}
        }
        if Instant::now() >= deadline {
            return busy.filter(|_| accept_busy);
        }
        thread::sleep(Duration::from_millis(5));
    }
}

/// One OpenRazer command and its reply.
fn openrazer_query(dev: &HidDevice, tid: u8, cmd_id: u8, within: Duration, accept_busy: bool) -> Option<[u8; 91]> {
    let req = build_razer_frame(tid, 0x07, cmd_id, 0x02);
    if dev.send_feature_report(&req).is_err() && dev.write(&req).is_err() {
        return None;
    }
    openrazer_reply(dev, &req, within, accept_busy)
}

/// The reply to `req`, the frame this device was sent last.
pub(super) fn openrazer_reply(dev: &HidDevice, req: &[u8; 91], within: Duration, accept_busy: bool) -> Option<[u8; 91]> {
    let read = || {
        let mut buf = [0u8; 91];
        let n = dev.get_feature_report(&mut buf).ok()?;
        Some((buf, n))
    };
    await_reply(read, req, within, accept_busy)
}

fn query_openrazer_battery(dev: &HidDevice, tid: u8, within: Duration) -> Option<(u8, bool)> {
    let reply = openrazer_query(dev, tid, 0x80, within, true)?;
    // OpenRazer reports the level on a 0-255 scale, always.
    let pct = ((u32::from(reply[10]) * 100 + 127) / 255) as u8;
    if !(1..=100).contains(&pct) {
        return None;
    }
    let charging = openrazer_query(dev, tid, 0x84, within, false).is_some_and(|r| r[10] > 0);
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
                let tid = openrazer_target_id(&target, experimental);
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
    let mut poll = quiet::Poll::new(READER);
    // Decided once per poll: a headset has several collections.
    let mut resting = Vec::new();
    let polled = Instant::now();
    for (_, pid, _, _, headset, _) in &devices {
        if *headset && !resting.contains(pid) {
            let spared = SPARED.lock().unwrap_or_else(|e| e.into_inner());
            if spared.resting(*pid, polled).is_some() {
                resting.push(*pid);
            }
        }
    }
    // Opened and read outside the shared HID lock; see `hid::infos`.
    {
        for (path, pid, product, transport, headset, tid) in &devices {
            // 1. Razer's headset protocol, for the BlackShark ids and any other headset by name.
            if *headset {
                // Its other collections do not answer, and would have it woken for that.
                if resting.contains(pid) || poll.answered(RAZER_VID, *pid) {
                    continue;
                }
                let Some(dev) = poll.open(RAZER_VID, *pid, || hid::open(path)) else {
                    continue;
                };
                let answer = ask_headset(&mut poll, &dev, *pid, product);
                SPARED.lock().unwrap_or_else(|e| e.into_inner()).note(*pid, polled, Instant::now(), answer.as_ref());
                if let Some(ok) = answer {
                    if !out.iter().any(|d: &DeviceReading| d.product == ok.product) {
                        out.push(ok);
                    }
                }
                continue;
            }

            // 2. Try OpenRazer generic battery protocol, for a model it has an ID for
            let Some(tid) = *tid else {
                continue;
            };
            let answer = poll.ask(RAZER_VID, *pid, || hid::open(path), |dev| {
                query_openrazer_battery(&dev, tid, openrazer_wait(*pid)).map(|level| (dev, level))
            });
            if let Some((dev, (percent, charging))) = answer {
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
                        reading.mouse_config = super::razer_config::mouse_config(&dev, *pid, tid);
                    }
                    out.push(reading);
                }
            }
        }
    }

    // A headset not heard in this poll, resting or not, shows its kept level. Only
    // now, so that every answer of the poll is in.
    for (_, pid, _, _, headset, _) in &devices {
        if *headset && !poll.answered(RAZER_VID, *pid) {
            let kept = SPARED.lock().unwrap_or_else(|e| e.into_inner()).kept(*pid, polled);
            show_kept(&mut out, kept);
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
    fn an_untried_headset_is_left_alone_for_five_minutes() {
        let v3 = 0x057A;
        let start = Instant::now();
        let mut spared = Spared::default();
        assert!(spared.resting(v3, start).is_none(), "never asked");
        let level = DeviceReading::ok(Brand::razer(), "Razer BlackShark V3", "2.4 GHz", 70, false);
        spared.note(v3, start, start, Some(&level));
        let last = spared.resting(v3, start + Duration::from_secs(299)).expect("resting");
        assert_eq!(last.and_then(|r| r.percent), Some(70), "its card keeps the last level");
        assert!(spared.resting(v3, start + HEADSET_GAP).is_none(), "due again");

        let mut silent = Spared::default();
        silent.note(v3, start, start, None);
        assert!(matches!(silent.resting(v3, start), Some(None)), "a silent one rests too");
    }

    fn level(percent: u8, at_ms: u64) -> DeviceReading {
        DeviceReading::ok(Brand::razer(), "Razer BlackShark V3", "2.4 GHz", percent, false).measured_at(at_ms)
    }

    fn shown(reading: Option<DeviceReading>) -> Option<(u8, u64)> {
        reading.and_then(|r| Some((r.percent?, r.updated_at_ms)))
    }

    /// The card of the spared headset at `now`, `None` when it may be asked.
    fn card(spared: &Spared, now: Instant) -> Option<Option<(u8, u64)>> {
        spared.resting(0x057A, now).map(shown)
    }

    /// A spared headset that answered at `start`.
    fn heard(start: Instant) -> Spared {
        let mut spared = Spared::default();
        spared.note(0x057A, start, start, Some(&level(70, 1000)));
        spared
    }

    #[test]
    fn at_any_interval_up_to_the_gap_one_loss_leaves_no_poll_without_a_level() {
        for interval in [5, 60, 200, 299, 300] {
            let start = Instant::now();
            let mut spared = heard(start);
            let mut questions = 0;
            for poll in 1.. {
                let now = start + Duration::from_secs(poll * interval);
                let card = card(&spared, now).unwrap_or_else(|| {
                    questions += 1;
                    let answer = (questions > 1).then(|| level(55, 2000));
                    spared.note(0x057A, now, now, answer.as_ref());
                    shown(spared.kept(0x057A, now))
                });
                assert!(card.is_some(), "poll {poll} at {interval} s");
                if questions == 2 {
                    break;
                }
            }
        }
    }

    #[test]
    fn after_a_long_pause_the_first_unanswered_question_shows_nothing() {
        let start = Instant::now();
        let mut spared = heard(start);
        let morning = start + Duration::from_secs(8 * 60 * 60);
        spared.note(0x057A, morning, morning, None);
        assert_eq!(card(&spared, morning), Some(None));
    }

    #[test]
    fn a_headset_that_cannot_be_opened_loses_its_card_at_the_cap() {
        let start = Instant::now();
        let spared = heard(start);
        let cap = Duration::from_secs(20 * 60);
        assert_eq!(shown(spared.kept(0x057A, start + cap - Duration::from_secs(1))), Some((70, 1000)));
        assert_eq!(shown(spared.kept(0x057A, start + cap)), None);
    }

    #[test]
    fn two_lost_answers_in_a_row_clear_the_level() {
        let start = Instant::now();
        let mut spared = heard(start);
        spared.note(0x057A, start + HEADSET_GAP, start + HEADSET_GAP, None);
        spared.note(0x057A, start + HEADSET_GAP * 2, start + HEADSET_GAP * 2, None);
        assert_eq!(card(&spared, start + HEADSET_GAP * 2), Some(None));
    }

    #[test]
    fn an_answer_starts_the_count_again() {
        let start = Instant::now();
        let mut spared = heard(start);
        spared.note(0x057A, start + HEADSET_GAP, start + HEADSET_GAP, None);
        spared.note(0x057A, start + HEADSET_GAP * 2, start + HEADSET_GAP * 2, Some(&level(55, 2000)));
        spared.note(0x057A, start + HEADSET_GAP * 3, start + HEADSET_GAP * 3, None);
        assert_eq!(card(&spared, start + HEADSET_GAP * 3), Some(Some((55, 2000))));
    }

    #[test]
    fn the_silent_collections_of_one_poll_are_one_lost_answer() {
        let start = Instant::now();
        let mut spared = heard(start);
        spared.note(0x057A, start + HEADSET_GAP, start + HEADSET_GAP, None);
        spared.note(0x057A, start + HEADSET_GAP, start + HEADSET_GAP, None);
        assert_eq!(card(&spared, start + HEADSET_GAP), Some(Some((70, 1000))));
    }

    #[test]
    fn a_kept_level_is_shown_once_and_not_beside_a_fresh_card() {
        let mut out = Vec::new();
        show_kept(&mut out, Some(level(70, 1000)));
        show_kept(&mut out, Some(level(70, 1000)));
        assert_eq!(out.len(), 1);
        let mut out = vec![level(55, 2000)];
        show_kept(&mut out, Some(level(70, 1000)));
        show_kept(&mut out, None);
        assert_eq!(out.into_iter().map(|r| shown(Some(r))).collect::<Vec<_>>(), [Some((55, 2000))]);
    }

    #[test]
    fn of_two_kept_levels_of_one_name_the_newer_is_the_card() {
        for order in [[(70, 1000), (55, 2000)], [(55, 2000), (70, 1000)]] {
            let mut out = Vec::new();
            for (percent, at_ms) in order {
                show_kept(&mut out, Some(level(percent, at_ms)));
            }
            assert_eq!(out.into_iter().map(|r| shown(Some(r))).collect::<Vec<_>>(), [Some((55, 2000))]);
        }
    }

    #[test]
    fn the_gap_runs_from_the_end_of_the_question() {
        let start = Instant::now();
        let end = start + Duration::from_secs(10);
        let mut spared = Spared::default();
        spared.note(0x057A, start, end, None);
        assert_eq!(card(&spared, end + HEADSET_GAP - Duration::from_secs(1)), Some(None));
        assert_eq!(card(&spared, end + HEADSET_GAP), None);
    }

    #[test]
    fn a_headset_never_heard_shows_nothing() {
        let start = Instant::now();
        let mut spared = Spared::default();
        spared.note(0x057A, start, start, None);
        spared.note(0x057A, start + HEADSET_GAP, start + HEADSET_GAP, None);
        assert_eq!(card(&spared, start + HEADSET_GAP), Some(None));
    }

    #[test]
    fn the_tested_headset_is_asked_on_every_poll() {
        let mut spared = Spared::default();
        for product_id in [RAZER_PID_DONGLE, RAZER_PID_WIRED] {
            spared.note(product_id, Instant::now(), Instant::now(), None);
            assert!(spared.resting(product_id, Instant::now()).is_none());
        }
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

    /// Echoes the query a frame asks, with `value`, as a headset that is on.
    fn answer_battery(frame: &[u8], value: u8) -> Option<Vec<u8>> {
        (frame[0] == REPORT_ID).then(|| reply(frame[10], 0x01, value).to_vec())
    }

    #[test]
    fn a_headset_that_answers_is_not_woken() {
        let (dev, sent) = HidDevice::fake(|f| answer_battery(f, 80));
        assert_eq!(try_open(&dev, RAZER_PID_DONGLE, "").and_then(|r| r.percent), Some(80));
        assert!(sent.lock().unwrap().iter().all(|f| f[0] != RF_WAKE));
    }

    /// One poll of a headset's only collection.
    fn poll(dev: &HidDevice) -> Option<u8> {
        ask_headset(&mut quiet::Poll::new(READER), dev, RAZER_PID_DONGLE, "").and_then(|r| r.percent)
    }

    #[test]
    fn three_silent_polls_shorten_the_wait_for_a_headset_and_one_answer_restores_it() {
        let wait = || budget(1200, quiet::silent(&quiet::key(READER, RAZER_VID, RAZER_PID_DONGLE)));
        for _ in 0..3 {
            assert_eq!(wait(), 1200);
            assert_eq!(poll(&HidDevice::refusing()), None);
        }
        assert_eq!(wait(), 150);

        // Still asked on every poll, and woken between two rounds of queries.
        let (off, sent) = HidDevice::fake(|_| None);
        let started = Instant::now();
        assert_eq!(poll(&off), None);
        assert!(started.elapsed() < Duration::from_millis(2500), "less than the one full round it was");
        let asked: Vec<(u8, u8)> = sent.lock().unwrap().iter().map(|f| (f[0], f[10])).collect();
        let round = [(REPORT_ID, CMD_LINK), (REPORT_ID, CMD_BATTERY), (REPORT_ID, CMD_BATTERY)];
        assert_eq!(asked, [&round[..], &[(RF_WAKE, 0)], &round[..]].concat());

        assert_eq!(poll(&HidDevice::fake(|f| answer_battery(f, 80)).0), Some(80));
        assert_eq!(wait(), 1200);
    }

    #[test]
    fn a_headset_that_is_back_gets_the_full_wait_for_its_charging_state() {
        for _ in 0..3 { poll(&HidDevice::refusing()); }
        let (dev, _) = HidDevice::fake(|f| answer_battery(f, 80).filter(|_| f[10] != CMD_CHARGING));
        let started = Instant::now();
        assert_eq!(poll(&dev), Some(80));
        assert!(started.elapsed() >= Duration::from_millis(800));
    }

    #[test]
    fn a_headset_that_slept_answers_after_the_wake_frame() {
        for _ in 0..3 { poll(&HidDevice::refusing()); }
        let mut awake = false;
        let (dev, _) = HidDevice::fake(move |f| {
            awake |= f[0] == RF_WAKE;
            if awake { answer_battery(f, 55) } else { None }
        });
        assert_eq!(poll(&dev), Some(55));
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

    #[test]
    fn the_lancehead_wireless_takes_settings_on_another_id_than_its_battery() {
        // (product, battery, settings)
        for (pid, battery, settings) in
            [(0x006F, 0x1F, 0x3F), (0x0070, 0x1F, 0x3F), (0x005A, 0x3F, 0x3F), (0x00C1, 0x1F, 0x1F), (0x007B, 0xFF, 0xFF)]
        {
            assert_eq!(openrazer_id(pid, true), Some(battery), "{pid:#06x} battery");
            assert_eq!(openrazer_settings_id(pid, battery), settings, "{pid:#06x} settings");
        }
    }
}

#[cfg(test)]
mod reply_tests {
    use super::*;

    const TID: u8 = 0x3F;

    fn reply(status: u8, tid: u8, cmd: u8, value: u8) -> ([u8; 91], usize) {
        let mut buf = [0u8; 91];
        buf[1] = status;
        buf[2] = tid;
        buf[7] = 0x07;
        buf[8] = cmd;
        buf[10] = value;
        (buf, 91)
    }

    /// Plays `script` one reply per read, then ends with read errors.
    fn scripted(script: Vec<([u8; 91], usize)>) -> impl FnMut() -> Option<([u8; 91], usize)> {
        let mut script = script.into_iter();
        move || script.next()
    }

    const SHORT: Duration = Duration::from_millis(20);

    /// The frame the replies here answer: the battery level.
    fn asked() -> [u8; 91] {
        build_razer_frame(TID, 0x07, 0x80, 0x02)
    }

    #[test]
    fn an_ok_reply_is_taken_at_once() {
        let started = Instant::now();
        let got = await_reply(scripted(vec![reply(0x02, TID, 0x80, 200)]), &asked(), Duration::from_secs(5), true);
        assert_eq!(got.map(|b| b[10]), Some(200));
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn busy_then_ok_is_read_when_the_mouse_gets_to_it() {
        let script = vec![reply(0x01, TID, 0x80, 0), reply(0x00, TID, 0x80, 0), reply(0x02, TID, 0x80, 128)];
        let got = await_reply(scripted(script), &asked(), Duration::from_secs(5), true);
        assert_eq!(got.map(|b| b[10]), Some(128));
    }

    #[test]
    fn another_transaction_id_is_never_accepted() {
        let stale = || reply(0x02, 0x1F, 0x80, 200);
        assert!(await_reply(move || Some(stale()), &asked(), SHORT, true).is_none());
        let wrong_cmd = || reply(0x02, TID, 0x84, 200);
        assert!(await_reply(move || Some(wrong_cmd()), &asked(), SHORT, true).is_none());
        let wrong_class = || {
            let (mut buf, n) = reply(0x02, TID, 0x80, 200);
            buf[7] = 0x04;
            (buf, n)
        };
        assert!(await_reply(move || Some(wrong_class()), &asked(), SHORT, true).is_none());
        // A stale reply does not stop the wait: the real one comes behind it.
        let script = vec![reply(0x02, 0x1F, 0x80, 7), reply(0x02, TID, 0x80, 128)];
        assert_eq!(await_reply(scripted(script), &asked(), Duration::from_secs(5), true).map(|b| b[10]), Some(128));
    }

    #[test]
    fn a_failure_status_of_our_own_frame_ends_the_wait_at_once() {
        for status in [0x03, 0x04, 0x05] {
            let started = Instant::now();
            // A later OK reply is never reached.
            let script = vec![reply(status, TID, 0x80, 0), reply(0x02, TID, 0x80, 128)];
            assert!(await_reply(scripted(script), &asked(), Duration::from_secs(5), true).is_none());
            assert!(started.elapsed() < Duration::from_millis(500));
        }
    }

    #[test]
    fn a_mouse_that_is_never_ready_ends_at_the_deadline() {
        let started = Instant::now();
        assert!(await_reply(|| Some(reply(0x00, TID, 0x80, 0)), &asked(), SHORT, true).is_none());
        assert!(started.elapsed() >= SHORT);
        assert!(started.elapsed() < Duration::from_millis(500));
    }

    #[test]
    fn busy_with_a_level_at_the_deadline_counts_for_the_level_only() {
        let busy = || Some(reply(0x01, TID, 0x80, 128));
        assert_eq!(await_reply(busy, &asked(), SHORT, true).map(|b| b[10]), Some(128));
        assert!(await_reply(busy, &asked(), SHORT, false).is_none(), "charging: busy is not an answer");
        let empty = || Some(reply(0x01, TID, 0x80, 0));
        assert!(await_reply(empty, &asked(), SHORT, true).is_none(), "busy with no value");
    }

    #[test]
    fn the_battery_query_sends_one_frame_and_reads_the_answer() {
        let (dev, sent) = HidDevice::fake(move |frame| {
            let mut r = vec![0u8; 91];
            r[1] = 0x02;
            r[2] = frame[2];
            r[7] = frame[7];
            r[8] = frame[8];
            r[10] = if frame[8] == 0x80 { 255 } else { 0 };
            Some(r)
        });
        assert_eq!(query_openrazer_battery(&dev, TID, SHORT), Some((100, false)));
        assert_eq!(sent.lock().unwrap().len(), 2, "one frame for the level, one for charging");
    }

    #[test]
    fn slow_models_get_a_longer_wait() {
        assert_eq!(openrazer_wait(0x0094), Duration::from_millis(450));
        assert_eq!(openrazer_wait(0x007D), Duration::from_millis(100));
    }

    #[test]
    fn a_headset_never_gets_an_openrazer_id() {
        let t = |pid, product| Target { vendor_id: RAZER_VID, product_id: pid, interface: 0, usage_page: 0xFF00, usage: 1, product };
        assert_eq!(openrazer_target_id(&t(0x0565, "Razer BlackShark V2 HS"), true), None);
        assert_eq!(openrazer_target_id(&t(0x0F1F, "Razer Kraken V3"), true), None, "headset by name");
        assert_eq!(openrazer_target_id(&t(0x0F1F, "Razer Chroma ARGB"), true), Some(0x1F));
        assert_eq!(openrazer_target_id(&t(0x0F1F, "Razer Chroma ARGB"), false), None);
    }
}
