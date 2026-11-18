// Copyright (c) 2026 AxthrowA. All rights reserved.
//! HyperX wireless headsets, sold under HP (VID 0x03F0) and Kingston
//! (VID 0x0951) IDs. Battery queries only; see `known` for the engine.

use super::known::{self, Exchange, Model, Outcome};
use super::{DeviceKind, DeviceReading};

const HP_VID: u16 = 0x03F0;
const KINGSTON_VID: u16 = 0x0951;

/// Cloud II Wireless (HP): `06 FF BB <cmd>` in a 52-byte report, answered
/// with the same four bytes. `02` gives the level at 7, `03` charging at 4.
fn decode_cloud_2(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let answers = |reply: &Vec<u8>, cmd: u8| reply.get(..4) == Some(&[0x06, 0xFF, 0xBB, cmd][..]);
    let (level, charge) = (r.first()?, r.get(1)?);
    if !answers(level, 0x02) || !answers(charge, 0x03) {
        return None;
    }
    Some(Outcome::Level { percent: (*level.get(7)?).min(100), charging: *charge.get(4)? == 1 })
}

/// The Kingston-ID Cloud II Wireless wraps the same commands in a longer
/// header and answers `0B .. BB <cmd>`.
const KINGSTON_HEADER: [u8; 15] = [0x06, 0x00, 0x02, 0x00, 0x9A, 0x00, 0x00, 0x68, 0x4A, 0x8E, 0x0A, 0x00, 0x00, 0x00, 0xBB];
const KINGSTON_LEVEL: [u8; 16] = concat_command(0x02);
const KINGSTON_CHARGING: [u8; 16] = concat_command(0x03);

// Evaluated at compile time: an index out of range fails the build, not the tray.
#[allow(clippy::indexing_slicing)]
const fn concat_command(cmd: u8) -> [u8; 16] {
    let mut out = [0u8; 16];
    let mut i = 0;
    while i < 15 {
        out[i] = KINGSTON_HEADER[i];
        i += 1;
    }
    out[15] = cmd;
    out
}

fn decode_cloud_2_kingston(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let answers = |reply: &Vec<u8>, cmd: u8| reply.first() == Some(&0x0B) && reply.get(2) == Some(&0xBB) && reply.get(3) == Some(&cmd);
    let (level, charge) = (r.first()?, r.get(1)?);
    if !answers(level, 0x02) || !answers(charge, 0x03) {
        return None;
    }
    Some(Outcome::Level { percent: (*level.get(7)?).min(100), charging: *charge.get(4)? == 1 })
}

/// Cloud Flight reports its cell voltage; above this it is on the charger.
const FLIGHT_CHARGING_MV: u16 = 0x100B;

/// The Cloud Flight's discharge curve, from millivolts to percent.
fn flight_percent(mv: u16) -> u8 {
    let v = f64::from(mv);
    let percent = if mv <= 3648 {
        0.00125 * v
    } else if mv > 3975 {
        100.0
    } else {
        0.000_000_025_475_05 * v.powi(4) - 0.000_390_029_9 * v.powi(3) + 2.238_321 * v.powi(2) - 5706.256 * v + 5_452_299.0
    };
    percent.round().clamp(0.0, 100.0) as u8
}

/// `21 FF 05` answers the voltage, big-endian at 3–4, in a 15- or 20-byte report.
fn decode_flight(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let reply = r.first()?;
    if reply.len() != 15 && reply.len() != 20 {
        return None;
    }
    let &[_, _, _, hi, lo, ..] = reply.as_slice() else {
        return None;
    };
    let mv = u16::from_be_bytes([hi, lo]);
    if mv > FLIGHT_CHARGING_MV {
        return Some(Outcome::Charging);
    }
    Some(Outcome::Level { percent: flight_percent(mv), charging: false })
}

/// Cloud Alpha Wireless: `21 BB 03` answers `01` at 3 when the headset is
/// off, `21 BB 0C` answers `01` while charging (no level then), and
/// `21 BB 0B` answers the level at 3.
fn decode_alpha(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    if *r.first()?.get(3)? == 0x01 {
        return Some(Outcome::Offline);
    }
    if *r.get(1)?.get(3)? == 0x01 {
        return Some(Outcome::Charging);
    }
    Some(Outcome::Level { percent: (*r.get(2)?.get(3)?).min(100), charging: false })
}

const fn headset(
    vendor_id: u16,
    product_ids: &'static [u16],
    name: &'static str,
    interface: i32,
    usage_page: Option<u16>,
    exchanges: &'static [Exchange],
    decode: fn(u16, &[Vec<u8>]) -> Option<Outcome>,
) -> Model {
    Model {
        vendor_id,
        product_ids,
        name,
        brand: "hyperx",
        kind: DeviceKind::Headset,
        interface: Some(interface),
        usage_page,
        exchanges,
        decode,
        custom: None,
    }
}

pub const MODELS: &[Model] = &[
    headset(
        HP_VID,
        &[0x0696, 0x018B],
        "HyperX Cloud II Wireless",
        0,
        Some(0xFF90),
        &[
            Exchange { request: &[0x06, 0xFF, 0xBB, 0x02], pad_to: 52, reply_len: 20 },
            Exchange { request: &[0x06, 0xFF, 0xBB, 0x03], pad_to: 52, reply_len: 20 },
        ],
        decode_cloud_2,
    ),
    headset(
        KINGSTON_VID,
        &[0x1718],
        "HyperX Cloud II Wireless",
        0,
        None,
        &[
            Exchange { request: &KINGSTON_LEVEL, pad_to: 62, reply_len: 64 },
            Exchange { request: &KINGSTON_CHARGING, pad_to: 62, reply_len: 64 },
        ],
        decode_cloud_2_kingston,
    ),
    headset(
        KINGSTON_VID,
        &[0x16C4, 0x1723],
        "HyperX Cloud Flight Wireless",
        0,
        None,
        &[Exchange { request: &[0x21, 0xFF, 0x05], pad_to: 20, reply_len: 20 }],
        decode_flight,
    ),
    headset(
        HP_VID,
        &[0x098D],
        "HyperX Cloud Alpha Wireless",
        0,
        None,
        &[
            Exchange { request: &[0x21, 0xBB, 0x03], pad_to: 31, reply_len: 31 },
            Exchange { request: &[0x21, 0xBB, 0x0C], pad_to: 31, reply_len: 31 },
            Exchange { request: &[0x21, 0xBB, 0x0B], pad_to: 31, reply_len: 31 },
        ],
        decode_alpha,
    ),
];

pub fn read_all() -> Vec<DeviceReading> {
    known::read(MODELS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cloud_2_checks_both_headers() {
        let mut level = vec![0x06, 0xFF, 0xBB, 0x02, 0, 0, 0, 77];
        level.resize(20, 0);
        let mut charge = vec![0x06, 0xFF, 0xBB, 0x03, 1];
        charge.resize(20, 0);
        assert_eq!(decode_cloud_2(0x0696, &[level.clone(), charge.clone()]), Some(Outcome::Level { percent: 77, charging: true }));
        assert_eq!(decode_cloud_2(0x0696, &[charge, level]), None, "answers in the wrong order are refused");
    }

    #[test]
    fn kingston_requests_end_with_the_command() {
        assert_eq!(KINGSTON_LEVEL[14], 0xBB);
        assert_eq!(KINGSTON_LEVEL[15], 0x02);
        assert_eq!(KINGSTON_CHARGING[15], 0x03);
        let mut level = vec![0x0B, 0, 0xBB, 0x02, 0, 0, 0, 55];
        level.resize(64, 0);
        let mut charge = vec![0x0B, 0, 0xBB, 0x03, 0];
        charge.resize(64, 0);
        assert_eq!(decode_cloud_2_kingston(0x1718, &[level, charge]), Some(Outcome::Level { percent: 55, charging: false }));
    }

    #[test]
    fn flight_turns_voltage_into_percent() {
        assert_eq!(flight_percent(4000), 100);
        assert_eq!(flight_percent(3000), 4);
        let mid = flight_percent(3800);
        assert!((10..=90).contains(&mid), "3.8 V reads {mid}%");
        assert!(flight_percent(3700) <= flight_percent(3900), "the curve rises");
        let reply = |mv: u16| {
            let [hi, lo] = mv.to_be_bytes();
            let mut r = vec![0x21, 0xFF, 0x05, hi, lo];
            r.resize(20, 0);
            vec![r]
        };
        assert_eq!(decode_flight(0x1723, &reply(0x1100)), Some(Outcome::Charging));
        assert_eq!(decode_flight(0x1723, &reply(4000)), Some(Outcome::Level { percent: 100, charging: false }));
        assert_eq!(decode_flight(0x1723, &[vec![0; 8]]), None, "an odd-sized reply is refused");
    }

    #[test]
    fn alpha_checks_presence_then_charging_then_level() {
        let r = |a, b, c| vec![vec![0x21, 0xBB, 0x03, a], vec![0x21, 0xBB, 0x0C, b], vec![0x21, 0xBB, 0x0B, c]];
        assert_eq!(decode_alpha(0x098D, &r(1, 0, 50)), Some(Outcome::Offline));
        assert_eq!(decode_alpha(0x098D, &r(0, 1, 50)), Some(Outcome::Charging));
        assert_eq!(decode_alpha(0x098D, &r(0, 0, 50)), Some(Outcome::Level { percent: 50, charging: false }));
    }
}
