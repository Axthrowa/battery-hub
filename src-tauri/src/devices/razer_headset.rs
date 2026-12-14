// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Settings the Razer BlackShark V2 HyperSpeed keeps in its own firmware:
//! hardware equalizer, sidetone and auto power off.
//!
//! The commands are the ones Synapse 4 sends (its `AudioMxicDevice` module):
//! a read is `cmd`, the matching write is `cmd | 0x80`, framed like the
//! battery query in `razer.rs`. Synapse turns the hardware equalizer off
//! while it runs and uses THX in software instead, so a change made here is
//! overridden for as long as Synapse is open.

use super::hid::{self, RAZER_PID_DONGLE, RAZER_PID_WIRED, RAZER_VID};
use super::razer::{device_score, drain, write_report, IO, REPORT_ID, REPORT_LEN};
use hidapi::HidDevice;
use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};

const CHANNEL: u8 = 0x60;
const CLASS_HEADSET: u8 = 0x80;
const CRC_INDEX: usize = 62;
const STATUS_OK: u8 = 0x02;

const EQ_PRESET: u8 = 0x13;
const EQ_BANDS: u8 = 0x15;
const SIDETONE: u8 = 0x18;
const SIDETONE_LEVEL: u8 = 0x19;
const HARDWARE_EQ: u8 = 0x1E;
const AUTO_OFF: u8 = 0x2C;
const WRITE: u8 = 0x80;

pub const BANDS: usize = 10;
/// Synapse's slider for this headset runs -5..=+5 dB per band.
pub const BAND_LIMIT: i8 = 5;
/// Firmware presets: Razer's own tuning, game, music, movie and the custom bands.
pub const PRESETS: [u8; 5] = [0, 7, 8, 9, 255];
pub const PRESET_CUSTOM: u8 = 255;
pub const SIDETONE_MAX: u8 = 15;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HeadsetSettings {
    /// The headset applies its own equalizer.
    pub eq_enabled: bool,
    /// One of `PRESETS`.
    pub eq_preset: u8,
    /// The custom preset's ten bands, in dB.
    pub eq_bands: Vec<i8>,
    pub sidetone: bool,
    /// 0..=`SIDETONE_MAX`.
    pub sidetone_level: u8,
    /// Minutes of silence before the headset switches off; 0 never.
    pub auto_off_minutes: u8,
}

/// Bands are written as 0..=10 with 5 for flat, and read back as signed dB.
fn encode_band(db: i8) -> u8 {
    (db + BAND_LIMIT) as u8
}

fn frame(tid: u8, cmd: u8, data: &[u8]) -> [u8; REPORT_LEN] {
    let mut buf = [0u8; REPORT_LEN];
    buf[0] = REPORT_ID;
    buf[2] = CHANNEL + tid;
    buf[6] = 4 + data.len() as u8;
    buf[9] = CLASS_HEADSET;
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

struct Link {
    dev: HidDevice,
    tid: u8,
}

impl Link {
    fn open() -> Result<Self, String> {
        let path = hid::with_api(|api| {
            api.device_list()
                .filter(|d| d.vendor_id() == RAZER_VID && [RAZER_PID_DONGLE, RAZER_PID_WIRED].contains(&d.product_id()))
                .max_by_key(|d| device_score(d))
                .map(|d| d.path().to_owned())
        })?
        .ok_or("Razer BlackShark V2 HyperSpeed not found")?;
        Ok(Self { dev: hid::open(&path)?, tid: 0 })
    }

    fn send(&mut self, cmd: u8, data: &[u8], reply_len: usize) -> Result<Vec<u8>, String> {
        self.tid = self.tid % 31 + 1;
        drain(&self.dev);
        if !write_report(&self.dev, &frame(self.tid, cmd, data)) {
            return Err("the headset dongle refused the command".into());
        }
        let deadline = Instant::now() + Duration::from_millis(1000);
        let mut buf = [0u8; REPORT_LEN + 1];
        while let Some(left) = deadline.checked_duration_since(Instant::now()) {
            let wait = (left.as_millis() as i32).clamp(1, 250);
            if let Ok(n) = self.dev.read_timeout(&mut buf, wait) {
                match parse(buf.get(..n).unwrap_or_default(), self.tid, cmd, reply_len) {
                    Some(Some(data)) => return Ok(data),
                    Some(None) => return Err(format!("the headset refused command {cmd:#04x}")),
                    None => {}
                }
            }
        }
        Err("the headset did not answer; is it switched on?".into())
    }

    fn byte(&mut self, cmd: u8) -> Result<u8, String> {
        self.send(cmd, &[], 1)?.first().copied().ok_or_else(|| "empty reply".into())
    }

    fn read(&mut self) -> Result<HeadsetSettings, String> {
        Ok(HeadsetSettings {
            eq_enabled: self.byte(HARDWARE_EQ)? != 0,
            eq_preset: self.byte(EQ_PRESET)?,
            eq_bands: self.send(EQ_BANDS, &[], BANDS)?.into_iter().map(|b| b as i8).collect(),
            sidetone: self.byte(SIDETONE)? != 0,
            sidetone_level: self.byte(SIDETONE_LEVEL)?,
            auto_off_minutes: self.byte(AUTO_OFF)?,
        })
    }
}

pub fn read() -> Result<HeadsetSettings, String> {
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    Link::open()?.read()
}

pub fn validate(want: &HeadsetSettings) -> Result<(), String> {
    if !PRESETS.contains(&want.eq_preset) {
        return Err(format!("unknown equalizer preset {}", want.eq_preset));
    }
    if want.eq_bands.len() != BANDS || want.eq_bands.iter().any(|b| b.abs() > BAND_LIMIT) {
        return Err(format!("the equalizer takes {BANDS} bands of -{BAND_LIMIT}..{BAND_LIMIT} dB"));
    }
    if want.sidetone_level > SIDETONE_MAX {
        return Err(format!("sidetone runs 0..{SIDETONE_MAX}"));
    }
    Ok(())
}

/// Write what differs from the headset, then read it all back.
pub fn apply(want: &HeadsetSettings) -> Result<HeadsetSettings, String> {
    validate(want)?;
    let _io = IO.lock().unwrap_or_else(|e| e.into_inner());
    let mut link = Link::open()?;
    let have = link.read()?;
    if want.eq_preset != have.eq_preset {
        link.send(EQ_PRESET | WRITE, &[want.eq_preset], 1)?;
    }
    // The firmware takes band writes only while the custom preset is selected.
    if want.eq_preset == PRESET_CUSTOM && want.eq_bands != have.eq_bands {
        let bands: Vec<u8> = want.eq_bands.iter().map(|&b| encode_band(b)).collect();
        link.send(EQ_BANDS | WRITE, &bands, 1)?;
    }
    if want.eq_enabled != have.eq_enabled {
        link.send(HARDWARE_EQ | WRITE, &[u8::from(want.eq_enabled)], 1)?;
    }
    if want.sidetone != have.sidetone {
        link.send(SIDETONE | WRITE, &[u8::from(want.sidetone)], 1)?;
    }
    if want.sidetone_level != have.sidetone_level {
        link.send(SIDETONE_LEVEL | WRITE, &[want.sidetone_level], 1)?;
    }
    if want.auto_off_minutes != have.auto_off_minutes {
        link.send(AUTO_OFF | WRITE, &[want.auto_off_minutes], 1)?;
    }
    link.read()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn frames_match_synapse() {
        // Synapse's setPresetEQIndex(7), transaction 1.
        let f = frame(1, EQ_PRESET | WRITE, &[7]);
        assert_eq!(&f[..14], &[2, 0, 0x61, 0, 0, 0, 5, 0, 0, 0x80, 0x93, 0, 1, 7]);
        assert_eq!(f[CRC_INDEX], f[..CRC_INDEX].iter().fold(0, |c, b| c ^ b));
        // A read carries no data.
        assert_eq!(&frame(2, EQ_BANDS, &[])[6..13], &[4, 0, 0, 0x80, 0x15, 0, 0]);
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

    /// Needs the headset on; writes back exactly what it read.
    #[test]
    #[ignore]
    fn round_trips_on_the_real_headset() {
        let held = read().expect("read");
        assert_eq!(held.eq_bands.len(), BANDS);
        assert_eq!(apply(&held).expect("apply"), held);
        let mut bands = vec![0; BANDS];
        bands[0] = 3;
        bands[9] = -2;
        let custom = HeadsetSettings { eq_preset: PRESET_CUSTOM, eq_bands: bands.clone(), ..held.clone() };
        assert_eq!(apply(&custom).expect("custom").eq_bands, bands);
        // Put the custom bands back while custom is selected, then the preset.
        apply(&HeadsetSettings { eq_preset: PRESET_CUSTOM, ..held.clone() }).expect("bands back");
        assert_eq!(apply(&held).expect("restore"), held);
    }

    #[test]
    fn out_of_range_settings_are_refused() {
        let ok = HeadsetSettings {
            eq_enabled: true,
            eq_preset: PRESET_CUSTOM,
            eq_bands: vec![0; BANDS],
            sidetone: false,
            sidetone_level: 7,
            auto_off_minutes: 15,
        };
        assert!(validate(&ok).is_ok());
        assert!(validate(&HeadsetSettings { eq_preset: 3, ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { eq_bands: vec![6; BANDS], ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { eq_bands: vec![0; 9], ..ok.clone() }).is_err());
        assert!(validate(&HeadsetSettings { sidetone_level: 16, ..ok }).is_err());
    }
}
