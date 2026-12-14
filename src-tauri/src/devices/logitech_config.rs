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
use super::mouse::{compress, AnalogButton, AnalogChange, MouseChange, MouseConfig};
use super::hid::HidDevice;

const FEAT_FEATURE_SET: u16 = 0x0001;
/// Device Firmware Information: entity count, then each entity's firmware.
const FEAT_FIRMWARE_INFO: u16 = 0x0003;
const FEAT_ADJUSTABLE_DPI: u16 = 0x2201;
const FEAT_EXTENDED_DPI: u16 = 0x2202;
const FEAT_REPORT_RATE: u16 = 0x8060;
const FEAT_EXTENDED_REPORT_RATE: u16 = 0x8061;
const FEAT_ONBOARD_PROFILES: u16 = 0x8100;
const FEAT_ANALOG_BUTTONS: u16 = 0x1B0C;

/// The firmware reports three analog buttons; only left and right are the
/// user's to tune.
const ANALOG_USER_BUTTONS: u8 = 2;

const ONBOARD_MODE_HOST: u8 = 2;

/// Software id for these calls, distinct from the battery reader's, so no
/// reply meant for another caller (or another program) is taken for ours.
const SW_ID: u8 = 0x0B;

/// `0x8061` rate indices, in Hz.
const EXTENDED_RATES: [u16; 7] = [125, 250, 500, 1000, 2000, 4000, 8000];

/// `0x8061` keeps one rate per connection: 0 on the cable, 1 on the receiver.
/// Reading without naming it returns the cable's rate, which is how a rate
/// written over the air first seemed not to have taken.
fn connection(index: u8) -> u8 {
    if index == 0xFF {
        0
    } else {
        1
    }
}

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

/// `0x1B0C` Analog Buttons (HITS): its index and what it reports it can do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Analog {
    feature: u8,
    buttons: u8,
    max_actuation: u8,
    max_rapid_trigger: u8,
    max_haptics: u8,
}

/// Where a mouse keeps each setting and what it accepts. Neither changes while
/// the mouse is paired, so this is looked up once per device slot.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Features {
    dpi: Option<DpiFeature>,
    rate: Option<RateFeature>,
    onboard: Option<u8>,
    analog: Option<Analog>,
    dpi_ranges: Vec<[u16; 3]>,
    polling_choices: Vec<u16>,
    /// The main firmware, as the device reports it ("RQM 68.01.B0012").
    pub firmware: Option<String>,
}

/// One `0x0003` getFwInfo reply as text: the entity type (0 = the main
/// application firmware), a three-letter prefix, BCD number and revision,
/// and a build. Anything else (bootloader, hardware) gives `None`.
pub fn format_firmware(info: &[u8]) -> Option<String> {
    let [kind, p0, p1, p2, major, minor, build_hi, build_lo, ..] = *info else {
        return None;
    };
    if kind & 0x0F != 0 {
        return None;
    }
    let prefix: String = [p0, p1, p2].iter().map(|&b| b as char).collect();
    if !prefix.chars().all(|c| c.is_ascii_alphanumeric() || c == ' ') {
        return None;
    }
    let version = format!("{major:02X}.{minor:02X}");
    let build = u16::from_be_bytes([build_hi, build_lo]);
    let prefix = prefix.trim();
    Some(match (prefix.is_empty(), build) {
        (true, 0) => version,
        (true, _) => format!("{version}.B{build:04X}"),
        (false, 0) => format!("{prefix} {version}"),
        (false, _) => format!("{prefix} {version}.B{build:04X}"),
    })
}

/// The main firmware of the device at `index`, read once with the features.
fn firmware_version(dev: &HidDevice, index: u8, feature: u8) -> Option<String> {
    let count = *call(dev, index, feature, 0, &[])?.first()?;
    (0..count.min(8)).find_map(|entity| format_firmware(&call(dev, index, feature, 1, &[entity])?))
}

impl Features {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none() && self.rate.is_none() && self.analog.is_none()
    }
}

/// One HID++ 2.0 call; returns the parameter bytes of the reply.
fn call(dev: &HidDevice, index: u8, feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = index;
    msg[2] = feature;
    msg[3] = (function << 4) | SW_ID;
    for (slot, byte) in msg.iter_mut().skip(4).zip(params) {
        *slot = *byte;
    }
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
        RateFeature::Extended(f) => call(dev, index, f, 1, &[connection(index)])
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
    // Root feature (index 0), function 0: which index carries `id`. A late
    // reply to an earlier lookup looks exactly like an answer, so every index
    // is confirmed against the mouse's own list (FeatureSet 0x0001, function
    // 1: the ID at an index) before anything is ever written to it.
    let lookup = |id: u16| {
        call(dev, index, 0x00, 0, &id.to_be_bytes())
            .and_then(|reply| reply.first().copied())
            .filter(|found| *found != 0)
    };
    let feature_set = lookup(FEAT_FEATURE_SET).filter(|&set| {
        call(dev, index, set, 1, &[set]).and_then(|reply| be16(&reply, 0)) == Some(FEAT_FEATURE_SET)
    });
    let Some(feature_set) = feature_set else {
        return Features::default();
    };
    let find = |id: u16| {
        lookup(id).filter(|&found| call(dev, index, feature_set, 1, &[found]).and_then(|reply| be16(&reply, 0)) == Some(id))
    };
    let firmware = find(FEAT_FIRMWARE_INFO).and_then(|feature| firmware_version(dev, index, feature));
    let dpi = find(FEAT_EXTENDED_DPI)
        .map(DpiFeature::Extended)
        .or_else(|| find(FEAT_ADJUSTABLE_DPI).map(DpiFeature::Adjustable));
    let rate = find(FEAT_EXTENDED_REPORT_RATE)
        .map(RateFeature::Extended)
        .or_else(|| find(FEAT_REPORT_RATE).map(RateFeature::Milliseconds));
    // Capabilities: [flags, buttons, max actuation << 2, max rapid trigger << 2,
    // max haptics << 2]. A zero maximum falls back to the documented default.
    let analog = find(FEAT_ANALOG_BUTTONS).and_then(|feature| {
        let caps = call(dev, index, feature, 0, &[])?;
        let max = |at: usize, default: u8| caps.get(at).map(|b| b >> 2).filter(|v| *v > 0).unwrap_or(default);
        let buttons = (*caps.get(1)?).min(ANALOG_USER_BUTTONS);
        (buttons > 0).then(|| Analog {
            feature,
            buttons,
            max_actuation: max(2, 10),
            max_rapid_trigger: max(3, 5),
            max_haptics: max(4, 5),
        })
    });
    if dpi.is_none() && rate.is_none() && analog.is_none() {
        return Features {
            firmware,
            ..Features::default()
        };
    }
    Features {
        dpi,
        rate,
        analog,
        onboard: find(FEAT_ONBOARD_PROFILES),
        dpi_ranges: dpi.map(|f| compress(&dpi_choices(dev, index, f))).unwrap_or_default(),
        polling_choices: rate.map(|f| rate_choices(dev, index, f)).unwrap_or_default(),
        firmware,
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
            let code = *call(dev, index, f, 2, &[connection(index)])?.first()?;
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
    let buttons = features.analog.map(|a| analog_buttons(dev, index, &a)).unwrap_or_default();
    if dpi.is_none() && polling_hz.is_none() && buttons.is_empty() {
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
        buttons,
    })
}

/// One analog button's raw tuning: `[button, actuation, rapid trigger,
/// haptics]`, each value packed in bits 7..2.
fn analog_raw(dev: &HidDevice, index: u8, analog: &Analog, button: u8) -> Option<[u8; 3]> {
    let reply = call(dev, index, analog.feature, 2, &[button])?;
    if reply.first() != Some(&button) {
        return None;
    }
    Some([*reply.get(1)?, *reply.get(2)?, *reply.get(3)?])
}

/// All user buttons, or none: a partial read would hide a button from the
/// window rather than say it could not be read.
fn analog_buttons(dev: &HidDevice, index: u8, analog: &Analog) -> Vec<AnalogButton> {
    (0..analog.buttons)
        .map(|button| {
            analog_raw(dev, index, analog, button).map(|[act, rt, hap]| AnalogButton {
                actuation: act >> 2,
                rapid_trigger: rt >> 2,
                haptics: hap >> 2,
                max_actuation: analog.max_actuation,
                max_rapid_trigger: analog.max_rapid_trigger,
                max_haptics: analog.max_haptics,
            })
        })
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default()
}

/// The write frame for one analog button, from its current raw bytes. Bit 0
/// of the rapid-trigger byte belongs to the firmware and is carried over;
/// every other low bit must be zero or the mouse rejects the write.
fn analog_frame(button: u8, current: [u8; 3], change: &AnalogChange) -> [u8; 4] {
    let pack = |value: u8| (value & 0x3F) << 2;
    let [act, rt, hap] = current;
    [
        button,
        change.actuation.map(pack).unwrap_or(act & 0xFC),
        change.rapid_trigger.map(pack).unwrap_or(rt & 0xFC) | (rt & 0x01),
        change.haptics.map(pack).unwrap_or(hap & 0xFC),
    ]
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
    if let Some(button) = &change.button {
        let analog = features.analog.ok_or("this mouse has no analog buttons")?;
        let current = analog_raw(dev, index, &analog, button.index).ok_or("the mouse did not answer")?;
        call(dev, index, analog.feature, 1, &analog_frame(button.index, current, button))
            .ok_or("the button setting was refused")?;
    }
    if !change.touches_sensor() {
        return Ok(());
    }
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
    #[test]
    fn no_panic_on_any_reply() {
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = format_firmware(&input);
            let _ = decode_dpi_list(&input);
            let _ = be16(&input, input.len().saturating_sub(1));
            let _ = be16(&input, usize::MAX);
        }
    }

    use super::*;

    #[test]
    fn firmware_info_reads_as_logitech_writes_it() {
        // Type 0 (application), "RQM", 68.01, build 0x0012.
        let info = [0x00, b'R', b'Q', b'M', 0x68, 0x01, 0x00, 0x12, 0x01, 0xC5, 0x4D];
        assert_eq!(format_firmware(&info).as_deref(), Some("RQM 68.01.B0012"));
        let no_build = [0x00, b'U', b'1', b' ', 0x12, 0x05, 0x00, 0x00];
        assert_eq!(format_firmware(&no_build).as_deref(), Some("U1 12.05"));
        // The bootloader or hardware entity is not the firmware a card shows.
        assert_eq!(format_firmware(&[0x01, b'B', b'O', b'T', 1, 2, 0, 0]), None);
        assert_eq!(format_firmware(&[0x00, 0xFF, 0x00, 0x01, 1, 2, 0, 0]), None, "not text");
        assert_eq!(format_firmware(&[0x00, b'R']), None, "short");
    }

    #[test]
    fn analog_frame_packs_values_and_keeps_the_firmware_bit() {
        // actuation 5, rapid trigger 3 with the firmware flag set, haptics 2
        let current = [5 << 2, (3 << 2) | 1, 2 << 2];
        let change = AnalogChange { index: 1, actuation: Some(7), rapid_trigger: None, haptics: Some(0) };
        assert_eq!(analog_frame(1, current, &change), [1, 7 << 2, (3 << 2) | 1, 0]);
        let change = AnalogChange { index: 0, rapid_trigger: Some(4), ..Default::default() };
        assert_eq!(analog_frame(0, current, &change), [0, 5 << 2, (4 << 2) | 1, 2 << 2]);
        // Stray low bits in what the mouse reported are not echoed back.
        assert_eq!(analog_frame(0, [0x17, 0x0E, 0x0B], &AnalogChange::default()), [0, 0x14, 0x0C, 0x08]);
    }

    #[test]
    fn connection_follows_the_device_slot() {
        assert_eq!(connection(0xFF), 0, "cable");
        assert_eq!(connection(1), 1, "receiver slot");
    }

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
