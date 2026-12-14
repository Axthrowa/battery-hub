// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Corsair wireless headsets (VID 0x1B1C): the Void / HS family, Virtuoso
//! XT and SE, and the newer receivers (Void Wireless V2, Virtuoso MAX,
//! HS80 MAX). Battery queries only; see `known` for the engine.

use super::known::{self, flush, no_decode, receive, send, Exchange, Model, Outcome, READ_TIMEOUT_MS};
use super::{DeviceKind, DeviceReading};
use hidapi::DeviceInfo;
use super::hid::HidDevice;

pub const CORSAIR_VID: u16 = 0x1B1C;

/// Void / HS family: `C9 64` answers `[64, 00, level | mic-up, B1, status]`,
/// status 0 = off, 1 normal, 2 low, 4/5 charging.
fn decode_void(_: u16, r: &[Vec<u8>]) -> Option<Outcome> {
    let reply = r.first()?;
    let (level, status) = (*reply.get(2)?, *reply.get(4)?);
    match status {
        0 => Some(Outcome::Offline),
        1 | 2 | 4 | 5 => Some(Outcome::Level { percent: (level & 0x7F).min(100), charging: matches!(status, 4 | 5) }),
        _ => None,
    }
}

/// Virtuoso XT / SE: `02 00`, then the first input report with ID `01`
/// (volume events may come first): status at 1 (`00` = off), percent at 2.
fn virtuoso(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    flush(dev);
    send(dev, &[0x02, 0x00], 0)?;
    for _ in 0..8 {
        let reply = receive(dev, 64)?;
        if reply.first() != Some(&0x01) {
            continue;
        }
        let (status, level) = (*reply.get(1)?, *reply.get(2)?);
        if status == 0x00 {
            return Some(Outcome::Offline);
        }
        return (level <= 100).then_some(Outcome::Level { percent: level, charging: false });
    }
    None
}

const RECEIVER: u8 = 0x08;
const HEADSET: u8 = 0x09;
const V2_WRITE_LEN: usize = 65;

/// Void Wireless V2 / Virtuoso MAX / HS80 MAX: wake the receiver and the
/// headset with heartbeats (without switching them to software mode, which
/// would pop the audio), then ask for the battery, a value of 1–1000 at
/// bytes 4–5. The receiver sometimes answers with the paired headset's ID
/// instead, so an out-of-range value is asked again, a few times.
fn void_v2(dev: &HidDevice, _: &DeviceInfo) -> Option<Outcome> {
    send(dev, &[0x00, 0x02, RECEIVER, 0x02, 0x13], V2_WRITE_LEN)?;
    send(dev, &[0x00, 0x02, RECEIVER, 0x02, 0x12], V2_WRITE_LEN)?;
    flush(dev);
    send(dev, &[0x00, 0x02, HEADSET, 0x02, 0x12], V2_WRITE_LEN)?;
    let mut heartbeat = [0u8; 64];
    if !matches!(dev.read_timeout(&mut heartbeat, READ_TIMEOUT_MS), Ok(n) if n > 0) {
        return Some(Outcome::Offline);
    }
    flush(dev);
    for _ in 0..4 {
        send(dev, &[0x00, 0x02, HEADSET, 0x02, 0x0F], V2_WRITE_LEN)?;
        let reply = receive(dev, 64)?;
        let value = u16::from_le_bytes([*reply.get(4)?, *reply.get(5)?]);
        if (1..=1000).contains(&value) {
            return Some(Outcome::Level { percent: (value / 10) as u8, charging: false });
        }
    }
    None
}

const fn headset(
    product_ids: &'static [u16],
    name: &'static str,
    interface: i32,
    usage_page: Option<u16>,
    exchanges: &'static [Exchange],
    decode: fn(u16, &[Vec<u8>]) -> Option<Outcome>,
    custom: Option<fn(&HidDevice, &DeviceInfo) -> Option<Outcome>>,
) -> Model {
    Model {
        vendor_id: CORSAIR_VID,
        product_ids,
        name,
        brand: "corsair",
        kind: DeviceKind::Headset,
        interface: Some(interface),
        usage_page,
        exchanges,
        decode,
        custom,
    }
}

pub const MODELS: &[Model] = &[
    headset(
        &[
            0x1B27, 0x0A14, 0x0A16, 0x0A17, 0x0A1D, 0x0A1A, 0x1B2A, 0x1B23, 0x1B29, 0x0A55, 0x0A51, 0x0A52, 0x0A38,
            0x0A4F, 0x0A2B, 0x0A75, 0x0A56,
        ],
        "Corsair Wireless Headset",
        3,
        Some(0xFFC5),
        &[Exchange { request: &[0xC9, 0x64], pad_to: 0, reply_len: 5 }],
        decode_void,
        None,
    ),
    headset(&[0x0A64, 0x0A62, 0x0A3E, 0x0A3D], "Corsair Virtuoso", 3, Some(0xFF42), &[], no_decode, Some(virtuoso)),
    headset(&[0x2A08, 0x2A02, 0x0A97], "Corsair Wireless Headset", 4, None, &[], no_decode, Some(void_v2)),
];

pub fn read_all() -> Vec<DeviceReading> {
    known::read(MODELS)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn void_reads_level_mic_flag_and_status() {
        let r = |level, status| vec![vec![100, 0, level, 177, status]];
        assert_eq!(decode_void(0x0A14, &r(0x80 | 64, 1)), Some(Outcome::Level { percent: 64, charging: false }));
        assert_eq!(decode_void(0x0A14, &r(40, 5)), Some(Outcome::Level { percent: 40, charging: true }));
        assert_eq!(decode_void(0x0A14, &r(40, 0)), Some(Outcome::Offline));
        assert_eq!(decode_void(0x0A14, &r(40, 9)), None, "an unknown status is no reading");
    }
}
