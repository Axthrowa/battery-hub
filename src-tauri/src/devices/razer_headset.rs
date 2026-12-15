// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Settings Razer headsets keep in their own firmware: equalizer, sidetone,
//! auto power off, noise cancelling, mic and the dongle's light.
//!
//! The commands are the ones Synapse 4 sends to its wireless headsets (its
//! `AudioMxicDevice` protocol), framed like the battery query in `razer.rs`.
//! A headset answers "not supported" for what it lacks, so every setting is
//! asked for and only the ones it holds are offered. Synapse turns the
//! hardware equalizer off while it runs and uses THX in software instead, so
//! an equalizer change made here is overridden while Synapse is open.

use super::hid::{self, RAZER_VID};
use super::razer::{device_score, drain, write_report, IO, REPORT_ID, REPORT_LEN};
use super::hid::HidDevice;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const CHANNEL: u8 = 0x60;
const CLASS_HEADSET: u8 = 0x80;
/// Commands meant for the dongle itself carry no class.
const CLASS_DONGLE: u8 = 0x00;
const CRC_INDEX: usize = 62;
const STATUS_OK: u8 = 0x02;

/// One setting: the command that reads it and the one that writes it.
#[derive(Clone, Copy)]
struct Command {
    get: u8,
    set: u8,
    class: u8,
}

const fn headset(get: u8, set: u8) -> Command {
    Command { get, set, class: CLASS_HEADSET }
}

const HARDWARE_EQ: Command = headset(0x1E, 0x9E);
const EQ_PRESET: Command = headset(0x13, 0x93);
const EQ_BANDS: Command = headset(0x15, 0x95);
const SIDETONE: Command = headset(0x18, 0x98);
const SIDETONE_LEVEL: Command = headset(0x19, 0x99);
const AUTO_OFF: Command = headset(0x2C, 0xAC);
const DO_NOT_DISTURB: Command = headset(0x27, 0xA7);
const ANC: Command = headset(0x12, 0x92);
const MIC_MUTED: Command = headset(0x55, 0xE9);
const MIC_SENSITIVITY: Command = headset(0x56, 0xD6);
const MIC_PRESET: Command = headset(0x16, 0x96);
const DONGLE_LIGHT: Command = Command { get: 0x66, set: 0xE6, class: CLASS_DONGLE };

pub const BANDS: usize = 10;
/// Synapse's slider runs -5..=+5 dB per band.
pub const BAND_LIMIT: i8 = 5;
/// Razer's tuning, game, music, movie, the esports presets and custom.
pub const PRESETS: [u8; 10] = [0, 7, 8, 9, 250, 251, 252, 253, 254, 255];
pub const PRESET_CUSTOM: u8 = 255;
pub const SIDETONE_MAX: u8 = 15;
/// Off, ten cancelling levels, and ambient (pass-through) as 255.
pub const ANC_MAX_LEVEL: u8 = 10;
pub const ANC_AMBIENT: u8 = 255;
/// Off, low, high.
pub const MIC_SENSITIVITY_MAX: u8 = 2;
/// Default, mic boost, broadcast, conference.
pub const MIC_PRESETS: [u8; 4] = [0, 1, 2, 3];

/// What a headset holds; `None` for what it does not offer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadsetSettings {
    /// The headset applies its own equalizer.
    pub eq_enabled: Option<bool>,
    /// One of `PRESETS`.
    pub eq_preset: Option<u8>,
    /// The custom preset's ten bands, in dB.
    pub eq_bands: Option<Vec<i8>>,
    pub sidetone: Option<bool>,
    /// 0..=`SIDETONE_MAX`.
    pub sidetone_level: Option<u8>,
    /// Minutes of silence before the headset switches off; 0 never.
    pub auto_off_minutes: Option<u8>,
    pub do_not_disturb: Option<bool>,
    /// 0 off, 1..=`ANC_MAX_LEVEL`, or `ANC_AMBIENT`.
    pub anc: Option<u8>,
    pub mic_muted: Option<bool>,
    /// 0 off, 1 low, 2 high.
    pub mic_sensitivity: Option<u8>,
    /// One of `MIC_PRESETS`.
    pub mic_preset: Option<u8>,
    /// The dongle's light: 0 off, anything else one of its modes.
    pub dongle_light: Option<u8>,
}

/// Bands are written as 0..=10 with 5 for flat, and read back as signed dB.
fn encode_band(db: i8) -> u8 {
    (db + BAND_LIMIT) as u8
}

fn frame(tid: u8, class: u8, cmd: u8, data: &[u8]) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[2] = CHANNEL + tid;
    buf[6] = 4 + data.len() as u8;
    buf[9] = class;
    buf[10] = cmd;
    buf[12] = data.len() as u8;
    for (slot, byte) in buf.iter_mut().skip(13).take(CRC_INDEX - 13).zip(data) {
        *slot = *byte;
    }
    buf[CRC_INDEX] = buf[..CRC_INDEX].iter().fold(0, |crc, b| crc ^ b);
    buf
}

/// The reply's data for `cmd`, when the headset accepted it.
fn parse(reply: &[u8], tid: u8, cmd: u8, len: usize) -> Option<Option<Vec<u8>>> {
    let reply = match reply {
        [REPORT_ID, ..] => reply,
        [_, rest @ ..] if rest.first() == Some(&REPORT_ID) => rest,
        _ => return None,
    };
    let data = reply.get(13..13 + len)?;
    if reply.get(2) != Some(&(CHANNEL + tid)) || reply.get(10) != Some(&cmd) {
        return None;
    }
    Some((reply.get(1) == Some(&STATUS_OK)).then(|| data.to_vec()))
}

enum Answer {
    Data(Vec<u8>),
    Refused,
    Silent,
}

struct Link {
    dev: HidDevice,
    tid: u8,
}

impl Link {
    fn open(product_id: u16) -> Result<Self, String> {
        let path = hid::with_api(|api| {
            api.device_list()
                .filter(|d| d.vendor_id() == RAZER_VID && d.product_id() == product_id)
                .max_by_key(|d| device_score(d))
                .map(|d| d.path().to_owned())
        })?
        .ok_or("the Razer headset is not connected")?;
        Ok(Self { dev: hid::open(&path)?, tid: 0 })
    }

    fn send(&mut self, class: u8, cmd: u8, data: &[u8], reply_len: usize) -> Answer {
        self.tid = self.tid % 31 + 1;
        drain(&self.dev);
        if !write_report(&self.dev, &frame(self.tid, class, cmd, data)) {
            return Answer::Silent;
        }
        let deadline = Instant::now() + Duration::from_millis(800);
        let mut buf = [0u8; REPORT_LEN + 1];
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let wait = (left.as_millis() as i32).clamp(1, 250);
            if let Ok(n) = self.dev.read_timeout(&mut buf, wait) {
                match parse(buf.get(..n).unwrap_or_default(), self.tid, cmd, reply_len) {
                    Some(Some(data)) => return Answer::Data(data),
                    Some(None) => return Answer::Refused,
                    None => {}
                }
            }
        }
        Answer::Silent
    }

    /// `None` when the headset does not offer it.
    fn get(&mut self, command: Command, len: usize) -> Option<Vec<u8>> {
        match self.send(command.class, command.get, &[], len) {
            Answer::Data(data) => Some(data),
            Answer::Refused | Answer::Silent => None,
        }
    }

    fn byte(&mut self, command: Command) -> Option<u8> {
        self.get(command, 1)?.first().copied()
    }

    fn put(&mut self, command: Command, data: &[u8]) -> Result<(), String> {
        match self.send(command.class, command.set, data, 1) {
            Answer::Data(_) => Ok(()),
            Answer::Refused => Err(format!("the headset refused setting {:#04x} to {data:?}", command.set)),
            Answer::Silent => Err("the headset did not answer; is it switched on?".into()),
        }
    }

    fn read(&mut self) -> Result<HeadsetSettings, String> {
        let settings = HeadsetSettings {
            eq_enabled: self.byte(HARDWARE_EQ).map(|b| b != 0),
            eq_preset: self.byte(EQ_PRESET),
            eq_bands: self.get(EQ_BANDS, BANDS).map(|bands| bands.into_iter().map(|b| b as i8).collect()),
            sidetone: self.byte(SIDETONE).map(|b| b != 0),
            sidetone_level: self.byte(SIDETONE_LEVEL),
            auto_off_minutes: self.byte(AUTO_OFF),
            do_not_disturb: self.byte(DO_NOT_DISTURB).map(|b| b != 0),
            anc: self.byte(ANC),
            mic_muted: self.byte(MIC_MUTED).map(|b| b != 0),
            mic_sensitivity: self.byte(MIC_SENSITIVITY),
            mic_preset: self.byte(MIC_PRESET),
            dongle_light: self.byte(DONGLE_LIGHT),
        };
        if settings == HeadsetSettings::default() {
            return Err("the headset did not answer Razer's headset commands; is it switched on?".into());
        }
        Ok(settings)
    }
}

pub fn read(product_id: u16) -> Result<HeadsetSettings, String> {
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    Link::open(product_id)?.read()
}

pub fn validate(want: &HeadsetSettings) -> Result<(), String> {
    if want.eq_preset.is_some_and(|p| !PRESETS.contains(&p)) {
        return Err("unknown equalizer preset".into());
    }
    if want.eq_bands.as_ref().is_some_and(|b| b.len() != BANDS || b.iter().any(|b| b.abs() > BAND_LIMIT)) {
        return Err(format!("the equalizer takes {BANDS} bands of -{BAND_LIMIT}..{BAND_LIMIT} dB"));
    }
    if want.sidetone_level.is_some_and(|l| l > SIDETONE_MAX) {
        return Err(format!("sidetone runs 0..{SIDETONE_MAX}"));
    }
    if want.anc.is_some_and(|a| a > ANC_MAX_LEVEL && a != ANC_AMBIENT) {
        return Err("unknown noise cancelling level".into());
    }
    if want.mic_sensitivity.is_some_and(|m| m > MIC_SENSITIVITY_MAX) {
        return Err("unknown mic sensitivity".into());
    }
    if want.mic_preset.is_some_and(|p| !MIC_PRESETS.contains(&p)) {
        return Err("unknown mic preset".into());
    }
    Ok(())
}

/// The wanted value, when the headset offers the setting and holds another.
fn changed<T: PartialEq + Clone>(want: &Option<T>, have: &Option<T>) -> Option<T> {
    match (want, have) {
        (Some(w), Some(h)) if w != h => Some(w.clone()),
        _ => None,
    }
}

/// Write what the headset offers and holds differently, then read it all back.
pub fn apply(product_id: u16, want: &HeadsetSettings) -> Result<HeadsetSettings, String> {
    validate(want)?;
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    let mut link = Link::open(product_id)?;
    let have = link.read()?;
    let flag = |b: bool| [u8::from(b)];
    if let Some(preset) = changed(&want.eq_preset, &have.eq_preset) {
        link.put(EQ_PRESET, &[preset])?;
    }
    // The firmware takes band writes only while the custom preset is selected.
    let custom = want.eq_preset.or(have.eq_preset) == Some(PRESET_CUSTOM);
    if let Some(bands) = changed(&want.eq_bands, &have.eq_bands).filter(|_| custom) {
        let bands: Vec<u8> = bands.iter().map(|&b| encode_band(b)).collect();
        link.put(EQ_BANDS, &bands)?;
    }
    if let Some(on) = changed(&want.eq_enabled, &have.eq_enabled) {
        link.put(HARDWARE_EQ, &flag(on))?;
    }
    if let Some(on) = changed(&want.sidetone, &have.sidetone) {
        link.put(SIDETONE, &flag(on))?;
    }
    if let Some(level) = changed(&want.sidetone_level, &have.sidetone_level) {
        link.put(SIDETONE_LEVEL, &[level])?;
    }
    if let Some(minutes) = changed(&want.auto_off_minutes, &have.auto_off_minutes) {
        link.put(AUTO_OFF, &[minutes])?;
    }
    if let Some(on) = changed(&want.do_not_disturb, &have.do_not_disturb) {
        link.put(DO_NOT_DISTURB, &flag(on))?;
    }
    if let Some(level) = changed(&want.anc, &have.anc) {
        link.put(ANC, &[level])?;
    }
    // The mic's mute is read only: the BlackShark V2 HyperSpeed refuses
    // 0xE9 both ways and Synapse never sends it; the headset's button rules.
    if let Some(level) = changed(&want.mic_sensitivity, &have.mic_sensitivity) {
        link.put(MIC_SENSITIVITY, &[level])?;
    }
    if let Some(preset) = changed(&want.mic_preset, &have.mic_preset) {
        link.put(MIC_PRESET, &[preset])?;
    }
    if let Some(light) = changed(&want.dongle_light, &have.dongle_light) {
        link.put(DONGLE_LIGHT, &[light])?;
    }
    link.read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_match_synapse() {
        // Synapse's setPresetEQIndex(7), transaction 1.
        let f = frame(1, CLASS_HEADSET, EQ_PRESET.set, &[7]);
        assert_eq!(&f[..14], &[2, 0, 0x61, 0, 0, 0, 5, 0, 0, 0x80, 0x93, 0, 1, 7]);
        assert_eq!(f[CRC_INDEX], f[..CRC_INDEX].iter().fold(0, |c, b| c ^ b));
        // A read carries no data.
        assert_eq!(&frame(2, CLASS_HEADSET, EQ_BANDS.get, &[])[6..13], &[4, 0, 0, 0x80, 0x15, 0, 0]);
        // The dongle's own commands carry no class.
        assert_eq!(frame(3, DONGLE_LIGHT.class, DONGLE_LIGHT.get, &[])[9], 0);
        // Measured on the headset: written 0..=10, read back as -5..=5 dB.
        assert_eq!([encode_band(-5), encode_band(0), encode_band(5)], [0, 5, 10]);
    }

    #[test]
    fn replies_are_matched_to_their_command() {
        let mut r = [0u8; 64];
        r[..14].copy_from_slice(&[2, STATUS_OK, 0x61, 0, 0, 0, 4, 0, 0, 0x80, 0x13, 1, 1, 7]);
        assert_eq!(parse(&r, 1, 0x13, 1), Some(Some(vec![7])));
        assert_eq!(parse(&r, 2, 0x13, 1), None, "another transaction");
        assert_eq!(parse(&r, 1, 0x15, 1), None, "another command");
        r[1] = 5;
        assert_eq!(parse(&r, 1, 0x13, 1), Some(None), "refused");
        for input in crate::devices::fuzz_inputs(&[]) {
            let _ = parse(&input, 1, 0x13, 10);
        }
    }

    #[test]
    fn only_offered_settings_that_differ_are_written() {
        assert_eq!(changed(&Some(3), &Some(1)), Some(3));
        assert_eq!(changed(&Some(1), &Some(1)), None);
        assert_eq!(changed(&Some(1), &None), None, "the headset does not offer it");
        assert_eq!(changed::<u8>(&None, &Some(1)), None);
    }

    /// Needs the BlackShark V2 HyperSpeed dongle and the headset on; leaves
    /// every setting as it found it.
    #[test]
    #[ignore]
    fn round_trips_on_the_real_headset() {
        let pid = super::super::hid::RAZER_PID_DONGLE;
        let held = read(pid).expect("read");
        assert_eq!(held.eq_bands.as_ref().map(Vec::len), Some(BANDS));
        assert_eq!(apply(pid, &held).expect("apply"), held);
        let mut bands = vec![0; BANDS];
        bands[0] = 3;
        bands[9] = -2;
        let custom = HeadsetSettings {
            eq_preset: Some(PRESET_CUSTOM),
            eq_bands: Some(bands.clone()),
            do_not_disturb: held.do_not_disturb.map(|on| !on),
            ..held.clone()
        };
        let written = apply(pid, &custom).expect("custom");
        assert_eq!(written.eq_bands, Some(bands));
        assert_eq!(written.do_not_disturb, custom.do_not_disturb);
        // Put the custom bands back while custom is selected, then the rest.
        apply(pid, &HeadsetSettings { eq_preset: Some(PRESET_CUSTOM), ..held.clone() }).expect("bands back");
        assert_eq!(apply(pid, &held).expect("restore"), held);
    }

    #[test]
    fn out_of_range_settings_are_refused() {
        let ok = HeadsetSettings {
            eq_preset: Some(PRESET_CUSTOM),
            eq_bands: Some(vec![0; BANDS]),
            sidetone_level: Some(7),
            anc: Some(ANC_AMBIENT),
            ..Default::default()
        };
        assert!(validate(&ok).is_ok());
        assert!(validate(&HeadsetSettings::default()).is_ok(), "nothing offered, nothing to check");
        assert!(validate(&HeadsetSettings { eq_preset: Some(3), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { eq_bands: Some(vec![6; BANDS]), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { eq_bands: Some(vec![0; 9]), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { sidetone_level: Some(16), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { anc: Some(11), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { mic_sensitivity: Some(3), ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { mic_preset: Some(255), ..ok }).is_err());
    }
}
