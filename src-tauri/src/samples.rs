// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery history: timestamped readings per device, kept for 30 days by the
//! tray process in `battery-samples.json`, and the hour-by-hour usage profile
//! the evening charge reminder is built on.
//!
//! A reading is stored when the level or the cable changes, and otherwise at
//! most every 15 minutes, so a device sitting still costs a point a quarter
//! of an hour and a gap in the record is a gap in reality (asleep, off, the
//! app not running) rather than a level that did not move.

use std::collections::{HashMap, HashSet};

use serde::{Deserialize, Serialize};
use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::devices::DeviceSnapshot;
use crate::history::charge_history_key;
use crate::notify::{can_alert_for, held, low_threshold, notify_charge_reminder};
use crate::{LockExt, Shared};

const HOUR_MS: u64 = 3_600_000;
pub(crate) const RETENTION_MS: u64 = 30 * 24 * HOUR_MS;
/// A device that does not change is still written down this often.
const HEARTBEAT_MS: u64 = 15 * 60 * 1000;
/// Thirty days of a reading every quarter-hour is 2 880; changes add to that.
const MAX_POINTS: usize = 6_000;
const STORE_FILE: &str = "battery-samples.json";
const STORE_KEY: &str = "devices";
/// The long-term record: one row per device per day, for years.
const DAYS_FILE: &str = "battery-years.json";
const DAYS_KEY: &str = "days";
/// Ten years of days per device, about 40 KB each.
const MAX_DAYS: usize = 3_660;

/// How many days of use the reminder learns from, and how many it needs.
const PROFILE_DAYS: u64 = 14;
const MIN_PROFILE_DAYS: usize = 5;
/// Two readings further apart than this say nothing about which hour the
/// charge between them was used in.
const MAX_ATTRIBUTED_GAP_MS: u64 = 6 * HOUR_MS;
/// The reminder is an evening one: from this local hour on.
pub(crate) const REMINDER_HOUR: u32 = 20;

/// One reading: seconds since the epoch, the level, and 1 when on the cable.
/// Stored as a three-number array, which is also what the WebView receives.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Sample(pub u64, pub u8, pub u8);

impl Sample {
    fn ms(self) -> u64 {
        self.0 * 1000
    }

    fn charging(self) -> bool {
        self.2 != 0
    }
}

/// One local day of one device: `[day number (from CE), lowest, highest,
/// battery health % or 0 when not known]`. Kept long after the samples are
/// pruned, so the health trend spans years.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Day(pub i64, pub u8, pub u8, pub u8);

/// Fold a reading into its day; says whether anything changed.
fn note_day(list: &mut Vec<Day>, day: i64, percent: u8, health: Option<u8>) -> bool {
    // Not always the last one: a clock that was wrong once left a later day.
    match list.binary_search_by_key(&day, |known| known.0) {
        Ok(at) => {
            let known = &mut list[at];
            let before = *known;
            known.1 = known.1.min(percent);
            known.2 = known.2.max(percent);
            if let Some(health) = health {
                known.3 = health;
            }
            *known != before
        }
        // Older than all of a full record: it would be dropped again at once.
        Err(0) if list.len() >= MAX_DAYS => false,
        Err(at) => {
            list.insert(at, Day(day, percent, percent, health.unwrap_or(0)));
            if list.len() > MAX_DAYS {
                list.drain(..list.len() - MAX_DAYS);
            }
            true
        }
    }
}

/// A month of the long-term record, for Statistics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Month {
    /// `YYYY-MM`.
    pub(crate) month: String,
    pub(crate) lowest: u8,
    pub(crate) highest: u8,
    /// The last health figure of the month, if one was measured.
    pub(crate) health: Option<u8>,
    pub(crate) days: u16,
}

fn months(days: &[Day]) -> Vec<Month> {
    use chrono::{Datelike, NaiveDate};
    let mut out: Vec<Month> = Vec::new();
    for day in days {
        let Some(date) = i32::try_from(day.0).ok().and_then(NaiveDate::from_num_days_from_ce_opt) else {
            continue;
        };
        let month = format!("{:04}-{:02}", date.year(), date.month());
        let health = (day.3 > 0).then_some(day.3);
        match out.last_mut() {
            Some(last) if last.month == month => {
                last.lowest = last.lowest.min(day.1);
                last.highest = last.highest.max(day.2);
                last.health = health.or(last.health);
                last.days += 1;
            }
            _ => out.push(Month { month, lowest: day.1, highest: day.2, health, days: 1 }),
        }
    }
    out
}

#[derive(Default)]
pub(crate) struct SampleLog {
    devices: HashMap<String, Vec<Sample>>,
    days: HashMap<String, Vec<Day>>,
    dirty: bool,
    saved_ms: u64,
}

impl SampleLog {
    /// Note a reading, and say whether it was stored.
    pub(crate) fn record(&mut self, key: &str, percent: u8, charging: bool, now_ms: u64) -> bool {
        let list = self.devices.entry(key.to_string()).or_default();
        let due = match list.last() {
            None => true,
            Some(last) => {
                last.1 != percent
                    || last.charging() != charging
                    || crate::ms_since(last.ms(), now_ms) >= HEARTBEAT_MS
            }
        };
        if due {
            list.push(Sample(now_ms / 1000, percent, u8::from(charging)));
            self.dirty = true;
        }
        prune(list, now_ms);
        due
    }

    pub(crate) fn since(&self, key: &str, since_ms: u64) -> Vec<Sample> {
        self.devices
            .get(key)
            .map(|list| {
                let from = list.partition_point(|s| s.ms() < since_ms);
                list[from..].to_vec()
            })
            .unwrap_or_default()
    }

    pub(crate) fn all(&self) -> &HashMap<String, Vec<Sample>> {
        &self.devices
    }

    /// Put a device's record under its new key, with what is already there.
    pub(crate) fn rename(&mut self, from: &str, to: &str) {
        if from == to {
            return;
        }
        if let Some(mut old) = self.devices.remove(from) {
            let list = self.devices.entry(to.to_string()).or_default();
            list.append(&mut old);
            list.sort_by_key(|sample| sample.0);
            self.dirty = true;
        }
        if let Some(mut old) = self.days.remove(from) {
            let list = self.days.entry(to.to_string()).or_default();
            list.append(&mut old);
            list.sort_by_key(|day| day.0);
            list.dedup_by_key(|day| day.0);
            self.dirty = true;
        }
    }

    fn note_day(&mut self, key: &str, day: i64, percent: u8, health: Option<u8>) {
        if note_day(self.days.entry(key.to_string()).or_default(), day, percent, health) {
            self.dirty = true;
        }
    }

    pub(crate) fn months(&self, key: &str) -> Vec<Month> {
        self.days.get(key).map(|days| months(days)).unwrap_or_default()
    }
}

fn prune(list: &mut Vec<Sample>, now_ms: u64) {
    let cutoff = now_ms.saturating_sub(RETENTION_MS);
    let first_kept = list.partition_point(|s| s.ms() < cutoff);
    list.drain(..first_kept);
    if list.len() > MAX_POINTS {
        list.drain(..list.len() - MAX_POINTS);
    }
}

/// Typical use per hour of the local day, in percentage points, learned from
/// the drops between consecutive readings off the cable.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UsageProfile {
    per_hour: [f32; 24],
    /// Distinct local days the device was seen on.
    pub(crate) days: usize,
}

impl UsageProfile {
    /// Points expected to be used over `hours` hours starting at local `from_hour`.
    pub(crate) fn expected_use(&self, from_hour: u32, hours: u32) -> f32 {
        (0..hours).map(|i| self.per_hour[((from_hour + i) % 24) as usize]).sum()
    }
}

/// `local` turns a time in seconds into its local (day number, hour).
pub(crate) fn usage_profile(
    samples: &[Sample],
    now_ms: u64,
    local: impl Fn(u64) -> (i64, u32),
) -> UsageProfile {
    let window = now_ms.saturating_sub(PROFILE_DAYS * 24 * HOUR_MS);
    let recent: Vec<Sample> = samples.iter().copied().filter(|s| s.ms() >= window).collect();
    let days: HashSet<i64> = recent.iter().map(|s| local(s.0).0).collect();
    let mut totals = [0f32; 24];
    for pair in recent.windows(2) {
        let (a, b) = (pair[0], pair[1]);
        if a.charging() || b.charging() || b.1 >= a.1 || b.ms() - a.ms() > MAX_ATTRIBUTED_GAP_MS {
            continue;
        }
        totals[local(b.0).1 as usize] += f32::from(a.1 - b.1);
    }
    let count = days.len().max(1) as f32;
    UsageProfile {
        per_hour: totals.map(|total| total / count),
        days: days.len(),
    }
}

/// The points the device is expected to use between now (local `hour`) and
/// tomorrow's reminder hour, when the reminder should say so: `None` when
/// there is too little history, it is not evening yet, or the charge left
/// covers tomorrow with room above the warning level.
pub(crate) fn reminder_due(percent: u8, threshold: u8, hour: u32, profile: &UsageProfile) -> Option<f32> {
    if profile.days < MIN_PROFILE_DAYS || hour < REMINDER_HOUR {
        return None;
    }
    let hours = 24 - hour + REMINDER_HOUR;
    let expected = profile.expected_use(hour, hours);
    (expected >= 1.0 && f32::from(percent) - expected < f32::from(threshold)).then_some(expected)
}

/// Local day number and hour of a Unix time, by the machine's time zone.
pub(crate) fn local_day_hour(secs: u64) -> (i64, u32) {
    use chrono::{Datelike, Local, TimeZone, Timelike};
    match Local.timestamp_opt(secs as i64, 0).single() {
        Some(at) => (i64::from(at.date_naive().num_days_from_ce()), at.hour()),
        None => ((secs / 86_400) as i64, ((secs / 3600) % 24) as u32),
    }
}

/// Session-store key for the day each device was last reminded on, so a
/// restart (an update) the same evening does not remind it twice.
const REMINDED_KEY: &str = "reminded";

pub(crate) fn load(app: &AppHandle, shared: &Shared, now_ms: u64) {
    shared.samples.locked().saved_ms = now_ms;
    if let Some(reminded) = crate::store::session_value(app, REMINDED_KEY).and_then(|v| serde_json::from_value(v).ok()) {
        *shared.reminded.locked() = reminded;
    }
    if let Some(value) = app.store(DAYS_FILE).ok().and_then(|store| store.get(DAYS_KEY)) {
        match serde_json::from_value::<HashMap<String, Vec<Day>>>(value) {
            Ok(mut days) => {
                for list in days.values_mut() {
                    list.sort_by_key(|day| day.0);
                    list.dedup_by_key(|day| day.0);
                    if list.len() > MAX_DAYS {
                        list.drain(..list.len() - MAX_DAYS);
                    }
                }
                shared.samples.locked().days = days;
            }
            Err(err) => crate::devices::diagnostics::emit_line(&format!("[history] long-term record unreadable: {err}")),
        }
    }
    let Ok(store) = app.store(STORE_FILE) else {
        return;
    };
    let Some(value) = store.get(STORE_KEY) else {
        return;
    };
    match serde_json::from_value::<HashMap<String, Vec<Sample>>>(value) {
        Ok(mut devices) => {
            for list in devices.values_mut() {
                list.sort_by_key(|s| s.0);
                prune(list, now_ms);
            }
            devices.retain(|_, list| !list.is_empty());
            shared.samples.locked().devices = devices;
        }
        Err(err) => crate::devices::diagnostics::emit_line(&format!("[history] unreadable: {err}")),
    }
}

/// Write the history if it changed, now or once it is due.
pub(crate) fn save(app: &AppHandle, shared: &Shared, now_ms: u64, force: bool) {
    let mut log = shared.samples.locked();
    if !log.dirty || (!force && !crate::store::records_due(log.saved_ms, now_ms)) {
        return;
    }
    let Ok(value) = serde_json::to_value(&log.devices) else {
        return;
    };
    let days = serde_json::to_value(&log.days).ok();
    log.dirty = false;
    drop(log);
    if let (Some(days), Ok(store)) = (days, app.store(DAYS_FILE)) {
        store.set(DAYS_KEY, days);
        if let Err(err) = store.save() {
            crate::devices::diagnostics::emit_line(&format!("[history] long-term save failed: {err}"));
        }
    }
    let ok = match app.store(STORE_FILE) {
        Ok(store) => {
            store.set(STORE_KEY, value);
            match store.save() {
                Ok(()) => true,
                Err(err) => {
                    crate::devices::diagnostics::emit_line(&format!("[history] save failed: {err}"));
                    false
                }
            }
        }
        Err(err) => {
            crate::devices::diagnostics::emit_line(&format!("[history] store unavailable: {err}"));
            false
        }
    };
    commit_save(&mut shared.samples.locked(), now_ms, ok);
}

/// A failed write stays dirty so quit tries again. A point recorded while the
/// write ran stays dirty too. The clock moves either way, so a full disk is
/// not retried on every poll.
fn commit_save(log: &mut SampleLog, now_ms: u64, ok: bool) {
    log.saved_ms = now_ms;
    if !ok {
        log.dirty = true;
    }
}

/// Record this poll's readings, save when due, and raise the evening
/// reminder for any device that will not last until tomorrow evening.
pub(crate) fn apply(app: &AppHandle, shared: &Shared, snapshot: &DeviceSnapshot, now_ms: u64) {
    let mut reminders = Vec::new();
    {
        let mut log = shared.samples.locked();
        // During a game the reminder is not spent: it comes after, the same evening.
        let reminder_on = shared.alerts.locked().charge_reminder && !held(shared);
        let (today, hour) = local_day_hour(now_ms / 1000);
        let mut reminded = shared.reminded.locked();
        for device in snapshot.devices.iter().filter(|d| can_alert_for(d)) {
            let Some(percent) = device.percent else {
                continue;
            };
            let key = charge_history_key(device, &snapshot.devices);
            log.record(&key, percent, device.charging, now_ms);
            log.note_day(&key, today, percent, device.health_percent);
            // Before the evening `reminder_due` says no anyway; skip the profile.
            if !reminder_on || device.charging || hour < REMINDER_HOUR || reminded.get(&key) == Some(&today) {
                continue;
            }
            let profile = usage_profile(log.devices.get(&key).map_or(&[][..], Vec::as_slice), now_ms, local_day_hour);
            if let Some(expected) = reminder_due(percent, low_threshold(shared, device, &key), hour, &profile) {
                reminded.insert(key, today);
                reminders.push((device.clone(), expected));
            }
        }
        if !reminders.is_empty() {
            crate::store::session_set(app, REMINDED_KEY, serde_json::to_value(&*reminded).unwrap_or_default());
        }
    }
    for (device, expected) in reminders {
        if crate::notify::is_hidden(shared, &device, &snapshot.devices)
            || crate::notify::is_muted(shared, &device, &snapshot.devices)
        {
            continue;
        }
        notify_charge_reminder(app, shared, &device, expected);
    }
    save(app, shared, now_ms, false);
}

/// The long-term record of one device, by month.
#[tauri::command]
pub(crate) fn long_history(state: tauri::State<'_, std::sync::Arc<Shared>>, key: String) -> Vec<Month> {
    state.samples.locked().months(&key)
}

#[cfg(test)]
mod tests {
    #[test]
    fn days_fold_into_months_and_the_record_is_capped() {
        use super::{months, note_day, Day, MAX_DAYS};
        let mut days = Vec::new();
        assert!(note_day(&mut days, 739_000, 80, None));
        assert!(note_day(&mut days, 739_000, 40, Some(97)));
        assert!(!note_day(&mut days, 739_000, 60, None), "inside the day's range");
        assert_eq!(days, [Day(739_000, 40, 80, 97)]);
        assert!(note_day(&mut days, 739_001, 30, None));
        let by_month = months(&days);
        assert_eq!(by_month.iter().map(|m| m.days).sum::<u16>(), 2);
        assert!(by_month.iter().any(|m| m.health == Some(97)));
        assert_eq!(by_month.iter().map(|m| m.lowest).min(), Some(30));

        let mut long = Vec::new();
        for day in 0..(MAX_DAYS as i64 + 10) {
            note_day(&mut long, 700_000 + day, 50, None);
        }
        assert_eq!(long.len(), MAX_DAYS);
        assert_eq!(long[0].0, 700_010);
        assert!(!note_day(&mut long, 700_000, 50, None), "older than all of a full record: nothing to save");
        assert_eq!((long.len(), long[0].0), (MAX_DAYS, 700_010));
    }

    #[test]
    fn one_day_from_a_wrong_clock_does_not_stop_the_record() {
        use super::{note_day, Day};
        let mut days = vec![Day(739_000, 40, 80, 97)];
        assert!(note_day(&mut days, 740_500, 60, None), "the clock was years ahead once");
        assert!(note_day(&mut days, 739_001, 50, None));
        assert!(note_day(&mut days, 739_001, 45, None));
        assert!(!note_day(&mut days, 739_001, 47, None));
        assert_eq!(days, [Day(739_000, 40, 80, 97), Day(739_001, 45, 50, 0), Day(740_500, 60, 60, 0)]);
    }

    use super::*;

    const MINUTE: u64 = 60_000;
    const DAY: u64 = 24 * HOUR_MS;
    /// UTC as the local zone, so the tests do not depend on the machine's.
    fn utc(secs: u64) -> (i64, u32) {
        ((secs / 86_400) as i64, ((secs / 3600) % 24) as u32)
    }

    #[test]
    fn readings_are_kept_on_change_and_every_quarter_hour() {
        let mut log = SampleLog::default();
        let start = 100 * DAY;
        assert!(log.record("m", 80, false, start));
        assert!(!log.record("m", 80, false, start + 5 * MINUTE), "nothing changed");
        assert!(log.record("m", 79, false, start + 6 * MINUTE), "the level moved");
        assert!(log.record("m", 79, true, start + 7 * MINUTE), "the cable went in");
        assert!(log.record("m", 79, true, start + 22 * MINUTE), "a heartbeat");
        assert_eq!(log.since("m", 0).len(), 4);
        assert_eq!(log.since("m", start + 6 * MINUTE).len(), 3);
        assert!(log.since("other", 0).is_empty());
    }

    #[test]
    fn readings_older_than_thirty_days_are_dropped() {
        let mut log = SampleLog::default();
        log.record("m", 80, false, 0);
        log.record("m", 70, false, DAY);
        log.record("m", 60, false, RETENTION_MS + DAY / 2);
        let kept = log.since("m", 0);
        assert_eq!(kept.len(), 2);
        assert_eq!(kept[0].1, 70);
    }

    /// A week of a mouse used from 9 to 17, two points an hour.
    fn office_week(days: u64) -> Vec<Sample> {
        let mut out = Vec::new();
        for day in 0..days {
            let mut level = 100u8;
            for hour in 0..24u64 {
                let at = (day * DAY + hour * HOUR_MS) / 1000;
                if (9..17).contains(&hour) {
                    level -= 2;
                }
                out.push(Sample(at, level, 0));
            }
        }
        out
    }

    #[test]
    fn the_profile_learns_which_hours_use_the_battery() {
        let samples = office_week(7);
        let now = 7 * DAY;
        let profile = usage_profile(&samples, now, utc);
        assert_eq!(profile.days, 7);
        assert!((profile.expected_use(0, 24) - 16.0).abs() < 0.01, "{profile:?}");
        assert!((profile.expected_use(10, 2) - 4.0).abs() < 0.01);
        assert_eq!(profile.expected_use(18, 6), 0.0, "evenings are idle");
    }

    #[test]
    fn charging_and_long_gaps_teach_nothing() {
        let samples = vec![
            Sample(0, 90, 0),
            Sample(3600, 80, 1),
            Sample(7200, 70, 0),
            Sample(7200 + 7 * 3600, 60, 0),
        ];
        let profile = usage_profile(&samples, 2 * DAY, utc);
        assert_eq!(profile.expected_use(0, 24), 0.0);
    }

    #[test]
    fn the_reminder_comes_in_the_evening_when_tomorrow_will_not_fit() {
        let profile = usage_profile(&office_week(7), 7 * DAY, utc);
        // 16 points tomorrow, warning at 20%: 30% would leave 14.
        assert!((reminder_due(30, 20, 21, &profile).unwrap() - 16.0).abs() < 0.01);
        assert_eq!(reminder_due(40, 20, 21, &profile), None, "40 leaves 24");
        assert_eq!(reminder_due(30, 20, 15, &profile), None, "not evening yet");
    }

    #[test]
    fn the_reminder_needs_five_days_of_history() {
        let profile = usage_profile(&office_week(4), 4 * DAY, utc);
        assert_eq!(profile.days, 4);
        assert_eq!(reminder_due(5, 20, 21, &profile), None);
    }

    #[test]
    fn a_failed_save_stays_dirty_and_a_point_taken_during_the_write_is_kept() {
        let mut log = SampleLog::default();
        commit_save(&mut log, 10, false);
        assert!(log.dirty);
        assert_eq!(log.saved_ms, 10);
        log.dirty = true;
        commit_save(&mut log, 20, true);
        assert!(log.dirty);
        assert_eq!(log.saved_ms, 20);
    }

    #[test]
    fn a_renamed_device_keeps_its_samples_in_order() {
        let mut log = SampleLog::default();
        log.record("old", 60, false, 1_000);
        log.record("new", 50, false, 9_000);
        log.record("old", 55, false, 5_000);
        log.note_day("old", 739_000, 60, None);
        log.rename("old", "new");
        let levels: Vec<u8> = log.since("new", 0).iter().map(|sample| sample.1).collect();
        assert_eq!(levels, [60, 55, 50]);
        assert!(log.since("old", 0).is_empty());
        assert_eq!(log.months("new").len(), 1);
        log.rename("new", "new");
        assert_eq!(log.since("new", 0).len(), 3);
    }

    #[test]
    fn samples_are_stored_as_three_number_arrays() {
        assert_eq!(serde_json::to_string(&Sample(1, 50, 1)).unwrap(), "[1,50,1]");
    }
}
