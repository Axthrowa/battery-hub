// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Logitech wireless headsets. The mice and keyboards are read in
//! `logitech`; the headsets answer differently, by family:
//!
//! - G533 / G535 / G633–G935 / G733 / G PRO (X): HID++ 2.0, but they report
//!   the cell voltage, which a per-model discharge curve turns into percent.
//! - G735: HID++ 2.0 UnifiedBattery (0x1004), which reports the state of
//!   charge itself; G HUB's own device data marks it `unifiedBattery` and
//!   `useRealSoc`, unlike the voltage-curve models above.
//! - G930: one vendor feature report.
//! - PRO X 2 LIGHTSPEED: the "Centurion" frames, with a bridge to the
//!   headset behind the dongle, and an older fixed frame as fallback.
//! - G522 LIGHTSPEED and ASTRO A50 (gen 5): fixed vendor frames.
//!
//! Battery queries only; see `known` for the engine.

use super::known::{self, flush, no_decode, receive, send, Model, Outcome};
use super::{DeviceKind, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;
use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

const LOGITECH_VID: u16 = 0x046D;
/// Reports read while waiting for the one that answers us.
const POLL_ATTEMPTS: usize = 8;

// ---------------------------------------------------------------------------
// HID++ voltage
// ---------------------------------------------------------------------------

/// A discharge curve: millivolts falling, percent falling.
struct Curve {
    millivolts: &'static [u16],
    percent: &'static [u8],
}

const G533_CURVE: Curve = Curve { millivolts: &[4200, 3850, 3790, 3750, 3680, 3330], percent: &[100, 50, 30, 20, 5, 0] };
const G535_CURVE: Curve = Curve { millivolts: &[4175, 3817, 3766, 3730, 3664, 3310], percent: &[100, 50, 30, 20, 5, 0] };
const G633_CURVE: Curve = Curve {
    millivolts: &[4100, 3950, 3850, 3750, 3650, 3500, 3300, 3150],
    percent: &[100, 80, 60, 40, 20, 10, 5, 0],
};
const GPRO_CURVE: Curve = Curve { millivolts: &[4150, 3830, 3780, 3740, 3670, 3320], percent: &[100, 50, 30, 20, 5, 0] };

impl Curve {
    /// Percent for `mv`, interpolated between the measured points. Below the
    /// curve's floor the reading is not trusted at all.
    fn percent(&self, mv: u16) -> Option<u8> {
        let (&top, &floor) = (self.millivolts.first()?, self.millivolts.last()?);
        if mv < floor {
            return None;
        }
        if mv >= top {
            return Some(100);
        }
        let points = self.millivolts.iter().zip(self.percent);
        let pairs = points.clone().zip(points.skip(1));
        for ((&hi_mv, &hi_pct), (&lo_mv, &lo_pct)) in pairs {
            if mv <= hi_mv && mv >= lo_mv {
                let span = u32::from(hi_mv - lo_mv).max(1);
                let rise = u32::from(hi_pct - lo_pct) * u32::from(mv - lo_mv);
                return Some(lo_pct + ((rise + span / 2) / span) as u8);
            }
        }
        None
    }
}

/// Feature index, function | software ID, and curve, as each model's
/// firmware lays them out.
fn hidpp_layout(product_id: u16) -> Option<(u8, u8, &'static Curve)> {
    match product_id {
        0x0A66 => Some((0x07, 0x01, &G533_CURVE)),
        0x0AC4 => Some((0x05, 0x0D, &G535_CURVE)),
        0x0A5C | 0x0A89 | 0x0A5B | 0x0A87 | 0x0AB5 | 0x0AFE | 0x0B1F => Some((0x08, 0x0A, &G633_CURVE)),
        0x0AA7 | 0x0AAA | 0x0ABA | 0x0AFB | 0x0AFC => Some((0x06, 0x0D, &GPRO_CURVE)),
        _ => None,
    }
}

const HIDPP_LONG: u8 = 0x11;
const HIDPP_LONG_LEN: usize = 20;
const HIDPP_ERROR: u8 = 0xFF;

/// The voltage reply: `11 FF <index> <fn> <mV hi> <mV lo> <state>`, state 3
/// = charging. An error frame for our index means the headset is not linked.
fn decode_voltage(index: u8, curve: &Curve, reply: &[u8]) -> Option<Option<Outcome>> {
    let [HIDPP_LONG, _, at, function, hi, lo, state, ..] = *reply else {
        return None;
    };
    if at == HIDPP_ERROR && function == index {
        return Some(Some(Outcome::Offline));
    }
    if at != index {
        return None;
    }
    let mv = u16::from_be_bytes([hi, lo]);
    Some(curve.percent(mv).map(|percent| Outcome::Level { percent, charging: state == 0x03 }))
}

fn hidpp_voltage(dev: &HidDevice, info: &DeviceInfo) -> Option<Outcome> {
    let product_id = info.product_id();
    let (index, function, curve) = hidpp_layout(product_id)?;
    flush(dev);
    send(dev, &[HIDPP_LONG, 0xFF, index, function], HIDPP_LONG_LEN)?;
    for _ in 0..POLL_ATTEMPTS {
        let reply = receive(dev, HIDPP_LONG_LEN)?;
        if let Some(outcome) = decode_voltage(index, curve, &reply) {
            return outcome;
        }
    }
    None
}

/// The headset's dongle answers as HID++ device index 0xFF.
const HIDPP_DIRECT: u8 = 0xFF;

fn hidpp_unified(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    let (percent, charging) = super::logitech::unified_battery_direct(dev, HIDPP_DIRECT)?;
    Some(Outcome::Level { percent, charging })
}

// ---------------------------------------------------------------------------
// G930
// ---------------------------------------------------------------------------

const G930_REQUEST: [u8; 11] = [0xFF, 0x09, 0x00, 0xFD, 0xF4, 0x10, 0x05, 0xB1, 0xBF, 0xA0, 0x04];
const G930_REPORT_LEN: usize = 64;

/// Raw 0 is a headset that has not answered; scaling it would read as empty.
fn decode_g930(reply: &[u8]) -> Option<Outcome> {
    let raw = *reply.get(13).filter(|raw| **raw != 0)?;
    Some(Outcome::Level { percent: known::scale(raw, 44, 91), charging: false })
}

/// One feature report out, then the answer read back as a feature report
/// (three times, as the firmware settles); the level is at 13, raw 44–91.
fn g930(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    let mut request = G930_REQUEST.to_vec();
    request.resize(G930_REPORT_LEN, 0);
    dev.send_feature_report(&request).ok()?;
    let mut reply = [0u8; G930_REPORT_LEN];
    for attempt in 0..3 {
        reply[0] = 0xFF;
        dev.get_feature_report(&mut reply).ok()?;
        if attempt < 2 {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    decode_g930(&reply)
}

// ---------------------------------------------------------------------------
// PRO X 2 LIGHTSPEED: Centurion
// ---------------------------------------------------------------------------

const CENTURION_REPORT: u8 = 0x51;
const CENTURION_FRAME: usize = 64;
const CENTURION_SW_ID: u8 = 0x01;
const FEATURE_ROOT: u8 = 0x00;
const FEATURE_SET: u16 = 0x0001;
const FEATURE_BRIDGE: u16 = 0x0003;
const FEATURE_BATTERY_SOC: u16 = 0x0104;

/// `51 <length> <flags> <payload>`; the length counts the flags byte.
fn centurion_frame(payload: &[u8], length: u8) -> Vec<u8> {
    let mut frame = vec![CENTURION_REPORT, length, 0x00];
    frame.extend_from_slice(payload);
    frame.resize(CENTURION_FRAME, 0);
    frame
}

/// The payload of a Centurion frame, if it is one.
fn centurion_payload(frame: &[u8]) -> Option<&[u8]> {
    let [CENTURION_REPORT, length, _, _, ..] = *frame else {
        return None;
    };
    let length = usize::from(length);
    if length > 1 { frame.get(3..2 + length) } else { None }
}

/// A request to the dongle itself. Its frames are sent whole: the payload is
/// a full 64-byte buffer, and the length byte says so.
fn centurion_direct(dev: &HidDevice, feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
    let mut payload = vec![feature, (function & 0xF0) | CENTURION_SW_ID];
    payload.extend_from_slice(params);
    payload.resize(CENTURION_FRAME, 0);
    flush(dev);
    send(dev, &centurion_frame(&payload, (CENTURION_FRAME + 1) as u8), CENTURION_FRAME)?;
    for _ in 0..POLL_ATTEMPTS {
        let frame = receive(dev, CENTURION_FRAME)?;
        match centurion_payload(&frame) {
            Some([first, _, rest @ ..]) if *first == feature => return Some(rest.to_vec()),
            _ => continue,
        }
    }
    None
}

/// Whether a bridge event carries the headset's answer for `sub_feature`
/// (directly, or as its error frame).
fn bridge_answers(reply: &[u8], sub_feature: u8) -> bool {
    matches!(reply.get(4..7), Some(&[0x00, kind, next]) if kind == sub_feature || (kind == 0xFF && next == sub_feature))
}

/// A request to the headset, through the dongle's bridge feature. The dongle
/// acknowledges first (our software ID), then forwards the answer (ID 0).
fn centurion_bridge(dev: &HidDevice, bridge: u8, sub_feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
    let mut message = vec![0x00, sub_feature, (function & 0xF0) | CENTURION_SW_ID];
    message.extend_from_slice(params);
    let size = message.len();
    let mut layer = vec![bridge, 0x10 | CENTURION_SW_ID, ((size >> 8) & 0x0F) as u8, (size & 0xFF) as u8];
    layer.extend_from_slice(&message);
    flush(dev);
    send(dev, &centurion_frame(&layer, (layer.len() + 1) as u8), CENTURION_FRAME)?;
    for _ in 0..POLL_ATTEMPTS {
        let frame = receive(dev, CENTURION_FRAME)?;
        let Some(reply) = centurion_payload(&frame) else { continue };
        if !matches!(reply, [at, kind, ..] if *at == bridge && kind >> 4 == 0x1 && kind & 0x0F == 0) {
            continue;
        }
        if !bridge_answers(reply, sub_feature) {
            continue;
        }
        // bridge_answers saw seven bytes.
        return (reply.get(5) != Some(&0xFF)).then(|| reply.get(7..).unwrap_or_default().to_vec());
    }
    None
}

/// Sends one request: feature index, function, parameters.
type Ask<'a> = dyn FnMut(u8, u8, &[u8]) -> Option<Vec<u8>> + 'a;

/// Index of `feature` among the features a FeatureSet at `set` lists.
fn find_feature(ask: &mut Ask, set: u8, feature: u16) -> Option<u8> {
    let count = *ask(set, 0x00, &[])?.first()?;
    (0..count).find(|&i| {
        ask(set, 0x10, &[i]).is_some_and(|r| matches!(r.get(1..3), Some(&[hi, lo]) if u16::from_be_bytes([hi, lo]) == feature))
    })
}

/// What discovery found: the dongle's bridge index, and the headset's
/// battery feature index behind it (none: the firmware predates it).
type Discovered = (u8, Option<u8>);

fn centurion_discover(dev: &HidDevice) -> Option<Discovered> {
    let [hi, lo] = FEATURE_SET.to_be_bytes();
    let mut direct = |f: u8, func: u8, p: &[u8]| centurion_direct(dev, f, func, p);
    let set = *direct(FEATURE_ROOT, 0x00, &[hi, lo])?.first().filter(|&&i| i != 0)?;
    let bridge = find_feature(&mut direct, set, FEATURE_BRIDGE)?;
    let mut through = |f: u8, func: u8, p: &[u8]| centurion_bridge(dev, bridge, f, func, p);
    let sub_set = *through(FEATURE_ROOT, 0x00, &[hi, lo])?.first().filter(|&&i| i != 0)?;
    Some((bridge, find_feature(&mut through, sub_set, FEATURE_BATTERY_SOC)))
}

/// Discovery costs dozens of round trips; it is kept per product until a
/// read through it fails.
fn discovered() -> &'static Mutex<HashMap<u16, Discovered>> {
    static CACHE: std::sync::OnceLock<Mutex<HashMap<u16, Discovered>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Battery SOC reply: percent at 0, charging state 1 or 2 at 2.
fn decode_soc(reply: &[u8]) -> Option<Outcome> {
    let percent = *reply.first()?;
    (percent <= 100).then(|| Outcome::Level { percent, charging: matches!(reply.get(2), Some(1 | 2)) })
}

/// The fixed request older PRO X 2 firmware answers instead.
const PRO_X2_LEGACY: [u8; 10] = [0x51, 0x08, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x04, 0x0A];

fn decode_pro_x2_legacy(frame: &[u8]) -> Option<Option<Outcome>> {
    let [CENTURION_REPORT, kind, ..] = *frame else {
        return None;
    };
    match (kind, frame.get(8..13)) {
        (0x05, _) if frame.get(6) == Some(&0x00) => Some(Some(Outcome::Offline)),
        (0x0B, Some(&[0x04, _, percent, _, state])) => {
            Some((percent <= 100).then_some(Outcome::Level { percent, charging: state == 0x02 }))
        }
        // Acknowledgements (03) and power events (05) come first.
        _ => None,
    }
}

fn fixed_frame(dev: &HidDevice, request: &[u8], decode: fn(&[u8]) -> Option<Option<Outcome>>) -> Option<Outcome> {
    flush(dev);
    send(dev, request, CENTURION_FRAME)?;
    for _ in 0..POLL_ATTEMPTS {
        let frame = receive(dev, CENTURION_FRAME)?;
        if let Some(outcome) = decode(&frame) {
            return outcome;
        }
    }
    None
}

fn pro_x2_lightspeed(dev: &HidDevice, info: &DeviceInfo) -> Option<Outcome> {
    let product_id = info.product_id();
    let cached = discovered().lock().ok().and_then(|c| c.get(&product_id).copied());
    let (bridge, battery) = match cached {
        Some(found) => found,
        None => {
            let found = centurion_discover(dev)?;
            if let Ok(mut cache) = discovered().lock() {
                cache.insert(product_id, found);
            }
            found
        }
    };
    let Some(battery) = battery else {
        return fixed_frame(dev, &PRO_X2_LEGACY, decode_pro_x2_legacy);
    };
    let reply = centurion_bridge(dev, bridge, battery, 0x00, &[]);
    if reply.is_none() {
        if let Ok(mut cache) = discovered().lock() {
            cache.remove(&product_id);
        }
    }
    decode_soc(&reply?)
}

// ---------------------------------------------------------------------------
// G522 LIGHTSPEED and ASTRO A50
// ---------------------------------------------------------------------------

const G522_REQUEST: [u8; 11] = [0x50, 0x23, 0x0B, 0x00, 0x03, 0x1A, 0x00, 0x03, 0x00, 0x05, 0x0A];

fn decode_g522(frame: &[u8]) -> Option<Option<Outcome>> {
    let [0x50, 0x23, kind, ..] = *frame else {
        return None;
    };
    match (kind, frame.get(9..14)) {
        (0x05, _) if frame.get(7) == Some(&0x00) => Some(Some(Outcome::Offline)),
        (0x0B, Some(&[0x05, _, percent, _, state])) => {
            Some((percent <= 100).then_some(Outcome::Level { percent, charging: state == 0x02 }))
        }
        _ => None,
    }
}

fn g522(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    fixed_frame(dev, &G522_REQUEST, decode_g522)
}

/// `02 0C <length> 00 <command> <handle>`; battery is command 06, and its
/// answer carries percent at 6 and the dock's charging flag at 8.
const A50_BATTERY: [u8; 6] = [0x02, 0x0C, 0x03, 0x00, 0x06, 0x0C];

fn decode_a50(frame: &[u8]) -> Option<Option<Outcome>> {
    let [0x02, 0x0C, _, _, 0x06, _, percent, _, state, ..] = *frame else {
        return None;
    };
    Some((percent <= 100).then_some(Outcome::Level { percent, charging: state != 0 }))
}

fn astro_a50(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    fixed_frame(dev, &A50_BATTERY, decode_a50)
}

// ---------------------------------------------------------------------------

const fn headset(
    product_ids: &'static [u16],
    name: &'static str,
    interface: Option<i32>,
    usage_page: Option<u16>,
    custom: fn(&HidDevice, &DeviceInfo) -> Option<Outcome>,
) -> Model {
    Model {
        vendor_id: LOGITECH_VID,
        product_ids,
        name,
        brand: "logitech",
        kind: DeviceKind::Headset,
        interface,
        usage_page,
        exchanges: &[],
        decode: no_decode,
        custom: Some(custom),
    }
}

pub const MODELS: &[Model] = &[
    headset(&[0x0A66], "Logitech G533", Some(3), Some(0xFF43), hidpp_voltage),
    headset(&[0x0AC4], "Logitech G535", Some(3), Some(0x000C), hidpp_voltage),
    headset(&[0x0A5C], "Logitech G633", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0A89], "Logitech G635", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0A5B], "Logitech G933", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0A87], "Logitech G935", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0AB5, 0x0AFE, 0x0B1F], "Logitech G733", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0AA7], "Logitech G PRO", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0AAA, 0x0ABA], "Logitech G PRO X", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0AFB, 0x0AFC], "Logitech G PRO X 2", None, Some(0xFF43), hidpp_voltage),
    headset(&[0x0AD8], "Logitech G735", None, Some(0xFF43), hidpp_unified),
    headset(&[0x0A1F], "Logitech G930", None, Some(0xFF00), g930),
    headset(&[0x0AF7], "Logitech G PRO X 2 LIGHTSPEED", Some(3), Some(0xFFA0), pro_x2_lightspeed),
    headset(&[0x0B18], "Logitech G522 LIGHTSPEED", Some(3), Some(0xFFA0), g522),
    headset(&[0x0B1C], "Logitech ASTRO A50", Some(8), Some(0xFF32), astro_a50),
];

pub fn read_all() -> Vec<DeviceReading> {
    known::read(MODELS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_g930_is_not_an_empty_one() {
        let mut reply = [0u8; 64];
        assert_eq!(decode_g930(&reply), None);
        reply[13] = 91;
        assert_eq!(decode_g930(&reply), Some(Outcome::Level { percent: 100, charging: false }));
    }

    #[test]
    fn no_panic_on_any_reply() {
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = centurion_payload(&input);
            let _ = bridge_answers(&input, 1);
            let _ = decode_soc(&input);
            let _ = decode_pro_x2_legacy(&input);
            let _ = decode_g522(&input);
            let _ = decode_a50(&input);
        }
    }


    #[test]
    fn curves_interpolate_and_refuse_the_floor() {
        assert_eq!(G533_CURVE.percent(4300), Some(100));
        assert_eq!(G533_CURVE.percent(3850), Some(50));
        assert_eq!(G533_CURVE.percent(3820), Some(40), "halfway between 50% and 30%");
        assert_eq!(G533_CURVE.percent(3330), Some(0));
        assert_eq!(G533_CURVE.percent(3000), None, "below the curve is no reading");
        assert_eq!(G633_CURVE.percent(3700), Some(30));
        for curve in [&G533_CURVE, &G535_CURVE, &G633_CURVE, &GPRO_CURVE] {
            assert_eq!(curve.millivolts.len(), curve.percent.len());
            assert!(curve.millivolts.windows(2).all(|w| w[0] > w[1]));
            assert!(curve.percent.windows(2).all(|w| w[0] > w[1]));
        }
    }

    #[test]
    fn voltage_replies_are_matched_to_our_feature() {
        let reply = |index, state| vec![0x11, 0xFF, index, 0x01, 0x0F, 0x0A, state];
        // 0x0F0A = 3850 mV, 50% on the G533 curve.
        assert_eq!(decode_voltage(7, &G533_CURVE, &reply(7, 1)), Some(Some(Outcome::Level { percent: 50, charging: false })));
        assert_eq!(decode_voltage(7, &G533_CURVE, &reply(7, 3)), Some(Some(Outcome::Level { percent: 50, charging: true })));
        assert_eq!(decode_voltage(7, &G533_CURVE, &reply(4, 1)), None, "another feature's frame is skipped");
        assert_eq!(decode_voltage(7, &G533_CURVE, &[0x11, 0xFF, 0xFF, 7, 0, 0, 0]), Some(Some(Outcome::Offline)));
        assert_eq!(decode_voltage(7, &G533_CURVE, &[0x10, 0xFF, 7, 1, 0x0F, 0x0A, 1]), None, "short frames are not ours");
        assert!(hidpp_layout(0x0A66).is_some() && hidpp_layout(0x0AF7).is_none());
    }

    #[test]
    fn centurion_frames_round_trip() {
        let frame = centurion_frame(&[0x05, 0x11, 0x00, 0x01], 5);
        assert_eq!(&frame[..7], &[0x51, 5, 0, 0x05, 0x11, 0x00, 0x01]);
        assert_eq!(frame.len(), CENTURION_FRAME);
        assert_eq!(centurion_payload(&frame), Some(&[0x05, 0x11, 0x00, 0x01][..]));
        assert_eq!(centurion_payload(&[0x50, 5, 0, 1, 2, 3, 4]), None);
        assert_eq!(centurion_payload(&[0x51, 200, 0, 1]), None, "a length past the frame is refused");
        let event = [0x02, 0x10, 0x00, 0x05, 0x00, 0x04, 0x01, 0x40, 0x00, 0x02];
        assert!(bridge_answers(&event, 0x04));
        assert!(!bridge_answers(&event, 0x05));
        assert_eq!(decode_soc(&event[7..]), Some(Outcome::Level { percent: 64, charging: true }));
        assert_eq!(decode_soc(&[150]), None);
    }

    #[test]
    fn fixed_frames_decode() {
        let mut legacy = vec![0x51, 0x0B, 0, 0, 0, 0, 0, 0, 0x04, 0, 77, 0, 0x02];
        assert_eq!(decode_pro_x2_legacy(&legacy), Some(Some(Outcome::Level { percent: 77, charging: true })));
        legacy[1] = 0x03;
        assert_eq!(decode_pro_x2_legacy(&legacy), None, "an acknowledgement is skipped");
        assert_eq!(decode_pro_x2_legacy(&[0x51, 0x05, 0, 0, 0, 0, 0x00]), Some(Some(Outcome::Offline)));

        let g522 = [0x50, 0x23, 0x0B, 0, 0, 0, 0, 0, 0, 0x05, 0, 42, 0, 0x01];
        assert_eq!(decode_g522(&g522), Some(Some(Outcome::Level { percent: 42, charging: false })));
        assert_eq!(decode_g522(&[0x50, 0x23, 0x05, 0, 0, 0, 0, 0x00]), Some(Some(Outcome::Offline)));

        let a50 = [0x02, 0x0C, 0x05, 0x00, 0x06, 0x0C, 88, 0, 1];
        assert_eq!(decode_a50(&a50), Some(Some(Outcome::Level { percent: 88, charging: true })));
        assert_eq!(decode_a50(&[0x02, 0x0C, 0x05, 0x00, 0x0A, 0x0C, 6, 0, 0]), None, "a chat-mix push is skipped");
    }
}
