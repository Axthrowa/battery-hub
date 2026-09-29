// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Sensor settings of Logitech mice over HID++ 2.0.
//!
//! DPI lives in `0x2202` Extended Adjustable DPI (X, Y and lift-off in one
//! call) or, on older mice, `0x2201` Adjustable DPI. The report rate lives in
//! `0x8061` Extended Adjustable Report Rate (indices up to 8 kHz) or `0x8060`
//! Report Rate (milliseconds). HID++ values are big-endian.
//!
//! A mouse running an onboard profile (`0x8100`, mode 1) takes DPI and rate
//! from that profile; host writes only stick in host mode (2), so a write
//! switches the mouse to host mode first. Values in host mode are not stored
//! on the mouse, which is why the caller remembers and re-applies them.

use super::logitech::{drain, read_matching_as, write_msg, LONG_ID, LONG_LEN};
use super::mouse::{compress, MouseChange, MouseConfig};
use hidapi::HidDevice;

const FEAT_ADJUSTABLE_DPI: u16 = 0x2201;
const FEAT_EXTENDED_DPI: u16 = 0x2202;
const FEAT_REPORT_RATE: u16 = 0x8060;
const FEAT_EXTENDED_REPORT_RATE: u16 = 0x8061;
const FEAT_ONBOARD_PROFILES: u16 = 0x8100;

const ONBOARD_MODE_HOST: u8 = 2;

/// Software id for these calls, distinct from the battery reader's, so no
/// reply meant for another caller (or another program) is taken for ours.
const SW_ID: u8 = 0x0B;

/// `0x8061` rate indices, in Hz.
const EXTENDED_RATES: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

/// How many DPI list pages are read before giving up on a terminator.
const MAX_DPI_PAGES: u8 = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DpiFeature {
    Adjustable(u8),
    Extended(u8),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RateFeature {
    Milliseconds(u8),
    Extended(u8),
}

/// Where a mouse keeps each setting and what it accepts. Neither changes while
/// the mouse is paired, so this is looked up once per device slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Features {
    dpi: Option<DpiFeature>,
    rate: Option<RateFeature>,
    onboard: Option<u8>,
    dpi_ranges: Vec<[u16; 3]>,
    polling_choices: Vec<u16>,
}

impl Features {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none() && self.rate.is_none()
    }
}

/// One HID++ 2.0 call; returns the parameter bytes of the reply.
fn call(dev: &HidDevice, index: u8, feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = index;
    msg[2] = feature;
    msg[3] = (function << 4) | SW_ID;
    msg[4..4 + params.len()].copy_from_slice(params);
    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching_as(dev, LONG_ID, index, feature, msg[3], 700)?;
    body.get(3..).map(<[u8]>::to_vec)
}

fn be16(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_be_bytes([*bytes.get(at)?, *bytes.get(at + 1)?]))
}

/// A DPI list is values, where `0xE000 | step` followed by an upper bound
/// fills in everything from the previous value to that bound, ending at zero.
fn decode_dpi_list(bytes: &[u8]) -> Vec<u16> {
    let mut list: Vec<u16> = Vec::new();
    let mut at = 0;
    while let Some(value) = be16(bytes, at) {
        if value == 0 {
            break;
        }
        if value >> 13 == 0b111 {
            let step = value & 0x1FFF;
            let (Some(last), Some(&from)) = (be16(bytes, at + 2), list.last()) else {
                break;
            };
            if step == 0 || last <= from {
                break;
            }
            let mut next = from.saturating_add(step);
            while next <= last {
                list.push(next);
                next = match next.checked_add(step) {
                    Some(n) => n,
                    None => break,
                };
            }
            at += 4;
        } else {
            list.push(value);
            at += 2;
        }
    }
    list
}

fn dpi_choices(dev: &HidDevice, index: u8, feature: DpiFeature) -> Vec<u16> {
    let mut bytes = Vec::new();
    match feature {
        DpiFeature::Adjustable(f) => {
            if let Some(reply) = call(dev, index, f, 1, &[0]) {
                bytes.extend_from_slice(reply.get(1..).unwrap_or_default());
            }
        }
        DpiFeature::Extended(f) => {
            for page in 0..MAX_DPI_PAGES {
                let Some(reply) = call(dev, index, f, 2, &[0, 0, page]) else {
                    break;
                };
                bytes.extend_from_slice(reply.get(3..).unwrap_or_default());
                if bytes.ends_with(&[0, 0]) {
                    break;
                }
            }
        }
    }
    decode_dpi_list(&bytes)
}

fn rate_choices(dev: &HidDevice, index: u8, feature: RateFeature) -> Vec<u16> {
    match feature {
        RateFeature::Extended(f) => call(dev, index, f, 1, &[])
            .and_then(|reply| be16(&reply, 0))
            .map(|flags| {
                EXTENDED_RATES
                    .iter()
                    .enumerate()
                    .filter(|(bit, _)| flags & (1 << bit) != 0)
                    .map(|(_, hz)| *hz)
                    .collect()
            })
            .unwrap_or_default(),
        RateFeature::Milliseconds(f) => call(dev, index, f, 0, &[])
            .and_then(|reply| reply.first().copied())
            .map(|flags| {
                let mut rates: Vec<u16> = (0..8u16)
                    .filter(|bit| flags & (1 << bit) != 0)
                    .map(|bit| 1000 / (bit + 1))
                    .collect();
                rates.sort_unstable();
                rates
            })
            .unwrap_or_default(),
    }
}

/// Look up where the settings live. An empty result means the device has no
/// adjustable sensor (a keyboard, a headset) and is not asked again.
pub fn features(dev: &HidDevice, index: u8) -> Features {
    // Root feature (index 0), function 0: which index carries `id`, if any.
    let find = |id: u16| {
        call(dev, index, 0x00, 0, &id.to_be_bytes())
            .and_then(|reply| reply.first().copied())
            .filter(|found| *found != 0)
    };
    let dpi = find(FEAT_EXTENDED_DPI)
        .map(DpiFeature::Extended)
        .or_else(|| find(FEAT_ADJUSTABLE_DPI).map(DpiFeature::Adjustable));
    let rate = find(FEAT_EXTENDED_REPORT_RATE)
        .map(RateFeature::Extended)
        .or_else(|| find(FEAT_REPORT_RATE).map(RateFeature::Milliseconds));
    if dpi.is_none() && rate.is_none() {
        return Features::default();
    }
    Features {
        dpi,
        rate,
        onboard: find(FEAT_ONBOARD_PROFILES),
        dpi_ranges: dpi.map(|f| compress(&dpi_choices(dev, index, f))).unwrap_or_default(),
        polling_choices: rate.map(|f| rate_choices(dev, index, f)).unwrap_or_default(),
    }
}

/// Current X DPI and, for `0x2202`, the Y value and lift-off byte.
fn current_dpi(dev: &HidDevice, index: u8, feature: DpiFeature) -> Option<(u16, u16, u8)> {
    let (f, function) = match feature {
        DpiFeature::Adjustable(f) => (f, 2),
        DpiFeature::Extended(f) => (f, 5),
    };
    let reply = call(dev, index, f, function, &[0])?;
    // Zero means "the default", which follows in the next two bytes.
    let pick = |at: usize| be16(&reply, at).filter(|v| *v != 0).or_else(|| be16(&reply, at + 2));
    let x = pick(1).filter(|v| *v != 0)?;
    match feature {
        DpiFeature::Adjustable(_) => Some((x, x, 0)),
        DpiFeature::Extended(_) => Some((x, pick(5).unwrap_or(x), reply.get(9).copied().unwrap_or(0))),
    }
}

fn current_rate(dev: &HidDevice, index: u8, feature: RateFeature) -> Option<u16> {
    match feature {
        RateFeature::Extended(f) => {
            let code = *call(dev, index, f, 2, &[])?.first()?;
            EXTENDED_RATES.get(usize::from(code)).copied()
        }
        RateFeature::Milliseconds(f) => {
            let ms = *call(dev, index, f, 1, &[])?.first()?;
            (ms > 0).then(|| 1000 / u16::from(ms))
        }
    }
}

pub fn target(product_id: u16, index: u8) -> String {
    format!("logitech:{product_id:04x}:{index}")
}

pub fn read_config(dev: &HidDevice, index: u8, product_id: u16, features: &Features) -> Option<MouseConfig> {
    if features.is_empty() {
        return None;
    }
    let dpi = features.dpi.and_then(|f| current_dpi(dev, index, f)).map(|(x, _, _)| x);
    let polling_hz = features.rate.and_then(|f| current_rate(dev, index, f));
    if dpi.is_none() && polling_hz.is_none() {
        return None;
    }
    Some(MouseConfig {
        target: target(product_id, index),
        dpi,
        stage: None,
        stages: Vec::new(),
        dpi_ranges: if dpi.is_some() { features.dpi_ranges.clone() } else { Vec::new() },
        polling_hz,
        polling_choices: if polling_hz.is_some() { features.polling_choices.clone() } else { Vec::new() },
        volatile: features.onboard.is_some(),
        verified: true,
    })
}

/// Move an onboard-profile mouse to host mode, where written values take effect.
fn ensure_host_mode(dev: &HidDevice, index: u8, features: &Features) -> Result<(), String> {
    let Some(f) = features.onboard else {
        return Ok(());
    };
    let mode = call(dev, index, f, 2, &[]).and_then(|reply| reply.first().copied());
    if mode == Some(ONBOARD_MODE_HOST) {
        return Ok(());
    }
    call(dev, index, f, 1, &[ONBOARD_MODE_HOST])
        .map(|_| ())
        .ok_or_else(|| "the mouse refused host mode".into())
}

pub fn write(dev: &HidDevice, index: u8, features: &Features, change: &MouseChange) -> Result<(), String> {
    ensure_host_mode(dev, index, features)?;
    if let Some(dpi) = change.dpi {
        let feature = features.dpi.ok_or("this mouse has no adjustable DPI")?;
        let [hi, lo] = dpi.to_be_bytes();
        let sent = match feature {
            DpiFeature::Adjustable(f) => call(dev, index, f, 3, &[0, hi, lo]),
            DpiFeature::Extended(f) => {
                let (_, _, lod) = current_dpi(dev, index, feature).ok_or("the mouse did not answer")?;
                call(dev, index, f, 6, &[0, hi, lo, hi, lo, lod])
            }
        };
        sent.ok_or("the DPI was refused")?;
    }
    if let Some(hz) = change.polling_hz {
        let feature = features.rate.ok_or("this mouse has no adjustable report rate")?;
        let sent = match feature {
            RateFeature::Extended(f) => {
                let code = EXTENDED_RATES.iter().position(|r| *r == hz).ok_or("unsupported rate")?;
                call(dev, index, f, 3, &[code as u8])
            }
            RateFeature::Milliseconds(f) => {
                if hz == 0 || 1000 % hz != 0 {
                    return Err("unsupported rate".into());
                }
                call(dev, index, f, 2, &[(1000 / hz) as u8])
            }
        };
        sent.ok_or("the report rate was refused")?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpi_list_expands_step_ranges() {
        // 100, then every 50 up to 300, then 400, end.
        let bytes = [0x00, 0x64, 0xE0, 0x32, 0x01, 0x2C, 0x01, 0x90, 0x00, 0x00];
        assert_eq!(decode_dpi_list(&bytes), vec![100, 150, 200, 250, 300, 400]);
    }

    #[test]
    fn dpi_list_refuses_a_range_with_nothing_before_it() {
        assert_eq!(decode_dpi_list(&[0xE0, 0x32, 0x01, 0x2C]), Vec::<u16>::new());
    }
}
