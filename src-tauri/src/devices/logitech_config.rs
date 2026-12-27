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

use super::logitech::{read_answer_as, write_msg, LONG_ID, LONG_LEN};
use super::mouse::{compress, AnalogButton, AnalogChange, MouseChange, MouseConfig, NO_ONBOARD_MODE};
use super::hid::{drain, HidDevice};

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

const ONBOARD_MODE_ONBOARD: u8 = 1;
const ONBOARD_MODE_HOST: u8 = 2;

pub const TABLE_CHANGED: &str = "the mouse's feature table changed; try again";
const NO_ANSWER: &str = "the mouse did not answer";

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
    pub onboard: Option<u8>,
    analog: Option<Analog>,
    dpi_ranges: Vec<[u16; 3]>,
    polling_choices: Vec<u16>,
    /// The main firmware, as the device reports it ("RQM 68.01.B0012").
    pub firmware: Option<String>,
    /// Firmware, analog limits or a list went unanswered and is missing or
    /// short here. Every index is known all the same.
    pub incomplete: bool,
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
fn firmware_version(dev: &HidDevice, index: u8, feature: u8) -> Result<Option<String>, &'static str> {
    dev.hide_unit_id(index, feature);
    let count = ask(dev, index, feature, 0, &[])?.and_then(|reply| reply.first().copied()).unwrap_or(0);
    for entity in 0..count.min(8) {
        let version = ask(dev, index, feature, 1, &[entity])?.and_then(|info| format_firmware(&info));
        if version.is_some() {
            return Ok(version);
        }
    }
    Ok(None)
}

impl Features {
    pub fn is_empty(&self) -> bool {
        self.dpi.is_none() && self.rate.is_none() && self.analog.is_none_or(|analog| analog.buttons == 0)
    }

    /// Whether these were learned from a different mouse than `other`. Indices
    /// are always known; the rest counts only if both are complete.
    pub fn is_other_mouse(&self, other: &Features) -> bool {
        self.places() != other.places() || (!self.incomplete && !other.incomplete && self != other)
    }

    /// Where each setting lives, as (feature ID, index).
    fn places(&self) -> [Option<(u16, u8)>; 4] {
        [
            self.dpi.map(|feature| match feature {
                DpiFeature::Adjustable(f) => (FEAT_ADJUSTABLE_DPI, f),
                DpiFeature::Extended(f) => (FEAT_EXTENDED_DPI, f),
            }),
            self.rate.map(|feature| match feature {
                RateFeature::Milliseconds(f) => (FEAT_REPORT_RATE, f),
                RateFeature::Extended(f) => (FEAT_EXTENDED_REPORT_RATE, f),
            }),
            self.onboard.map(|f| (FEAT_ONBOARD_PROFILES, f)),
            self.analog.map(|analog| (FEAT_ANALOG_BUTTONS, analog.feature)),
        ]
    }
}

/// One HID++ 2.0 call; returns the parameter bytes of the reply, `None` when
/// the mouse refused it and `NO_ANSWER` when nothing came back.
fn ask(dev: &HidDevice, index: u8, feature: u8, function: u8, params: &[u8]) -> Result<Option<Vec<u8>>, &'static str> {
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
        return Err(NO_ANSWER);
    }
    let answer = read_answer_as(dev, LONG_ID, index, feature, msg[3], 700).map_err(|()| NO_ANSWER)?;
    Ok(answer.and_then(|body| body.get(3..).map(<[u8]>::to_vec)))
}

/// `ask` where a refusal and no answer come to the same.
fn call(dev: &HidDevice, index: u8, feature: u8, function: u8, params: &[u8]) -> Option<Vec<u8>> {
    ask(dev, index, feature, function, params).ok().flatten()
}

/// Root feature (index 0), function 0: which index carries `id`, 0 for none.
fn locate(dev: &HidDevice, index: u8, id: u16) -> Result<u8, &'static str> {
    Ok(ask(dev, index, 0x00, 0, &id.to_be_bytes())?.and_then(|reply| reply.first().copied()).unwrap_or(0))
}

/// Whether the mouse still keeps every feature where it was learned. Indices
/// differ per device, so remembered ones are asked for again before they are
/// used: on another mouse each is an unrelated feature, where even the number
/// of a read can be a setter. `TABLE_CHANGED` is the mouse saying otherwise;
/// silence is `NO_ANSWER`.
pub fn confirm(dev: &HidDevice, index: u8, features: &Features) -> Result<(), &'static str> {
    for (id, at) in features.places().into_iter().flatten() {
        if locate(dev, index, id)? != at {
            return Err(TABLE_CHANGED);
        }
    }
    Ok(())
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

/// The value of a read the settings can do without: silence leaves it empty
/// and the features incomplete.
fn optional<T: Default>(read: Result<T, &'static str>, incomplete: &mut bool) -> T {
    read.unwrap_or_else(|_| {
        *incomplete = true;
        T::default()
    })
}

fn dpi_choices(dev: &HidDevice, index: u8, feature: DpiFeature, incomplete: &mut bool) -> Vec<u16> {
    let mut bytes = Vec::new();
    match feature {
        DpiFeature::Adjustable(f) => {
            if let Some(reply) = optional(ask(dev, index, f, 1, &[0]), incomplete) {
                bytes.extend_from_slice(reply.get(1..).unwrap_or_default());
            }
        }
        DpiFeature::Extended(f) => {
            for page in 0..MAX_DPI_PAGES {
                let Some(reply) = optional(ask(dev, index, f, 2, &[0, 0, page]), incomplete) else {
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

fn rate_choices(dev: &HidDevice, index: u8, feature: RateFeature) -> Result<Vec<u16>, &'static str> {
    Ok(match feature {
        RateFeature::Extended(f) => ask(dev, index, f, 1, &[connection(index)])?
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
        RateFeature::Milliseconds(f) => ask(dev, index, f, 0, &[])?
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
    })
}

/// Capabilities: [flags, buttons, max actuation << 2, max rapid trigger << 2,
/// max haptics << 2]. A zero maximum falls back to the documented default.
/// Without an answer there are no buttons to show or change, but the index
/// is still known.
fn analog_limits(dev: &HidDevice, index: u8, feature: u8, incomplete: &mut bool) -> Analog {
    let caps = optional(ask(dev, index, feature, 0, &[]), incomplete).unwrap_or_default();
    let max = |at: usize, default: u8| caps.get(at).map(|b| b >> 2).filter(|v| *v > 0).unwrap_or(default);
    Analog {
        feature,
        buttons: caps.get(1).copied().unwrap_or(0).min(ANALOG_USER_BUTTONS),
        max_actuation: max(2, 10),
        max_rapid_trigger: max(3, 5),
        max_haptics: max(4, 5),
    }
}

/// Look up where the settings live. An empty result means the device has no
/// adjustable sensor (a keyboard, a headset) and is not asked again. A lookup
/// left unanswered is an error for the whole, so a feature is never missing by
/// accident; the reads after it only leave the result `incomplete`.
pub fn features(dev: &HidDevice, index: u8) -> Result<Features, &'static str> {
    // A late reply to an earlier lookup looks exactly like an answer, so every
    // index is confirmed against the mouse's own list (FeatureSet 0x0001,
    // function 1: the ID at an index) before anything is ever written to it.
    let feature_set = locate(dev, index, FEAT_FEATURE_SET)?;
    let listed = |id: u16, at: u8| -> Result<bool, &'static str> {
        Ok(at != 0 && ask(dev, index, feature_set, 1, &[at])?.and_then(|reply| be16(&reply, 0)) == Some(id))
    };
    if !listed(FEAT_FEATURE_SET, feature_set)? {
        return Ok(Features::default());
    }
    let find = |id: u16| -> Result<Option<u8>, &'static str> {
        let found = locate(dev, index, id)?;
        Ok(listed(id, found)?.then_some(found))
    };
    let mut incomplete = false;
    let firmware = match find(FEAT_FIRMWARE_INFO)? {
        Some(feature) => optional(firmware_version(dev, index, feature), &mut incomplete),
        None => None,
    };
    let dpi = match find(FEAT_EXTENDED_DPI)? {
        Some(f) => Some(DpiFeature::Extended(f)),
        None => find(FEAT_ADJUSTABLE_DPI)?.map(DpiFeature::Adjustable),
    };
    let rate = match find(FEAT_EXTENDED_REPORT_RATE)? {
        Some(f) => Some(RateFeature::Extended(f)),
        None => find(FEAT_REPORT_RATE)?.map(RateFeature::Milliseconds),
    };
    let analog = find(FEAT_ANALOG_BUTTONS)?.map(|feature| analog_limits(dev, index, feature, &mut incomplete));
    if dpi.is_none() && rate.is_none() && analog.is_none() {
        return Ok(Features {
            firmware,
            incomplete,
            ..Features::default()
        });
    }
    Ok(Features {
        dpi,
        rate,
        analog,
        onboard: find(FEAT_ONBOARD_PROFILES)?,
        dpi_ranges: dpi.map(|f| compress(&dpi_choices(dev, index, f, &mut incomplete))).unwrap_or_default(),
        polling_choices: rate
            .map(|f| optional(rate_choices(dev, index, f), &mut incomplete))
            .unwrap_or_default(),
        firmware,
        incomplete,
    })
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

/// Hand the mouse back to its onboard profile, undoing `ensure_host_mode`.
pub fn release(dev: &HidDevice, index: u8, features: &Features) -> Result<(), String> {
    let f = features.onboard.ok_or(NO_ONBOARD_MODE)?;
    confirm(dev, index, features)?;
    call(dev, index, f, 1, &[ONBOARD_MODE_ONBOARD])
        .map(|_| ())
        .ok_or_else(|| "the mouse refused onboard mode".into())
}

/// How one SET of `value` ended, kept in `chosen`, what is to be brought back
/// after a power cycle. A refusal leaves the earlier choice. Without an answer
/// the mouse may have taken the value all the same: the earlier choice would
/// then undo it, so nothing is brought back until the next one.
fn settle(
    answer: Result<Option<Vec<u8>>, &'static str>,
    value: u16,
    chosen: &mut Option<u16>,
    refused: &str,
) -> Result<(), String> {
    match answer {
        Ok(Some(_)) => {
            *chosen = Some(value);
            return Ok(());
        }
        Ok(None) => {}
        Err(_) => *chosen = None,
    }
    Err(refused.into())
}

/// Nothing is written unless every feature is where it was learned. `chosen`
/// follows the DPI and the rate, also when the change fails half-way.
pub fn write(
    dev: &HidDevice,
    index: u8,
    features: &Features,
    change: &MouseChange,
    chosen: &mut MouseChange,
) -> Result<(), String> {
    confirm(dev, index, features)?;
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
            DpiFeature::Adjustable(f) => ask(dev, index, f, 3, &[0, hi, lo]),
            DpiFeature::Extended(f) => {
                let (_, _, lod) = current_dpi(dev, index, feature).ok_or("the mouse did not answer")?;
                ask(dev, index, f, 6, &[0, hi, lo, hi, lo, lod])
            }
        };
        settle(sent, dpi, &mut chosen.dpi, "the DPI was refused")?;
    }
    if let Some(hz) = change.polling_hz {
        let feature = features.rate.ok_or("this mouse has no adjustable report rate")?;
        let sent = match feature {
            RateFeature::Extended(f) => {
                let code = EXTENDED_RATES.iter().position(|r| *r == hz).ok_or("unsupported rate")?;
                ask(dev, index, f, 3, &[code as u8])
            }
            RateFeature::Milliseconds(f) => {
                if hz == 0 || 1000 % hz != 0 {
                    return Err("unsupported rate".into());
                }
                ask(dev, index, f, 2, &[(1000 / hz) as u8])
            }
        };
        settle(sent, hz, &mut chosen.polling_hz, "the report rate was refused")?;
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
    fn the_firmware_is_read_past_a_unit_id_the_trace_leaves_out() {
        const COUNT: [u8; 11] = [LONG_ID, 6, 0x2A, SW_ID, 2, 0xA1, 0xB2, 0xC3, 0xD4, 0, 6];
        let (dev, sent) = HidDevice::fake(|frame| {
            Some(match frame[3] >> 4 {
                0 => COUNT.to_vec(),
                _ if frame[4] == 0 => vec![LONG_ID, 6, 0x2A, frame[3], 1, 0, 0, 0, 0, 0, 0, 0],
                _ => vec![LONG_ID, 6, 0x2A, frame[3], 0, b'R', b'Q', b'M', 0x68, 0x01, 0, 0x12],
            })
        });
        assert_eq!(firmware_version(&dev, 6, 0x2A), Ok(Some("RQM 68.01.B0012".into())), "both entities were asked");
        assert_eq!(sent.lock().unwrap().len(), 3);
        assert_eq!(dev.traced(&COUNT), "11 06 2A 0B 02 00 00 00 00 00 06");
    }

    /// A mouse whose root answers from `table` and that accepts every other call.
    fn mouse(table: &'static [(u16, u8)]) -> (HidDevice, crate::devices::hid::Sent) {
        HidDevice::fake(move |frame| {
            let mut reply = frame.to_vec();
            if frame[2] == 0 && frame[3] >> 4 == 0 {
                let id = u16::from_be_bytes([frame[4], frame[5]]);
                reply[4] = table.iter().find(|(known, _)| *known == id).map_or(0, |(_, at)| *at);
            }
            Some(reply)
        })
    }

    #[test]
    fn a_moved_feature_is_never_written() {
        // The table the features were learned from put DPI at 9; now 9 is something else.
        let (dev, sent) = mouse(&[(FEAT_ADJUSTABLE_DPI, 10)]);
        let features = Features { dpi: Some(DpiFeature::Adjustable(9)), ..Default::default() };
        let change = MouseChange { dpi: Some(800), ..Default::default() };
        assert!(write(&dev, 1, &features, &change, &mut MouseChange::default()).is_err());
        assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "only root lookups were sent");
    }

    #[test]
    fn a_confirmed_feature_is_written() {
        let (dev, sent) = mouse(&[(FEAT_ADJUSTABLE_DPI, 9)]);
        let features = Features { dpi: Some(DpiFeature::Adjustable(9)), ..Default::default() };
        let change = MouseChange { dpi: Some(800), ..Default::default() };
        assert!(write(&dev, 1, &features, &change, &mut MouseChange::default()).is_ok());
        assert!(sent.lock().unwrap().iter().any(|f| f[2] == 9 && f[4..7] == [0, 0x03, 0x20]));
    }

    #[test]
    fn one_moved_feature_stops_the_whole_change() {
        let analog = Analog { feature: 5, buttons: 2, max_actuation: 10, max_rapid_trigger: 5, max_haptics: 5 };
        let features = Features {
            dpi: Some(DpiFeature::Extended(9)),
            rate: Some(RateFeature::Extended(8)),
            onboard: Some(7),
            analog: Some(analog),
            ..Default::default()
        };
        let change = MouseChange {
            dpi: Some(800),
            polling_hz: Some(1000),
            button: Some(AnalogChange { index: 0, actuation: Some(3), ..Default::default() }),
            ..Default::default()
        };
        // Each table is right about all but one of the four.
        let tables: [&'static [(u16, u8)]; 4] = [
            &[(FEAT_EXTENDED_REPORT_RATE, 8), (FEAT_ONBOARD_PROFILES, 7), (FEAT_ANALOG_BUTTONS, 5)],
            &[(FEAT_EXTENDED_DPI, 9), (FEAT_ONBOARD_PROFILES, 7), (FEAT_ANALOG_BUTTONS, 5)],
            &[(FEAT_EXTENDED_DPI, 9), (FEAT_EXTENDED_REPORT_RATE, 8), (FEAT_ANALOG_BUTTONS, 5)],
            &[(FEAT_EXTENDED_DPI, 9), (FEAT_EXTENDED_REPORT_RATE, 8), (FEAT_ONBOARD_PROFILES, 7)],
        ];
        for table in tables {
            let (dev, sent) = mouse(table);
            assert_eq!(write(&dev, 1, &features, &change, &mut MouseChange::default()), Err(TABLE_CHANGED.into()));
            assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "{table:?}");
        }
    }

    #[test]
    fn a_silent_mouse_is_not_said_to_have_changed() {
        let features = Features { dpi: Some(DpiFeature::Adjustable(9)), onboard: Some(7), ..Default::default() };
        let (dev, sent) = HidDevice::fake(|_| None);
        let change = MouseChange { dpi: Some(800), ..Default::default() };
        let written = write(&dev, 1, &features, &change, &mut MouseChange::default());
        assert_eq!(written, Err("the mouse did not answer".into()));
        assert_eq!(release(&dev, 1, &features), Err("the mouse did not answer".into()));
        assert_eq!(sent.lock().unwrap().len(), 2, "one unanswered lookup each is enough");
    }

    #[test]
    fn a_refusal_is_an_answer_and_an_unreachable_mouse_is_not() {
        // (error marker, code, whether the mouse itself said no)
        let refusals = [(0xFF, 2), (0xFF, 6), (0xFF, 9), (0x8F, 1)].map(|(marker, code)| (marker, code, true));
        let troubles = [(0xFF, 1), (0xFF, 4), (0xFF, 5), (0xFF, 8), (0x8F, 9)].map(|(marker, code)| (marker, code, false));
        for (marker, code, refused) in refusals.into_iter().chain(troubles) {
            let (dev, _) = HidDevice::fake(move |f| Some(vec![f[0], f[1], marker, f[2], f[3], code]));
            let expected = if refused { Ok(0) } else { Err(NO_ANSWER) };
            assert_eq!(locate(&dev, 1, FEAT_ONBOARD_PROFILES), expected, "{marker:02X} {code}");
        }
    }

    #[test]
    fn what_went_unanswered_is_no_other_mouse() {
        let full = Features { onboard: Some(7), polling_choices: vec![1000], ..Default::default() };
        let cut = Features { polling_choices: Vec::new(), incomplete: true, ..full.clone() };
        assert!(!full.is_other_mouse(&cut) && !cut.is_other_mouse(&full));
        assert!(full.is_other_mouse(&Features { polling_choices: vec![500], ..full.clone() }));
        assert!(full.is_other_mouse(&Features { onboard: Some(8), ..cut }));
    }

    #[test]
    fn a_dpi_list_cut_short_keeps_the_pages_that_came() {
        let (dev, _) = HidDevice::fake(|frame| {
            let mut reply = frame.to_vec();
            match (frame[2], frame[3] >> 4) {
                (0, 0) => reply[4] = match u16::from_be_bytes([frame[4], frame[5]]) {
                    FEAT_FEATURE_SET => 1,
                    FEAT_EXTENDED_DPI => 9,
                    _ => 0,
                },
                (1, 1) => {
                    let id = if frame[4] == 9 { FEAT_EXTENDED_DPI } else { FEAT_FEATURE_SET };
                    reply[4..6].copy_from_slice(&id.to_be_bytes());
                }
                // 100 to 1600 in steps of 50, repeated so the page has no end mark.
                (9, 2) if frame[6] == 0 => reply[7..].copy_from_slice(&[0, 100, 0xE0, 50, 6, 64].repeat(3)[..13]),
                (9, 2) => return None,
                _ => {}
            }
            Some(reply)
        });
        let features = features(&dev, 1).unwrap();
        assert_eq!(features.dpi_ranges.first(), Some(&[100, 1600, 50]));
        assert!(features.incomplete);
    }

    #[test]
    fn releasing_puts_the_onboard_profile_back() {
        let (dev, sent) = mouse(&[(FEAT_ONBOARD_PROFILES, 7)]);
        let features = Features { onboard: Some(7), ..Default::default() };
        release(&dev, 1, &features).unwrap();
        assert!(sent.lock().unwrap().iter().any(|f| f[2] == 7 && f[3] >> 4 == 1 && f[4] == 1), "mode 1 is onboard");
    }

    #[test]
    fn release_is_refused_without_a_confirmed_onboard_feature() {
        let (dev, sent) = mouse(&[(FEAT_ONBOARD_PROFILES, 8)]);
        let moved = Features { onboard: Some(7), ..Default::default() };
        assert_eq!(release(&dev, 1, &moved), Err(TABLE_CHANGED.into()));
        assert_eq!(release(&dev, 1, &Features::default()), Err(NO_ONBOARD_MODE.into()));
        assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "only root lookups were sent");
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
