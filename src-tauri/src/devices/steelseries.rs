// Copyright (c) 2026 AxthrowA. All rights reserved.
//! SteelSeries wireless headsets (VID 0x1038), model by model.
//!
//! This used to send a handful of guessed frames to every SteelSeries
//! collection and take any byte between 1 and 100 for a battery level, which
//! could put an invented number on a mouse or keyboard. Each model below now
//! gets only its own query on its own interface; see `known` for the engine.

use super::known::{self, scale, Exchange, Model, Outcome};
use super::{DeviceKind, DeviceReading};

pub const STEELSERIES_VID: u16 = 0x1038;

/// `00 B0`: the status report of the newer base stations.
const STATUS: &[Exchange] = &[Exchange { request: &[0x00, 0xB0], pad_to: 0, reply_len: 128 }];

fn byte(replies: &[Vec<u8>], at: usize) -> Option<u8> {
    replies.first()?.get(at).copied()
}

/// Arctis 1 / 7X / 7P: level at 3 (percent), status at 2, `01` = off.
fn decode_arctis_1(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    if byte(r, 2)? == 0x01 {
        return Some(Outcome::Offline);
    }
    Some(Outcome::Level { percent: byte(r, 3)?.min(100), charging: false })
}

/// Arctis 7 / Pro 2019 / GameDAC: level at 2 (percent), no status.
fn decode_arctis_7(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    Some(Outcome::Level { percent: byte(r, 2)?.min(100), charging: false })
}

/// Arctis 7+: `01` at 1 = off; level 0–4 at 2; charging when 3 is `01`.
fn decode_arctis_7_plus(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    if byte(r, 1)? == 0x01 {
        return Some(Outcome::Offline);
    }
    Some(Outcome::Level { percent: scale(byte(r, 2)?, 0, 4), charging: byte(r, 3)? == 0x01 })
}

/// Arctis 9: level between `64` and `9A` at 3; status at 4, `01` charging.
fn decode_arctis_9(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let status = byte(r, 4)?;
    if status == 0xFF {
        return Some(Outcome::Offline);
    }
    Some(Outcome::Level { percent: scale(byte(r, 3)?, 0x64, 0x9A), charging: status == 0x01 })
}

/// GameBuds: a bud counts only when out of the case (`03`); the lower of the
/// two is the level. Both docked reads as off.
fn decode_gamebuds(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let side = |status_at, level_at| (byte(r, status_at)? == 0x03).then(|| byte(r, level_at)).flatten();
    let level = match (side(3, 5), side(4, 6)) {
        (Some(left), Some(right)) => left.min(right),
        (Some(one), None) | (None, Some(one)) => one,
        (None, None) => return Some(Outcome::Offline),
    };
    Some(Outcome::Level { percent: level.min(100), charging: false })
}

/// Nova 3P / 3X / 5 / 5X: `02` at 1 = off; level at 3 (percent); 4 is `01`
/// while charging.
fn decode_nova_5(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    if byte(r, 1)? == 0x02 {
        return Some(Outcome::Offline);
    }
    Some(Outcome::Level { percent: byte(r, 3)?.min(100), charging: byte(r, 4)? == 0x01 })
}

/// Original Nova 7 firmware counts 0–4; the 2026 update and Gen 2 report percent.
const NOVA_7_DISCRETE: [u16; 6] = [0x2202, 0x2206, 0x220A, 0x223A, 0x227A, 0x22A4];

/// Nova 7 family: 3 is `00` when off, `01`/`02` while charging; level at 2.
fn decode_nova_7(pid: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let status = byte(r, 3)?;
    if status == 0x00 {
        return Some(Outcome::Offline);
    }
    let raw = byte(r, 2)?;
    let percent = if NOVA_7_DISCRETE.contains(&pid) { scale(raw, 0, 4) } else { raw.min(100) };
    Some(Outcome::Level { percent, charging: matches!(status, 0x01 | 0x02) })
}

/// Nova Pro Wireless base: status at 15 (`01` off, `02` charging on the
/// cable); level 0–8 at 6.
fn decode_nova_pro(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let reply = r.first()?;
    if reply.len() < 16 {
        return None;
    }
    let (Some(&status), Some(&level)) = (reply.get(15), reply.get(6)) else {
        return None;
    };
    match status {
        0x01 => Some(Outcome::Offline),
        status => Some(Outcome::Level { percent: scale(level, 0, 8), charging: status == 0x02 }),
    }
}

/// Arctis Pro Wireless: `41 AA` answers `02` when the headset is off; then
/// `40 AA` answers the level 0–4.
fn decode_pro_wireless(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    if *r.first()?.first()? == 0x02 {
        return Some(Outcome::Offline);
    }
    Some(Outcome::Level { percent: scale(*r.get(1)?.first()?, 0, 4), charging: false })
}

const fn headset(
    product_ids: &'static [u16],
    name: &'static str,
    interface: i32,
    usage_page: Option<u16>,
    exchanges: &'static [Exchange],
    decode: fn(u16, &[Vec<u8>]) -> Option<Outcome>,
) -> Model {
    Model {
        vendor_id: STEELSERIES_VID,
        product_ids,
        name,
        brand: "steelseries",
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
        &[0x12B3, 0x12B6, 0x12D7, 0x12D5],
        "SteelSeries Arctis 1 Wireless",
        3,
        Some(0xFF43),
        &[Exchange { request: &[0x06, 0x12], pad_to: 0, reply_len: 8 }],
        decode_arctis_1,
    ),
    headset(
        &[0x1260, 0x12AD, 0x1252, 0x1280],
        "SteelSeries Arctis 7",
        5,
        None,
        &[Exchange { request: &[0x06, 0x18], pad_to: 0, reply_len: 8 }],
        decode_arctis_7,
    ),
    headset(&[0x220E, 0x2212, 0x2216, 0x2236], "SteelSeries Arctis 7+", 3, Some(0xFFC0), STATUS, decode_arctis_7_plus),
    headset(
        &[0x12C2],
        "SteelSeries Arctis 9",
        0,
        None,
        &[Exchange { request: &[0x00, 0x20], pad_to: 0, reply_len: 12 }],
        decode_arctis_9,
    ),
    headset(&[0x230A], "SteelSeries Arctis GameBuds", 3, Some(0xFFC0), STATUS, decode_gamebuds),
    headset(&[0x2269, 0x226D], "SteelSeries Arctis Nova 3P Wireless", 3, Some(0xFFC0), STATUS, decode_nova_5),
    headset(&[0x2232, 0x2253], "SteelSeries Arctis Nova 5", 3, Some(0xFFC0), STATUS, decode_nova_5),
    headset(
        &[
            0x2202, 0x22A1, 0x227E, 0x2206, 0x2258, 0x229E, 0x22AD, 0x223A, 0x22A9, 0x227A, 0x22A4, 0x22A5, 0x220A,
            0x22A7, 0x2298,
        ],
        "SteelSeries Arctis Nova 7",
        3,
        Some(0xFFC0),
        STATUS,
        decode_nova_7,
    ),
    headset(
        &[0x12E0, 0x12E5],
        "SteelSeries Arctis Nova Pro Wireless",
        4,
        None,
        &[Exchange { request: &[0x06, 0xB0], pad_to: 31, reply_len: 128 }],
        decode_nova_pro,
    ),
    headset(
        &[0x1290],
        "SteelSeries Arctis Pro Wireless",
        0,
        None,
        &[
            Exchange { request: &[0x41, 0xAA], pad_to: 31, reply_len: 2 },
            Exchange { request: &[0x40, 0xAA], pad_to: 31, reply_len: 1 },
        ],
        decode_pro_wireless,
    ),
];

pub fn read_all() -> Vec<DeviceReading> {
    known::read(MODELS)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn reply(bytes: &[(usize, u8)], len: usize) -> Vec<Vec<u8>> {
        let mut r = vec![0u8; len];
        for &(at, value) in bytes {
            r[at] = value;
        }
        vec![r]
    }

    #[test]
    fn arctis_1_reads_level_and_off() {
        assert_eq!(
            decode_arctis_1(0x12B3, &reply(&[(2, 0x03), (3, 74)], 8)),
            Some(Outcome::Level { percent: 74, charging: false })
        );
        assert_eq!(decode_arctis_1(0x12B3, &reply(&[(2, 0x01), (3, 74)], 8)), Some(Outcome::Offline));
    }

    #[test]
    fn arctis_7_plus_counts_in_quarters() {
        assert_eq!(
            decode_arctis_7_plus(0x220E, &reply(&[(1, 0x03), (2, 3), (3, 0x01)], 128)),
            Some(Outcome::Level { percent: 75, charging: true })
        );
        assert_eq!(decode_arctis_7_plus(0x220E, &reply(&[(1, 0x01)], 128)), Some(Outcome::Offline));
    }

    #[test]
    fn arctis_9_maps_its_raw_range() {
        assert_eq!(
            decode_arctis_9(0x12C2, &reply(&[(3, 0x9A), (4, 0x01)], 12)),
            Some(Outcome::Level { percent: 100, charging: true })
        );
        assert_eq!(
            decode_arctis_9(0x12C2, &reply(&[(3, 0x7F), (4, 0x00)], 12)),
            Some(Outcome::Level { percent: 50, charging: false })
        );
    }

    #[test]
    fn gamebuds_take_the_lower_bud_out_of_the_case() {
        assert_eq!(
            decode_gamebuds(0x230A, &reply(&[(3, 0x03), (4, 0x03), (5, 80), (6, 60)], 128)),
            Some(Outcome::Level { percent: 60, charging: false })
        );
        assert_eq!(
            decode_gamebuds(0x230A, &reply(&[(3, 0x03), (4, 0x02), (5, 80), (6, 0)], 128)),
            Some(Outcome::Level { percent: 80, charging: false }),
            "a docked bud reads 0 and is ignored"
        );
        assert_eq!(decode_gamebuds(0x230A, &reply(&[(3, 0x02), (4, 0x02)], 128)), Some(Outcome::Offline));
    }

    #[test]
    fn nova_7_knows_old_and_new_firmware() {
        let r = reply(&[(2, 3), (3, 0x03)], 128);
        assert_eq!(decode_nova_7(0x2202, &r), Some(Outcome::Level { percent: 75, charging: false }));
        let r = reply(&[(2, 63), (3, 0x01)], 128);
        assert_eq!(decode_nova_7(0x227E, &r), Some(Outcome::Level { percent: 63, charging: true }));
        assert_eq!(decode_nova_7(0x227E, &reply(&[(2, 63), (3, 0x00)], 128)), Some(Outcome::Offline));
    }

    #[test]
    fn nova_pro_reads_eighths_and_needs_a_full_reply() {
        assert_eq!(
            decode_nova_pro(0x12E0, &reply(&[(6, 4), (15, 0x08)], 128)),
            Some(Outcome::Level { percent: 50, charging: false })
        );
        assert_eq!(decode_nova_pro(0x12E0, &reply(&[(15, 0x01)], 128)), Some(Outcome::Offline));
        assert_eq!(decode_nova_pro(0x12E0, &reply(&[], 8)), None);
    }

    #[test]
    fn pro_wireless_checks_presence_first() {
        assert_eq!(
            decode_pro_wireless(0x1290, &[vec![0x01, 0x00], vec![2]]),
            Some(Outcome::Level { percent: 50, charging: false })
        );
        assert_eq!(decode_pro_wireless(0x1290, &[vec![0x02, 0x00], vec![2]]), Some(Outcome::Offline));
    }

    #[test]
    fn no_product_id_is_claimed_twice() {
        let mut seen = std::collections::HashSet::new();
        for model in MODELS {
            for pid in model.product_ids {
                assert!(seen.insert(pid), "{pid:#06x} appears twice");
            }
        }
    }
}
