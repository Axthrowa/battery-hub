// Copyright (c) 2026 AxthrowA. All rights reserved.
//! How far a level can be believed, judged from what it does rather than who
//! read it. `trust` says which kind of source answered; this looks at the
//! numbers themselves: a level that falls 40 points between two polls while
//! the device is off the cable, or two sources that disagree about the same
//! device, is shown as doubtful and kept out of alerts and the tray.

use std::collections::{HashMap, VecDeque};
use std::sync::{Mutex, OnceLock};

use super::trust::Trust;
use super::{DeviceReading, DeviceSnapshot};

/// Polls remembered per device. A jump stays held against a reading this long.
const WINDOW: usize = 6;
/// Points a level may fall between two polls off the cable. A 15-minute poll
/// on a device that lasts a day moves about 1 point.
const MAX_DROP: u8 = 15;
/// Below this the reading is doubtful: not alerted, not drawn in the tray.
pub const DOUBTFUL_BELOW: u8 = 50;

pub const DOUBT_JUMP: &str = "jump";
pub const DOUBT_SOURCES: &str = "sourcesDisagree";
pub const DOUBT_STALE: &str = "stale";

#[derive(Clone, Copy)]
struct Sample {
    percent: u8,
    on_cable: bool,
}

fn history() -> &'static Mutex<HashMap<String, VecDeque<Sample>>> {
    static HISTORY: OnceLock<Mutex<HashMap<String, VecDeque<Sample>>>> = OnceLock::new();
    HISTORY.get_or_init(|| Mutex::new(HashMap::new()))
}

fn key(device: &DeviceReading) -> String {
    device
        .history_key
        .clone()
        .filter(|key| !key.is_empty())
        .unwrap_or_else(|| {
            format!(
                "{}|{}|{}",
                device.brand_label, device.device_id, device.product
            )
        })
}

fn base(trust: Trust) -> u8 {
    match trust {
        Trust::Proven => 90,
        Trust::Taught => 80,
        Trust::Standard => 75,
        Trust::Documented => 70,
    }
}

/// Polls a level must hold after a steep fall before the fall is believed.
const SETTLE_POLLS: usize = 3;
/// How far those polls may wander and still count as holding.
const SETTLE_SPREAD: u8 = 3;

/// A fall too steep for a device that is off the cable, still unexplained in
/// `window`. A real fall (the earlier level was the wrong one) holds its new
/// level poll after poll; a byte that is no level keeps jumping. So the latest
/// fall is forgiven once the level after it has held for `SETTLE_POLLS`.
fn jumped(window: &VecDeque<Sample>) -> bool {
    let samples: Vec<Sample> = window.iter().copied().collect();
    let Some(last_fall) =
        samples
            .iter()
            .zip(samples.iter().skip(1))
            .rposition(|(before, after)| {
                !before.on_cable
                    && !after.on_cable
                    && before.percent.saturating_sub(after.percent) > MAX_DROP
            })
    else {
        return false;
    };
    let after = samples.get(last_fall + 1..).unwrap_or_default();
    let settled = after.len() >= SETTLE_POLLS
        && after.first().is_some_and(|first| {
            after
                .iter()
                .all(|sample| sample.percent.abs_diff(first.percent) <= SETTLE_SPREAD)
        });
    !settled
}

fn judge(device: &mut DeviceReading, window: &VecDeque<Sample>) {
    if device.unverified && !device.doubts.contains(&DOUBT_STALE) {
        device.doubts.push(DOUBT_STALE);
    }
    if jumped(window) {
        device.doubts.push(DOUBT_JUMP);
    }
    let mut score = base(device.trust);
    for doubt in &device.doubts {
        score = score.saturating_sub(match *doubt {
            DOUBT_JUMP => 45,
            DOUBT_SOURCES => 30,
            _ => 60,
        });
    }
    device.confidence = Some(score);
    if score < DOUBTFUL_BELOW {
        device.unverified = true;
    }
}

/// Which reading a snapshot is.
#[derive(Clone, Copy, PartialEq)]
pub enum Round {
    /// Not finished: it has no charge state yet and is judged on the window of
    /// the last full poll.
    Interim,
    /// Only some devices were asked. A level that changed is judged, but none is
    /// counted: a remembered one would be proof of itself.
    Between,
    /// Every device was asked, and its level joins the device's window.
    Full,
}

/// Score every level in the snapshot.
pub fn apply(snapshot: &mut DeviceSnapshot, round: Round) {
    let mut history = match history().lock() {
        Ok(history) => history,
        Err(poisoned) => poisoned.into_inner(),
    };
    for device in &mut snapshot.devices {
        let Some(percent) = device.percent.filter(|_| device.ok) else {
            device.confidence = None;
            continue;
        };
        let sample = Sample {
            percent,
            on_cable: device.charging || device.full,
        };
        // Another source's level is no step from this device's last one.
        let record = round == Round::Full && !device.unasked;
        let window = history.entry(key(device)).or_default();
        let mut view = window.clone();
        let moved = round == Round::Between && !device.unasked && view.back().is_some_and(|last| last.percent != percent);
        if record || moved {
            view.push_back(sample);
            while view.len() > WINDOW {
                view.pop_front();
            }
        }
        judge(device, &view);
        if record {
            *window = view;
        }
    }
    // `online` is the answering devices again, without their pictures.
    snapshot.online = snapshot
        .devices
        .iter()
        .filter(|device| device.ok)
        .cloned()
        .map(|mut device| {
            device.image = None;
            device
        })
        .collect();
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Brand;

    fn window(levels: &[(u8, bool)]) -> VecDeque<Sample> {
        levels
            .iter()
            .map(|&(percent, on_cable)| Sample { percent, on_cable })
            .collect()
    }

    fn reading(trust: Trust) -> DeviceReading {
        let mut reading = DeviceReading::ok(Brand::new("x"), "x", "2.4 GHz", 40, false);
        reading.trust = trust;
        reading
    }

    #[test]
    fn a_steep_fall_off_the_cable_is_doubtful() {
        let mut device = reading(Trust::Proven);
        judge(
            &mut device,
            &window(&[(45, false), (44, false), (1, false)]),
        );
        assert_eq!(device.doubts, vec![DOUBT_JUMP]);
        assert!(device.confidence.unwrap() < DOUBTFUL_BELOW);
        assert!(device.unverified);
    }

    #[test]
    fn a_level_between_full_polls_is_judged_but_not_counted() {
        let poll = |percent, round| {
            let mut device = reading(Trust::Proven);
            device.percent = Some(percent);
            device.history_key = Some("between-full-polls".into());
            let mut snapshot = crate::devices::merge::snapshot_from_readings(vec![device]);
            apply(&mut snapshot, round);
            snapshot.devices[0].doubts.contains(&DOUBT_JUMP)
        };
        assert!(!poll(45, Round::Full));
        for _ in 0..5 {
            assert!(poll(1, Round::Between), "a fall is no more believed for being repeated");
        }
        assert!(!poll(45, Round::Between));
        assert!(poll(1, Round::Full));
    }

    #[test]
    fn a_stand_in_level_leaves_no_jump_behind() {
        let poll = |percent, unasked| {
            let mut device = DeviceReading::ok(Brand::new("logitech"), "stand-in jump test", "2.4 GHz", percent, false);
            device.unasked = unasked;
            let primary = crate::devices::BatteryReading::from(&device);
            let mut snapshot = DeviceSnapshot { devices: vec![device], online: Vec::new(), updated_at_ms: 0, primary };
            apply(&mut snapshot, Round::Full);
            snapshot.devices.remove(0)
        };
        assert!(!poll(18, false).unverified);
        assert!(!poll(60, true).unverified);
        let own = poll(18, false);
        assert!(!own.unverified && own.doubts.is_empty(), "{:?}", own.doubts);
    }

    #[test]
    fn a_fall_that_holds_is_believed_a_byte_that_keeps_jumping_is_not() {
        let mut settled = reading(Trust::Standard);
        judge(
            &mut settled,
            &window(&[(45, false), (12, false), (12, false), (11, false)]),
        );
        assert!(
            settled.doubts.is_empty(),
            "the new level held for three polls"
        );

        let mut flapping = reading(Trust::Standard);
        judge(
            &mut flapping,
            &window(&[(45, false), (1, false), (40, false), (2, false), (2, false)]),
        );
        assert_eq!(
            flapping.doubts,
            vec![DOUBT_JUMP],
            "only two polls since the last fall"
        );
    }

    #[test]
    fn a_steady_drain_and_a_cable_pull_are_believed() {
        let mut device = reading(Trust::Standard);
        judge(
            &mut device,
            &window(&[(80, false), (79, false), (77, false)]),
        );
        assert!(device.doubts.is_empty());
        assert_eq!(device.confidence, Some(75));
        assert!(!device.unverified);

        // A level that settles when the cable comes out is not a jump.
        let mut device = reading(Trust::Standard);
        judge(
            &mut device,
            &window(&[(100, true), (70, false), (69, false)]),
        );
        assert!(device.doubts.is_empty());
    }

    #[test]
    fn disagreeing_sources_doubt_all_but_a_proven_reader() {
        let mut documented = reading(Trust::Documented);
        documented.doubts.push(DOUBT_SOURCES);
        judge(&mut documented, &window(&[(40, false)]));
        assert!(documented.unverified);

        let mut proven = reading(Trust::Proven);
        proven.doubts.push(DOUBT_SOURCES);
        judge(&mut proven, &window(&[(40, false)]));
        assert!(!proven.unverified);
        assert_eq!(proven.confidence, Some(60));
    }

    #[test]
    fn a_stale_taught_byte_says_why() {
        let mut taught = reading(Trust::Taught);
        taught.unverified = true;
        judge(&mut taught, &window(&[(40, false)]));
        assert_eq!(taught.doubts, vec![DOUBT_STALE]);
    }
}
