// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Learning a battery byte by watching it, without asking the user.
//!
//! A receiver that is connected but has no battery reading is watched, poll
//! after poll. Only Feature reports its own descriptor declares are asked
//! for, and only on vendor collections; nothing is ever written to a device,
//! and vendors a dedicated reader speaks for are left alone (see `learned`
//! for why a stray request can silence an Aula receiver).
//!
//! Every byte of those reports gets a history. A byte earns its place by
//! behaving like a battery: it stays between 0 and 100, it moves rarely and
//! by a point or a few, it falls while the device is used, and it rises when
//! the device charges. Once exactly one byte of a device has done all of that
//! over six hours, its location is stored as a taught device and read like
//! one from then on. The user can still teach or remove it by hand.

use std::collections::{HashMap, HashSet};
use std::sync::{Mutex, OnceLock};

use super::hid;
use super::hid_descriptor;
use super::learned::{self, LearnedDevice};
use super::DeviceSnapshot;

/// Only the head of a report is scanned, as in `discover`.
const SCAN_BYTES: usize = 16;
const REPORT_MAX: usize = 64;
/// A battery does not move on most polls; a counter or a status byte does.
const MAX_CHANGE_SHARE: f32 = 0.3;
/// Reads before the change share is judged.
const MIN_READS: u32 = 10;
/// One poll's step, falling or rising. Larger is a different kind of value.
const MAX_STEP: u8 = 15;
const HOUR_MS: u64 = 60 * 60 * 1000;
/// Falls seen, and time watched, before the byte is believed.
const FALLS_TO_LEARN: usize = 2;
const SPAN_TO_LEARN_MS: u64 = 6 * HOUR_MS;
/// Locations tracked at once, over all devices.
const MAX_LOCATIONS: usize = 512;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Location {
    vendor_id: u16,
    product_id: u16,
    usage_page: u16,
    usage: u16,
    interface: i32,
    report_id: u8,
    offset: usize,
}

#[derive(Debug, Default, Clone)]
struct Series {
    /// The value each time it changed, with when; the first read included.
    points: Vec<(u64, u8)>,
    reads: u32,
    rejected: bool,
}

#[derive(Debug, PartialEq, Eq)]
enum Verdict {
    /// Not a battery: out of range, too lively, or a jump.
    No,
    /// Nothing against it yet.
    Watching,
    /// Has fallen and risen like a battery, over long enough.
    Battery,
}

/// Judge one byte's history. Pure, so it is tested without hardware.
fn verdict(series: &Series, now_ms: u64) -> Verdict {
    let values = || series.points.iter().map(|(_, value)| *value);
    if values().any(|value| value > 100) {
        return Verdict::No;
    }
    let changes = series.points.len().saturating_sub(1);
    if series.reads >= MIN_READS && changes as f32 > series.reads as f32 * MAX_CHANGE_SHARE {
        return Verdict::No;
    }
    let steps: Vec<i16> = series
        .points
        .iter()
        .zip(series.points.iter().skip(1))
        .map(|((_, before), (_, after))| i16::from(*after) - i16::from(*before))
        .collect();
    if steps
        .iter()
        .any(|step| step.unsigned_abs() > u16::from(MAX_STEP))
    {
        return Verdict::No;
    }
    let falls = steps.iter().filter(|step| **step < 0).count();
    // A rise only counts as a charge after the byte was seen falling.
    let charged = steps
        .iter()
        .position(|step| *step < 0)
        .is_some_and(|first_fall| steps.iter().skip(first_fall).any(|step| *step > 0));
    let span = series
        .points
        .first()
        .map_or(0, |(since, _)| now_ms.saturating_sub(*since));
    if falls >= FALLS_TO_LEARN && charged && span >= SPAN_TO_LEARN_MS {
        Verdict::Battery
    } else {
        Verdict::Watching
    }
}

fn record(series: &mut Series, value: u8, now_ms: u64) {
    series.reads = series.reads.saturating_add(1);
    if series.points.last().map(|(_, last)| *last) != Some(value) {
        series.points.push((now_ms, value));
    }
}

/// Among a device's believed bytes, the one to keep. Two offsets carrying the
/// same history are one value written twice: keep the first. Two different
/// histories are a doubt, and nothing is kept.
fn choose(found: &[(Location, &Series)]) -> Option<Location> {
    let (first, history) = found
        .iter()
        .min_by_key(|(location, _)| (location.report_id, location.offset))?;
    let values = |series: &Series| {
        series
            .points
            .iter()
            .map(|(_, value)| *value)
            .collect::<Vec<_>>()
    };
    found
        .iter()
        .all(|(_, other)| values(other) == values(history))
        .then_some(*first)
}

fn state() -> &'static Mutex<HashMap<Location, Series>> {
    static STATE: OnceLock<Mutex<HashMap<Location, Series>>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Read every declared Feature report of the vendor collections behind
/// `(vendor, product)`, as (location without offset, payload).
fn sample(vendor_id: u16, product_id: u16) -> Vec<(Location, Vec<u8>)> {
    let interfaces = hid::infos(|info| {
        info.vendor_id() == vendor_id
            && info.product_id() == product_id
            && info.usage_page() >= 0xFF00
    });
    let mut out = Vec::new();
    for info in interfaces {
        let Ok(dev) = hid::open(info.path()) else {
            continue;
        };
        let mut raw = [0u8; 4096];
        let Ok(read) = dev.get_report_descriptor(&mut raw) else {
            continue;
        };
        let layout = hid_descriptor::parse(raw.get(..read).unwrap_or_default());
        for (report_id, bytes) in layout.feature_reports {
            if bytes == 0 || bytes >= REPORT_MAX {
                continue;
            }
            let mut buf = [0u8; REPORT_MAX];
            buf[0] = report_id;
            let Ok(got) = dev.get_feature_report(&mut buf) else {
                continue;
            };
            // Byte 0 is the report ID; the payload follows.
            let Some(payload) = buf.get(1..got.min(REPORT_MAX)).filter(|p| !p.is_empty()) else {
                continue;
            };
            let location = Location {
                vendor_id,
                product_id,
                usage_page: info.usage_page(),
                usage: info.usage(),
                interface: info.interface_number(),
                report_id,
                offset: 0,
            };
            out.push((location, payload.iter().take(SCAN_BYTES).copied().collect()));
        }
    }
    out
}

/// Watch every connected device that has no level, and store a byte that has
/// proven itself. Called once per complete poll, off the UI thread.
pub fn observe(snapshot: &DeviceSnapshot, now_ms: u64) {
    let taught: HashSet<(u16, u16)> = learned::all()
        .iter()
        .map(|device| (device.vendor_id, device.product_id))
        .collect();
    let mut targets: Vec<(u16, u16, String)> = snapshot
        .devices
        .iter()
        .filter(|device| device.present && device.percent.is_none() && device.vendor_id != 0)
        .filter(|device| !hid::covered_by_a_reader(device.vendor_id))
        .filter(|device| !taught.contains(&(device.vendor_id, device.product_id)))
        .map(|device| (device.vendor_id, device.product_id, device.display_name()))
        .collect();
    targets.dedup_by_key(|(vid, pid, _)| (*vid, *pid));

    for (vendor_id, product_id, name) in targets {
        let reports = sample(vendor_id, product_id);
        let mut state = match state().lock() {
            Ok(state) => state,
            Err(poisoned) => poisoned.into_inner(),
        };
        for (report, payload) in reports {
            for (offset, value) in payload.into_iter().enumerate() {
                let location = Location { offset, ..report };
                if !state.contains_key(&location) && state.len() >= MAX_LOCATIONS {
                    continue;
                }
                let series = state.entry(location).or_default();
                if series.rejected {
                    continue;
                }
                record(series, value, now_ms);
                if verdict(series, now_ms) == Verdict::No {
                    series.rejected = true;
                    // Keep the verdict, drop the history.
                    series.points = Vec::new();
                }
            }
        }

        let believed: Vec<(Location, &Series)> = state
            .iter()
            .filter(|(location, series)| {
                location.vendor_id == vendor_id
                    && location.product_id == product_id
                    && !series.rejected
                    && verdict(series, now_ms) == Verdict::Battery
            })
            .map(|(location, series)| (*location, series))
            .collect();
        if believed.is_empty() {
            continue;
        }
        let Some(location) = choose(&believed) else {
            super::diagnostics::emit_line(&format!(
                "[autolearn] {vendor_id:04X}:{product_id:04X} has {} bytes that act like a battery; none kept",
                believed.len()
            ));
            continue;
        };
        let device = LearnedDevice {
            id: LearnedDevice::key(
                vendor_id,
                product_id,
                location.usage_page,
                location.report_id,
                location.offset,
            ),
            name: name.chars().take(120).collect(),
            vendor_id,
            product_id,
            usage_page: location.usage_page,
            report_id: location.report_id,
            byte_offset: location.offset,
            max_value: 0,
            interface: Some(location.interface),
            usage: Some(location.usage),
            last_payload: None,
            last_change_ms: None,
            polls: 0,
        };
        let line = match learned::add(device) {
            Ok(_) => format!(
                "[autolearn] {vendor_id:04X}:{product_id:04X} learned {:?}",
                location
            ),
            Err(error) => {
                format!("[autolearn] {vendor_id:04X}:{product_id:04X} not stored: {error}")
            }
        };
        super::diagnostics::emit_line(&line);
        state.retain(|location, _| {
            location.vendor_id != vendor_id || location.product_id != product_id
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MIN: u64 = 60 * 1000;

    fn series(polls: &[(u64, u8)]) -> Series {
        let mut out = Series::default();
        for (at, value) in polls {
            record(&mut out, *value, *at);
        }
        out
    }

    /// A day of use: a slow fall, a charge, falling again, one read a minute.
    fn day(values: &[u8], minutes_each: u64) -> Vec<(u64, u8)> {
        let mut out = Vec::new();
        let mut at = 0;
        for value in values {
            for _ in 0..minutes_each {
                out.push((at, *value));
                at += MIN;
            }
        }
        out
    }

    #[test]
    fn a_byte_that_drains_and_charges_is_learned() {
        let polls = day(&[62, 61, 60, 59, 63, 68, 70, 69], 60);
        let history = series(&polls);
        assert_eq!(verdict(&history, polls.last().unwrap().0), Verdict::Battery);
    }

    #[test]
    fn too_short_or_never_charged_is_still_watched() {
        let drain = day(&[62, 61, 60, 59, 58, 57, 56], 60);
        assert_eq!(
            verdict(&series(&drain), drain.last().unwrap().0),
            Verdict::Watching
        );
        let quick = day(&[62, 61, 60, 65], 10);
        assert_eq!(
            verdict(&series(&quick), quick.last().unwrap().0),
            Verdict::Watching
        );
    }

    #[test]
    fn counters_constants_jumps_and_big_values_are_not_batteries() {
        let counter: Vec<(u64, u8)> = (0..30).map(|i| (i * MIN, (i % 90) as u8)).collect();
        assert_eq!(verdict(&series(&counter), 30 * MIN), Verdict::No);
        let constant = day(&[2], 600);
        assert_eq!(verdict(&series(&constant), 600 * MIN), Verdict::Watching);
        let jump = day(&[60, 59, 20, 21], 120);
        assert_eq!(verdict(&series(&jump), 480 * MIN), Verdict::No);
        let config = day(&[160], 20);
        assert_eq!(verdict(&series(&config), 20 * MIN), Verdict::No);
    }

    #[test]
    fn one_value_written_twice_is_kept_once_two_values_are_a_doubt() {
        let location = |offset| Location {
            vendor_id: 1,
            product_id: 2,
            usage_page: 0xFF01,
            usage: 1,
            interface: 2,
            report_id: 6,
            offset,
        };
        let a = series(&day(&[62, 61, 60, 63], 120));
        let same = a.clone();
        let other = series(&day(&[40, 39, 38, 41], 120));
        assert_eq!(
            choose(&[(location(5), &a), (location(3), &same)]),
            Some(location(3))
        );
        assert_eq!(choose(&[(location(3), &a), (location(5), &other)]), None);
    }
}
