// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Wireless headsets of brands with one or two models each: Sony INZONE,
//! Audeze Maxwell, Lenovo, MCHOSE and Poly (Plantronics). Battery queries
//! only; see `known` for the engine.

use super::known::{self, flush, no_decode, receive, send, Model, Outcome};
use super::{DeviceKind, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use std::sync::atomic::{AtomicU16, Ordering};
use std::time::Duration;

const POLL_ATTEMPTS: usize = 8;

// ---------------------------------------------------------------------------
// Sony INZONE H5: Sony's vendor HCI events over report 02
// ---------------------------------------------------------------------------

const SONY_REPORT: u8 = 0x02;
const SONY_KEY: [u8; 2] = [0x96, 0xC3];
/// From the PC (1) to the headset behind the dongle (4).
const SONY_PC_TO_HEADSET: u8 = 0x41;
const SONY_BATTERY: u8 = 0x04;
const SONY_GET: u8 = 0x01;
const SONY_RETURN: u8 = 0x10;
const SONY_NOTIFY_ACTIVE: u8 = 0xA0;

static SONY_TRANSACTION: AtomicU16 = AtomicU16::new(2);

/// `02 <len> 01 00 FC <param len> 96 C3 <addr> <event> <type> <tid> <sum>`:
/// an HCI vendor command (opcode FC00); the sum covers the bytes from the
/// key to the transaction ID.
fn sony_get(event: u8, tid: u16) -> Vec<u8> {
    let [tid_lo, tid_hi] = tid.to_le_bytes();
    let mut frame = vec![SONY_REPORT, 12, 0x01, 0x00, 0xFC, 8, SONY_KEY[0], SONY_KEY[1], SONY_PC_TO_HEADSET, event, SONY_GET, tid_lo, tid_hi];
    let sum = frame.iter().skip(6).fold(0u8, |a, &b| a.wrapping_add(b));
    frame.push(sum);
    frame
}

/// The payload of a Sony vendor event answering `event` / `tid`, checksum
/// verified.
fn sony_reply(frame: &[u8], event: u8, tid: u16) -> Option<&[u8]> {
    let [SONY_REPORT, length, 0x04, 0xFF, _, 0x00, key_hi, key_lo, kind, at, op, tid_lo, tid_hi, ..] = *frame else {
        return None;
    };
    let length = usize::from(length);
    if !(12..=62).contains(&length) || [key_hi, key_lo] != SONY_KEY || kind >> 4 != 0x1 {
        return None;
    }
    let sum = frame.get(5..=length)?.iter().fold(0u8, |a, &b| a.wrapping_add(b));
    if frame.get(length + 1) != Some(&sum) {
        return None;
    }
    let answers = at == event && u16::from_le_bytes([tid_lo, tid_hi]) == tid && matches!(op, SONY_RETURN | SONY_NOTIFY_ACTIVE);
    if answers { frame.get(13..=length) } else { None }
}

/// Battery payload: charger flag, percent (FF = headset off).
fn decode_sony_battery(payload: &[u8]) -> Option<Outcome> {
    let (charger, percent) = (*payload.first()?, *payload.get(1)?);
    match percent {
        0xFF => Some(Outcome::Offline),
        0..=100 => Some(Outcome::Level { percent, charging: charger != 0 }),
        _ => None,
    }
}

fn inzone_h5(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    let tid = SONY_TRANSACTION.fetch_add(1, Ordering::Relaxed).max(2);
    flush(dev);
    send(dev, &sony_get(SONY_BATTERY, tid), 64)?;
    for _ in 0..POLL_ATTEMPTS {
        let frame = receive(dev, 64)?;
        if let Some(payload) = sony_reply(&frame, SONY_BATTERY, tid) {
            return decode_sony_battery(payload);
        }
    }
    None
}

/// INZONE Buds are not asked: the dongle pushes a battery report (type 12,
/// subtype 04) on its own, with the buds' levels at 14 (right) and 16 (left).
fn decode_inzone_buds(frame: &[u8]) -> Option<Outcome> {
    let ([_, 0x12, 0x04, ..], Some(&right), Some(&left)) = (frame, frame.get(14), frame.get(16)) else {
        return None;
    };
    let level = right.min(left);
    (level <= 100).then_some(Outcome::Level { percent: level, charging: false })
}

/// Listen briefly; a poll that misses the push simply has no reading.
fn hear_buds(dev: &HidDevice) -> Outcome {
    for _ in 0..4 {
        let Some(frame) = receive(dev, 64) else {
            break;
        };
        if let Some(outcome) = decode_inzone_buds(&frame) {
            return outcome;
        }
    }
    Outcome::Unheard
}

fn inzone_buds(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    Some(hear_buds(dev))
}

// ---------------------------------------------------------------------------
// Audeze Maxwell / Maxwell 2
// ---------------------------------------------------------------------------

const AUDEZE_LEN: usize = 62;
const AUDEZE_REPLY_REPORT: u8 = 0x07;

/// The status sequence Audeze HQ sends (14 setup requests, then 6 status
/// requests whose first answer holds the battery). The headset answers
/// consistently only to the whole sequence, paced at about 60 ms.
const AUDEZE_SEQUENCE: [&[u8]; 20] = [
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x20],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x25],
    &[0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0x07, 0x1C],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x28],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x83, 0x2C, 0x01],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x83, 0x2C, 0x07],
    &[0x06, 0x07, 0x00, 0x05, 0x5A, 0x03, 0x00, 0x07, 0x1C],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x2D],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x2C],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x83, 0x2C, 0x0B],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x24],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x2F],
    &[0x06, 0x07, 0x80, 0x05, 0x5A, 0x03, 0x00, 0xD6, 0x0C],
    // Status: the answer to this first one carries the battery.
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x22],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x83, 0x2C, 0x0B],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x24],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x01, 0x09, 0x2C],
    &[0x06, 0x08, 0x80, 0x05, 0x5A, 0x04, 0x00, 0x83, 0x2C, 0x07],
];
const AUDEZE_BATTERY_STEP: usize = 14;

/// The battery is the byte after `D6 0C 00 00`; an empty answer means the
/// headset is not linked.
fn decode_audeze(reply: &[u8]) -> Option<Outcome> {
    if reply.first().is_none_or(|&b| b == 0) {
        return Some(Outcome::Offline);
    }
    let at = reply.windows(4).position(|w| w == [0xD6, 0x0C, 0x00, 0x00])?;
    let percent = *reply.get(at + 4)?;
    (percent <= 100).then_some(Outcome::Level { percent, charging: false })
}

fn audeze_maxwell(dev: &HidDevice, info: &DeviceInfo) -> Option<Outcome> {
    // The answers are fetched with GET_REPORT, which hidapi's Windows
    // backend does not offer; a second handle on the same path does it.
    let input = input_report::Handle::open(info.path())?;
    let mut battery = None;
    for (step, request) in AUDEZE_SEQUENCE.iter().enumerate() {
        std::thread::sleep(Duration::from_millis(60));
        send(dev, request, AUDEZE_LEN)?;
        let reply = input.get(AUDEZE_REPLY_REPORT, AUDEZE_LEN)?;
        if step == AUDEZE_BATTERY_STEP {
            battery = Some(reply);
        }
    }
    decode_audeze(&battery?)
}

/// `HidD_GetInputReport` on a handle of our own.
#[cfg(windows)]
mod input_report {
    use std::ffi::{c_void, CStr};
    use windows::core::PCWSTR;
    use windows::Win32::Devices::HumanInterfaceDevice::HidD_GetInputReport;
    use windows::Win32::Foundation::{CloseHandle, GENERIC_READ, GENERIC_WRITE, HANDLE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, OPEN_EXISTING,
    };

    pub struct Handle(HANDLE);

    impl Handle {
        pub fn open(path: &CStr) -> Option<Self> {
            let wide: Vec<u16> = path.to_str().ok()?.encode_utf16().chain(std::iter::once(0)).collect();
            // SAFETY: `wide` is a NUL-terminated path that outlives the call.
            let handle = unsafe {
                CreateFileW(
                    PCWSTR(wide.as_ptr()),
                    (GENERIC_READ | GENERIC_WRITE).0,
                    FILE_SHARE_READ | FILE_SHARE_WRITE,
                    None,
                    OPEN_EXISTING,
                    FILE_FLAGS_AND_ATTRIBUTES(0),
                    None,
                )
            }
            .ok()?;
            Some(Self(handle))
        }

        /// Input report `id`, `len` bytes including the ID.
        pub fn get(&self, id: u8, len: usize) -> Option<Vec<u8>> {
            let mut buf = vec![0u8; len];
            if let Some(first) = buf.first_mut() {
                *first = id;
            }
            // SAFETY: the buffer is `len` bytes and lives across the call.
            let ok = unsafe { HidD_GetInputReport(self.0, buf.as_mut_ptr().cast::<c_void>(), len as u32) };
            ok.then_some(buf)
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            // SAFETY: the handle came from CreateFileW and is closed once.
            unsafe {
                let _ = CloseHandle(self.0);
            }
        }
    }
}

#[cfg(not(windows))]
mod input_report {
    pub struct Handle;
    impl Handle {
        pub fn open(_: &std::ffi::CStr) -> Option<Self> {
            None
        }
        pub fn get(&self, _: u8, _: usize) -> Option<Vec<u8>> {
            None
        }
    }
}

// ---------------------------------------------------------------------------
// Lenovo Wireless VoIP
// ---------------------------------------------------------------------------

const LENOVO_LEN: usize = 61;

/// Feature report `24 01` (status); the input report `27 01 <error>`
/// answers, with the level at 7. A non-zero error: the headset is off.
fn decode_lenovo(reply: &[u8]) -> Option<Outcome> {
    let [0x27, 0x01, error, _, _, _, _, percent, ..] = *reply else {
        return None;
    };
    if error != 0 {
        return Some(Outcome::Offline);
    }
    (percent <= 100).then_some(Outcome::Level { percent, charging: false })
}

fn lenovo_voip(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    let mut request = vec![0x24, 0x01];
    request.resize(LENOVO_LEN, 0);
    flush(dev);
    dev.send_feature_report(&request).ok()?;
    for _ in 0..POLL_ATTEMPTS {
        if let Some(outcome) = decode_lenovo(&receive(dev, LENOVO_LEN)?) {
            return Some(outcome);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// MCHOSE X9
// ---------------------------------------------------------------------------

/// `55 65 01` asks; `55 65 <level> 02` answers (heartbeats come between).
fn decode_mchose(reply: &[u8]) -> Option<Outcome> {
    let [0x55, 0x65, percent, 0x02, ..] = *reply else {
        return None;
    };
    (percent <= 100).then_some(Outcome::Level { percent, charging: false })
}

fn mchose_x9(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    flush(dev);
    send(dev, &[0x55, 0x65, 0x01], 64)?;
    for _ in 0..POLL_ATTEMPTS {
        if let Some(outcome) = decode_mchose(&receive(dev, 64)?) {
            return Some(outcome);
        }
    }
    None
}

// ---------------------------------------------------------------------------
// Poly Voyager 8200 UC on a BT600 dongle
// ---------------------------------------------------------------------------

const POLY_DONGLE: u8 = 0x00;
const POLY_TO_HEADSET: u8 = 0x20;
const POLY_FROM_HEADSET: u8 = 0x02;
const POLY_HELLO: u8 = 0x01;
const POLY_GET: u8 = 0x02;
const POLY_GET_REPLY: u8 = 0x03;
const POLY_HELLO_ACK: u8 = 0x08;
/// Poly's battery setting: group 0A, item 1A.
const POLY_BATTERY: (u8, u8) = (0x0A, 0x1A);
const POLY_HELLO_ITEM: (u8, u8) = (0x01, 0x02);

/// `07 01 01 10 <len> <addr> 00 00 <op> <group> <item>`.
fn poly_frame(op: u8, (group, item): (u8, u8), addr: u8) -> [u8; 11] {
    let len = if op == POLY_GET { 0x06 } else { 0x07 };
    [0x07, 0x01, 0x01, 0x10, len, addr, 0x00, 0x00, op, group, item]
}

fn poly_is_reply(frame: &[u8], op: u8, (group, item): (u8, u8), addr: u8) -> bool {
    matches!(*frame, [_, 0x01, 0x01, 0x10, _, at, _, _, kind, g, i, ..] if at == addr && kind == op && g == group && i == item)
}

/// Reports until the awaited one; `None` when the line goes quiet.
fn poly_await(dev: &HidDevice, op: u8, setting: (u8, u8), addr: u8) -> Option<Vec<u8>> {
    // The dongle streams a catalogue of settings after each hello.
    for _ in 0..16 {
        let frame = receive(dev, 64)?;
        if poly_is_reply(&frame, op, setting, addr) {
            return Some(frame);
        }
    }
    None
}

/// Battery value: level, number of levels (including 0), charging.
fn decode_poly_battery(frame: &[u8]) -> Option<Outcome> {
    let (level, count, charging) = (*frame.get(11)?, *frame.get(12)?, *frame.get(13)?);
    if count < 2 || level >= count {
        return None;
    }
    let percent = (u16::from(level) * 100 / u16::from(count - 1)) as u8;
    Some(Outcome::Level { percent, charging: charging != 0 })
}

/// The dongle answers nothing until sessions are open: an `06 01` report, a
/// hello to the dongle, then a hello to the headset. They are idempotent, so
/// they go before every read. A headset that does not answer its hello is off.
fn poly_bt600(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    flush(dev);
    send(dev, &[0x06, 0x01], 0)?;
    send(dev, &poly_frame(POLY_HELLO, POLY_HELLO_ITEM, POLY_DONGLE), 64)?;
    poly_await(dev, POLY_HELLO_ACK, POLY_HELLO_ITEM, POLY_DONGLE)?;
    send(dev, &poly_frame(POLY_HELLO, POLY_HELLO_ITEM, POLY_TO_HEADSET), 64)?;
    if poly_await(dev, POLY_HELLO_ACK, POLY_HELLO_ITEM, POLY_FROM_HEADSET).is_none() {
        return Some(Outcome::Offline);
    }
    send(dev, &poly_frame(POLY_GET, POLY_BATTERY, POLY_TO_HEADSET), 64)?;
    decode_poly_battery(&poly_await(dev, POLY_GET_REPLY, POLY_BATTERY, POLY_FROM_HEADSET)?)
}

// ---------------------------------------------------------------------------

#[allow(clippy::too_many_arguments)]
const fn headset(
    vendor_id: u16,
    product_ids: &'static [u16],
    name: &'static str,
    brand: &'static str,
    interface: Option<i32>,
    usage_page: Option<u16>,
    custom: fn(&HidDevice, &DeviceInfo) -> Option<Outcome>,
) -> Model {
    Model {
        vendor_id,
        product_ids,
        name,
        brand,
        kind: DeviceKind::Headset,
        interface,
        usage_page,
        exchanges: &[],
        decode: no_decode,
        custom: Some(custom),
    }
}

pub const MODELS: &[Model] = &[
    headset(0x054C, &[0x0EBF], "Sony INZONE H5", "sony", Some(0), Some(0xFF04), inzone_h5),
    headset(0x054C, &[0x0EC2], "Sony INZONE Buds", "sony", None, None, inzone_buds),
    headset(0x3329, &[0x4B19, 0x4B18], "Audeze Maxwell", "audeze", Some(0), Some(0xFF13), audeze_maxwell),
    headset(0x3329, &[0x4B29, 0x4B28], "Audeze Maxwell 2", "audeze", Some(5), Some(0xFF13), audeze_maxwell),
    headset(0x17EF, &[0xA07D], "Lenovo Wireless VoIP Headset", "lenovo", Some(3), Some(0xFF07), lenovo_voip),
    headset(0x3837, &[0x6045], "MCHOSE X9", "mchose", Some(0), Some(0xFF90), mchose_x9),
    headset(0x047F, &[0x02EE], "Poly Voyager 8200 UC", "poly", Some(3), Some(0xFFA2), poly_bt600),
];

pub fn read_all() -> Vec<DeviceReading> {
    known::read(MODELS)
}

#[cfg(test)]
mod tests {
    #[test]
    fn no_panic_on_any_reply() {
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = sony_reply(&input, input.first().copied().unwrap_or(0), 0x1234);
            let _ = decode_sony_battery(&input);
            let _ = decode_inzone_buds(&input);
            let _ = decode_audeze(&input);
            let _ = decode_lenovo(&input);
            let _ = decode_mchose(&input);
            let _ = poly_is_reply(&input, 1, (2, 3), 4);
            let _ = decode_poly_battery(&input);
        }
    }

    use super::*;
    use crate::devices::quiet;

    #[test]
    fn buds_that_sent_nothing_are_not_silent() {
        let key = quiet::key("known", 0x054C, 0x0EC2);
        for _ in 0..5 {
            let (dev, sent) = HidDevice::fake(|_| None);
            let heard = quiet::Poll::new("known").ask(0x054C, 0x0EC2, || Ok(dev), |dev| Some(hear_buds(&dev)));
            assert_eq!(heard, Some(Outcome::Unheard));
            assert!(sent.lock().unwrap().is_empty(), "they are only listened to");
            assert!(quiet::due(&key) && !quiet::silent(&key));
        }
    }

    /// A Sony event as the dongle would frame it.
    fn sony_event(event: u8, kind: u8, tid: u16, payload: &[u8]) -> Vec<u8> {
        let [lo, hi] = tid.to_le_bytes();
        let mut f = vec![SONY_REPORT, (12 + payload.len()) as u8, 0x04, 0xFF, (8 + payload.len()) as u8, 0x00, 0x96, 0xC3, 0x14, event, kind, lo, hi];
        f.extend_from_slice(payload);
        let length = f[1] as usize;
        let sum = f[5..=length].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        f.push(sum);
        f.resize(64, 0);
        f
    }

    #[test]
    fn sony_request_and_reply() {
        let request = sony_get(SONY_BATTERY, 7);
        assert_eq!(&request[..13], &[0x02, 12, 0x01, 0x00, 0xFC, 8, 0x96, 0xC3, 0x41, 0x04, 0x01, 7, 0]);
        let sum = [0x96u8, 0xC3, 0x41, 0x04, 0x01, 7, 0].iter().fold(0u8, |a, &b| a.wrapping_add(b));
        assert_eq!(request[13], sum);

        let reply = sony_event(SONY_BATTERY, SONY_RETURN, 7, &[1, 65]);
        assert_eq!(sony_reply(&reply, SONY_BATTERY, 7), Some(&[1, 65][..]));
        assert_eq!(decode_sony_battery(&[1, 65]), Some(Outcome::Level { percent: 65, charging: true }));
        assert_eq!(decode_sony_battery(&[0, 0xFF]), Some(Outcome::Offline));
        assert_eq!(sony_reply(&reply, SONY_BATTERY, 8), None, "another transaction is not ours");
        let mut corrupt = reply.clone();
        corrupt[14] ^= 1;
        assert_eq!(sony_reply(&corrupt, SONY_BATTERY, 7), None, "a bad checksum is refused");
    }

    #[test]
    fn buds_take_the_lower_bud() {
        let mut f = vec![0u8; 20];
        f[1] = 0x12;
        f[2] = 0x04;
        f[14] = 80;
        f[16] = 60;
        assert_eq!(decode_inzone_buds(&f), Some(Outcome::Level { percent: 60, charging: false }));
        f[2] = 0x05;
        assert_eq!(decode_inzone_buds(&f), None);
    }

    #[test]
    fn audeze_finds_the_marker() {
        let mut r = vec![0x07, 0x10, 0, 0, 0xD6, 0x0C, 0x00, 0x00, 73];
        r.resize(AUDEZE_LEN, 0);
        assert_eq!(decode_audeze(&r), Some(Outcome::Level { percent: 73, charging: false }));
        assert_eq!(decode_audeze(&[0u8; AUDEZE_LEN]), Some(Outcome::Offline));
        assert_eq!(decode_audeze(&[0x07; AUDEZE_LEN]), None);
        assert_eq!(AUDEZE_SEQUENCE[AUDEZE_BATTERY_STEP][9], 0x22);
    }

    #[test]
    fn lenovo_mchose_and_poly_decode() {
        let mut lenovo = vec![0x27, 0x01, 0x00, 0, 0, 0, 0, 90];
        assert_eq!(decode_lenovo(&lenovo), Some(Outcome::Level { percent: 90, charging: false }));
        lenovo[2] = 0x01;
        assert_eq!(decode_lenovo(&lenovo), Some(Outcome::Offline));

        assert_eq!(decode_mchose(&[0x55, 0x65, 47, 0x02]), Some(Outcome::Level { percent: 47, charging: false }));
        assert_eq!(decode_mchose(&[0x55, 0x65, 47, 0x01]), None, "another field is skipped");

        let reply = [0x07, 0x01, 0x01, 0x10, 0x0C, 0x02, 0, 0, 0x03, 0x0A, 0x1A, 7, 0x0B, 0, 0x02, 0xEE, 1];
        assert!(poly_is_reply(&reply, POLY_GET_REPLY, POLY_BATTERY, POLY_FROM_HEADSET));
        assert!(!poly_is_reply(&reply, POLY_HELLO_ACK, POLY_HELLO_ITEM, POLY_FROM_HEADSET));
        assert_eq!(decode_poly_battery(&reply), Some(Outcome::Level { percent: 70, charging: false }));
        assert_eq!(poly_frame(POLY_GET, POLY_BATTERY, POLY_TO_HEADSET), [0x07, 0x01, 0x01, 0x10, 0x06, 0x20, 0, 0, 0x02, 0x0A, 0x1A]);
    }
}
