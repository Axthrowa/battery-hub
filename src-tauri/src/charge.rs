// Copyright (c) 2026 AxthrowA. All rights reserved.
//! How a device's charging claim is judged against what its level does,
//! and the per-poll charge state built from that judgement.

use std::collections::HashMap;
use std::sync::atomic::Ordering;

use tauri::AppHandle;

use crate::devices::{DeviceReading, DeviceSnapshot};
use crate::history::{
    adopt_endpoint_history, apply_charge_history, charge_history_key, device_state_key,
};
use crate::notify::{can_alert_for, notify_eighty, notify_full_charge};
use crate::{now_ms, LockExt, Shared};

// FULL_ENOUGH, FULL_STALL_MS, CHARGE_GRACE_MS, CHARGE_STALL_MS and
// CHARGE_DROP_TOLERANCE, with their reasons, from charge-rules.json (see build.rs).
include!(concat!(env!("OUT_DIR"), "/charge_rules.rs"));

/// A completion that Windows temporarily blocks may be delivered shortly
/// after notifications are enabled, but must not appear hours later. A game or
/// a snooze does not use this time up while the device still sits there full.
const FULL_NOTIFICATION_PENDING_MS: u64 = 10 * 60 * 1000;

/// What has been seen of one device's charge.
pub(crate) struct ChargeWatch {
    /// Highest level reached since the claim began, and when it got there.
    peak: u8,
    since_ms: u64,
    /// The level has been seen to rise while the claim stood — the one piece of
    /// evidence that separates a charge from a flag with nothing behind it.
    climbed: bool,
    /// The claim stopped being believed — see `judge_charge`.
    stale: bool,
    /// The device is claiming the cable right now. A watch is kept after the
    /// claim goes out, so the next one can be told apart from the first.
    active: bool,
    /// A sustained 100% reading is one event, not one event per poll.
    completion_seen: bool,
}

/// What a device claiming the cable is actually doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charge {
    /// On the cable and still taking a charge.
    Filling,
    /// On the cable with nothing left to take.
    Full,
    /// Says it is on the cable, but the level has not moved in long enough that
    /// the flag is no longer evidence of anything.
    Disbelieved,
}

/// Judge one device's charging claim against what has been seen of its level.
///
/// Split out from `apply_charge_state` because this is the whole of the
/// decision and none of the plumbing: no app handle, no toasts, no snapshot —
/// just the watch, the level and the clock, so it can be tested directly.
///
/// The claim by itself is worth very little. An Ajazz receiver serves the last
/// frame it heard, so it went on reporting "92%, charging" for a quarter of an
/// hour with the mouse on the desk — and over the hours before that the level
/// it reported walked *down*, 95 to 94 to 93 to 92, the whole time still
/// claiming the cable. So the level is the evidence and the flag is only the
/// question: a charge that is happening gains points, and one that is losing
/// them is not happening at all.
#[cfg(test)]
fn judge_charge(watch: &mut ChargeWatch, percent: u8, now: u64) -> Charge {
    judge_charge_on(watch, percent, now, false)
}

/// A reading taken over the cable itself is not a receiver repeating an old
/// frame, so the level standing still is no reason to doubt it: a headset put
/// on USB at 99% has nothing to climb, and the three-minute grace turned its
/// bolt off and on with every poll. Losing charge still counts against it.
fn judge_charge_on(watch: &mut ChargeWatch, percent: u8, now: u64, wired: bool) -> Charge {
    if percent > watch.peak {
        // It gained: the flag belongs to a charge that is really under way.
        watch.peak = percent;
        watch.since_ms = now;
        watch.climbed = true;
        if watch.stale {
            watch.completion_seen = false;
        }
        watch.stale = false;
    } else if watch.peak - percent >= CHARGE_DROP_TOLERANCE {
        // It lost charge while claiming the cable, which nothing on a charger
        // does. There is no waiting period for this one because there is
        // nothing left to wait for. The peak follows the level down so that a
        // charge starting later reads as a gain on the very next poll.
        watch.peak = percent;
        watch.since_ms = now;
        watch.stale = true;
    }

    let waited = now.saturating_sub(watch.since_ms);
    // A level that has stopped moving means one of two things, and which one
    // depends on whether it was ever seen to move at all: at the top of a gauge
    // that did climb, the charge is finished; anywhere else, the flag never had
    // anything behind it.
    let near_done = watch.climbed && percent >= FULL_ENOUGH;
    let patience = if watch.climbed {
        CHARGE_STALL_MS
    } else {
        CHARGE_GRACE_MS
    };
    if !near_done && !wired && waited >= patience {
        watch.stale = true;
    }

    if percent >= 100 {
        Charge::Full
    } else if watch.stale {
        Charge::Disbelieved
    } else if near_done && waited >= FULL_STALL_MS {
        Charge::Full
    } else {
        Charge::Filling
    }
}

/// Bring a kept watch back for a claim that has just come round again.
///
/// A device that really went on a charger in between says so in its level, and
/// `judge_charge` reads that as a gain on the next poll. One whose receiver is
/// repeating an old frame says nothing new, and must not buy another grace
/// period every time the flag flickers — that is the false bolt coming back a
/// few minutes at a time, which is exactly what it looks like from the panel.
fn reactivate(watch: &mut ChargeWatch, now: u64) {
    watch.active = true;
    if !watch.stale {
        watch.since_ms = now;
    }
}

/// Whether the flag going out means a charge just completed. A watch that was
/// never believed, or never saw the level rise, announces nothing: there is no
/// evidence a charge was happening, so there is none that one finished.
fn completed_on_unplug(watch: &ChargeWatch) -> bool {
    watch.climbed && !watch.stale && watch.peak >= FULL_ENOUGH
}

/// A device put on the cable already full has nothing to climb, so it never
/// announces a finish — but taking it off full is still the moment the
/// statistics count the next discharge from.
fn left_the_cable_full(watch: &ChargeWatch) -> bool {
    !watch.stale && watch.peak >= FULL_ENOUGH
}

fn full_level_transition(previous: Option<u8>, current: u8) -> bool {
    current == 100 && previous.is_some_and(|old| old < 100)
}

/// Remember a live reading and say whether it is the moment the gauge first
/// shows 100% after a lower one. Levels stay put while a device is absent, so
/// unplugging the dongle to charge on a cable does not erase the comparison.
fn note_level(seen: &mut HashMap<String, u8>, key: &str, percent: u8) -> bool {
    let due = full_level_transition(seen.get(key).copied(), percent);
    seen.insert(key.to_string(), percent);
    due
}

fn full_charge_due(watch: &ChargeWatch, decision: Charge) -> bool {
    decision == Charge::Full && watch.climbed && !watch.stale
}

fn claim_full_completion(watch: &mut ChargeWatch, decision: Charge) -> bool {
    if full_charge_due(watch, decision) && !watch.completion_seen {
        watch.completion_seen = true;
        true
    } else {
        false
    }
}

/// Where a charge can stop to spare the cell; see `notify_eighty`.
const EIGHTY: u8 = 80;

/// A believed charge has just climbed past 80%. The level before must have
/// been read and below it, so a device put on the cable already above 80 says
/// nothing, and neither does a flag with no climb behind it.
fn reached_eighty(prior: Option<u8>, percent: u8, believed: bool) -> bool {
    believed && percent >= EIGHTY && prior.is_some_and(|level| level < EIGHTY)
}

pub(crate) fn full_can_rearm(percent: Option<u8>, charging: bool, completed_now: bool) -> bool {
    percent.is_some_and(|level| level < FULL_ENOUGH) && !charging && !completed_now
}

pub(crate) fn full_pending_is_recent(since: u64, now: u64) -> bool {
    now.saturating_sub(since) <= FULL_NOTIFICATION_PENDING_MS
}

/// Decide what "charging" means for each device this poll, and say so once it
/// is over.
///
/// Readers only report the flag the hardware sets, and hardware is unhelpful
/// here in three different ways. Some devices sit at 100% still calling
/// themselves charging. Others read their level off the cell voltage, top out
/// at 99 and never move again — the charge is done, the number just cannot say
/// so until the cable comes out and the reading settles back. And a 2.4 GHz
/// receiver keeps serving the last frame it heard from a device that has since
/// gone off the air, so a charging bit set during some earlier moment on the
/// dock is repeated for hours after the device is back on the desk.
///
/// All three are recognised the same way: by watching whether the level moves.
/// A charge that is really happening gains points. One that claims the cable
/// and has not gained a point in ten minutes, while nowhere near full, is not
/// describing this moment and is not shown as charging.
pub(crate) fn apply_charge_state(app: &AppHandle, shared: &Shared, snapshot: &mut DeviceSnapshot) {
    let now = now_ms();
    let Judged { finished, unplugged, eighty } = judge_charges(shared, snapshot, now);
    apply_charge_history(app, shared, snapshot, &finished, &unplugged, now);

    // `online` is a compatibility/tray view of the same records. Keep heavy
    // Windows thumbnails only in `devices`, otherwise every IPC snapshot
    // serializes the artwork twice.
    snapshot.online = snapshot
        .devices
        .iter()
        .filter(|d| d.ok)
        .cloned()
        .map(|mut device| {
            device.image = None;
            device
        })
        .collect();
    // Devices that have finished stay on the fast cadence rather than dropping
    // to the idle one: a finished charge is precisely the state someone is
    // waiting to see end, and the cable coming out is what ends it.
    shared.charging.store(
        snapshot.devices.iter().any(|d| d.charging),
        Ordering::Release,
    );
    let finished: Vec<String> = finished
        .into_iter()
        .filter(|key| !shared.alerts.locked().hides(key))
        .collect();
    let toasted: Vec<String> = finished
        .iter()
        .filter(|key| !shared.alerts.locked().mutes(key))
        .cloned()
        .collect();
    notify_full_charge(app, shared, snapshot, &toasted);
    for device in &snapshot.devices {
        let Some(key) = device.history_key.as_ref() else { continue };
        let completed = finished.contains(key);
        let rearm = rearms(device, completed);
        if crate::webhook::first_finish(key, completed, rearm) {
            crate::webhook::fire(shared, crate::webhook::ChargeEvent::Full, device);
        }
    }
    let shown: Vec<&DeviceReading> =
        eighty.iter().filter(|d| !crate::notify::is_hidden(shared, d, &snapshot.devices)).collect();
    for device in &shown {
        crate::webhook::fire(shared, crate::webhook::ChargeEvent::Eighty, device);
    }
    if shared.alerts.locked().notify_eighty {
        for device in shown {
            if !crate::notify::is_muted(shared, device, &snapshot.devices) {
                notify_eighty(app, shared, device);
            }
        }
    }
}

/// Whether this reading shows the device has run down off the cable.
fn rearms(device: &DeviceReading, completed: bool) -> bool {
    !device.unasked && full_can_rearm(device.percent, device.charging, completed)
}

/// What this poll's charges came to: history keys, and the devices at 80%.
struct Judged {
    finished: Vec<String>,
    unplugged: Vec<String>,
    eighty: Vec<DeviceReading>,
}

/// The part of `apply_charge_state` that needs no app to announce through.
fn judge_charges(shared: &Shared, snapshot: &mut DeviceSnapshot, now: u64) -> Judged {
    let mut watch = shared.charge_watch.locked();
    let mut previous = shared.last_valid_percent.locked();
    let mut eighty_done = shared.eighty_notified.locked();
    let mut eighty = Vec::new();
    let mut finished: Vec<String> = Vec::new();
    let mut unplugged: Vec<String> = Vec::new();
    let keys: Vec<(String, String)> = snapshot
        .devices
        .iter()
        .map(|device| {
            (
                charge_history_key(device, &snapshot.devices),
                device_state_key(device),
            )
        })
        .collect();

    for (device, (key, endpoint)) in snapshot.devices.iter_mut().zip(keys) {
        {
            let mut history = shared.charge_history.locked();
            adopt_endpoint_history(&mut history, &key, &endpoint);
            if let Some(level) = history.get(&key).and_then(|entry| entry.last_percent) {
                previous.entry(key.clone()).or_insert(level);
            }
        }
        // Another source's word (see `unasked`) says nothing about the charge
        // the device's own reader is following.
        let Some(percent) = device.percent.filter(|_| device.ok && !device.unasked) else {
            continue;
        };
        let eligible = can_alert_for(device);
        let prior = previous.get(&key).copied();
        if eligible && note_level(&mut previous, &key, percent) {
            // Some devices report no charging flag at all. Reaching 100%
            // after a lower reading is still a finish — including when the
            // dongle was unplugged for the whole charge and only the full
            // gauge comes back.
            finished.push(key.clone());
        }

        let wired = device.transport.eq_ignore_ascii_case("usb");
        // A headset on its own USB cable drops the charging flag the moment it
        // tops out, but the cable is still in: that is a finished charge, not
        // an unplug, and the card should say so until the link changes.
        let topped_out_on_cable = wired && percent >= 100;
        if device.charging {
            let entry = watch.entry(key.clone()).or_insert(ChargeWatch {
                peak: percent,
                since_ms: now,
                climbed: false,
                stale: false,
                active: true,
                completion_seen: false,
            });
            if !entry.active {
                reactivate(entry, now);
            }
            let decision = judge_charge_on(entry, percent, now, wired);
            match decision {
                Charge::Full => {
                    device.full = true;
                    // Startup at 100% is a display state, not a newly
                    // completed charge. Only an observed climb may announce it.
                    if eligible && claim_full_completion(entry, decision) {
                        finished.push(key.clone());
                    }
                }
                Charge::Filling => device.full = false,
                Charge::Disbelieved => {
                    device.charging = false;
                    device.full = false;
                }
            }
            let believed = decision == Charge::Filling && entry.climbed && !entry.stale;
            if eligible && reached_eighty(prior, percent, believed) && eighty_done.insert(key.clone()) {
                eighty.push(device.clone());
            }
        } else if let Some(entry) = watch.get_mut(&key) {
            eighty_done.remove(&key);
            device.full = topped_out_on_cable;
            if entry.active {
                entry.active = false;
                // Off the cable: it finished if it had got near full while on
                // it. The level itself is no use at this moment — a voltage
                // gauge drops the instant the charger stops holding it up.
                if completed_on_unplug(entry) && eligible {
                    finished.push(key.clone());
                }
                if left_the_cable_full(entry) && eligible {
                    unplugged.push(key.clone());
                }
            }
            // A watch that was believed is finished business. A disbelieved one
            // is remembered, so the same echo cannot present itself as a fresh
            // claim; only the level rising clears it.
            if !entry.stale {
                watch.remove(&key);
            }
        } else {
            eighty_done.remove(&key);
            device.full = topped_out_on_cable;
        }
    }
    drop(watch);
    drop(previous);
    drop(eighty_done);

    Judged { finished, unplugged, eighty }
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60 * 1000;

    fn watch_at(percent: u8, now: u64) -> ChargeWatch {
        ChargeWatch {
            peak: percent,
            since_ms: now,
            climbed: false,
            stale: false,
            active: true,
            completion_seen: false,
        }
    }

    /// The scenarios in charge-cases.json, which scripts/test_charge_rules.py
    /// runs against the Python transcription as well: the two cannot drift
    /// apart without one of the suites failing.
    #[test]
    fn shared_charge_cases_hold() {
        let cases: serde_json::Value =
            serde_json::from_str(include_str!("../charge-cases.json")).unwrap();
        let cases = cases["cases"].as_array().unwrap();
        assert!(cases.len() >= 10);
        for case in cases {
            let name = case["name"].as_str().unwrap();
            let mut watch = watch_at(case["start"].as_u64().unwrap() as u8, 0);
            for poll in case["polls"].as_array().unwrap() {
                let now = poll["atMs"].as_u64().unwrap();
                let percent = poll["percent"].as_u64().unwrap() as u8;
                let wired = poll["wired"].as_bool().unwrap_or(false);
                let expected = match poll["expect"].as_str().unwrap() {
                    "filling" => Charge::Filling,
                    "full" => Charge::Full,
                    "disbelieved" => Charge::Disbelieved,
                    other => panic!("{name}: unknown expectation {other}"),
                };
                assert_eq!(
                    judge_charge_on(&mut watch, percent, now, wired),
                    expected,
                    "{name}, at {now} ms"
                );
            }
        }
    }

    fn mouse(percent: u8, charging: bool) -> DeviceReading {
        DeviceReading::ok(crate::devices::Brand::new("logitech"), "PRO X2", "USB", percent, charging)
    }

    /// What G HUB says of the mouse while its own reader leaves it alone.
    fn stand_in(percent: u8, charging: bool) -> DeviceReading {
        DeviceReading { unasked: true, ..mouse(percent, charging) }
    }

    /// Finishes announced when these readings come in a minute apart.
    fn finishes(readings: &[DeviceReading]) -> usize {
        let shared = Shared::new();
        let polls = readings.iter().zip(1u64..).map(|(reading, minute)| {
            let mut snapshot = DeviceSnapshot {
                devices: vec![reading.clone()],
                online: Vec::new(),
                updated_at_ms: 0,
                primary: crate::devices::BatteryReading::from(reading),
            };
            judge_charges(&shared, &mut snapshot, minute * MINUTE).finished.len()
        });
        polls.sum()
    }

    #[test]
    fn a_stand_in_a_point_higher_is_no_climb() {
        let mut readings = vec![mouse(97, true), stand_in(98, true)];
        readings.extend(vec![mouse(97, true); 60]);
        assert_eq!(finishes(&readings), 0, "put on the cable at 97 and stood there");
        readings[1] = mouse(98, true);
        assert_eq!(finishes(&readings), 1, "a climb of its own does finish");
    }

    #[test]
    fn a_finish_survives_a_stand_in_that_says_not_charging() {
        let readings = [mouse(95, true), mouse(96, true), stand_in(96, false), mouse(96, false)];
        assert_eq!(finishes(&readings), 1);
    }

    #[test]
    fn a_stand_in_does_not_let_a_finish_be_told_twice() {
        assert!(rearms(&mouse(94, false), false));
        assert!(!rearms(&stand_in(94, false), false));
    }

    #[test]
    fn eighty_is_announced_once_on_the_way_up_of_a_real_charge() {
        assert!(reached_eighty(Some(79), 80, true));
        assert!(reached_eighty(Some(78), 81, true));
        assert!(!reached_eighty(Some(80), 81, true), "already past it");
        assert!(!reached_eighty(None, 85, true), "plugged in above it");
        assert!(!reached_eighty(Some(79), 80, false), "a flag with no climb behind it");
        assert!(!reached_eighty(Some(70), 79, true));
    }

    #[test]
    fn a_charge_that_climbs_keeps_its_flag() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(60, start);
        for (minute, percent) in [(2u64, 61u8), (4, 62), (7, 63), (30, 70)] {
            let now = start + minute * MINUTE;
            assert_eq!(judge_charge(&mut watch, percent, now), Charge::Filling);
        }
        assert!(watch.climbed);
    }

    /// The Ajazz case, from its own log: the receiver repeated "92%, charging"
    /// for a quarter of an hour with the mouse on the desk.
    #[test]
    fn a_claim_that_never_gains_a_point_stops_being_believed() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        assert_eq!(
            judge_charge(&mut watch, 92, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
        // And stays disbelieved rather than flapping back a window later.
        assert_eq!(
            judge_charge(&mut watch, 92, start + 5 * CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
    }

    /// Also from the log: 95 → 94 → 93 → 92, claiming the cable throughout.
    /// Nothing on a charger loses charge, so this needs no waiting period.
    #[test]
    fn a_level_falling_under_the_claim_ends_it_at_once() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 95, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 93, start + 2 * MINUTE),
            Charge::Disbelieved
        );
    }

    /// One point of wobble is ordinary on a gauge read off the cell voltage.
    #[test]
    fn a_single_point_of_wobble_is_not_a_fall() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(60, start);
        assert_eq!(
            judge_charge(&mut watch, 61, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 60, start + 2 * MINUTE),
            Charge::Filling
        );
    }

    #[test]
    fn a_disbelieved_claim_is_taken_back_once_the_level_gains() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(80, start);
        assert_eq!(
            judge_charge(&mut watch, 80, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
        let moved = start + CHARGE_GRACE_MS + MINUTE;
        assert_eq!(judge_charge(&mut watch, 81, moved), Charge::Filling);
    }

    /// A device that drained while the flag was stuck on must not need to climb
    /// all the way back to the old peak before a real charge is believed.
    #[test]
    fn a_charge_after_a_drain_is_believed_from_the_new_level() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 88, start + MINUTE),
            Charge::Disbelieved
        );
        assert_eq!(watch.peak, 88, "the peak follows the level down");
        assert_eq!(
            judge_charge(&mut watch, 89, start + 2 * MINUTE),
            Charge::Filling
        );
    }

    /// A gauge that tops out below 99 still needs the stall. 99 itself is the
    /// ceiling and is full as soon as it is reported.
    #[test]
    fn a_stall_near_full_after_a_real_climb_is_a_finished_charge() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(96, start);
        assert_eq!(
            judge_charge(&mut watch, 97, start + MINUTE),
            Charge::Filling
        );
        let settled = start + MINUTE + FULL_STALL_MS;
        assert_eq!(judge_charge(&mut watch, 97, settled), Charge::Full);
    }

    /// 99 is a real gauge reading. Promoting it to 100 made every device near
    /// the top flicker between the hardware's 99 and a number we invented.
    #[test]
    fn ninety_nine_stays_the_reported_level() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(90, start);
        assert_eq!(
            judge_charge(&mut watch, 99, start + MINUTE),
            Charge::Filling
        );
        assert!(watch.climbed);
        assert!(!claim_full_completion(&mut watch, Charge::Filling));
    }

    /// The phantom the log shows: 95% sat there claiming the cable, never
    /// climbed, and the old rule announced a charge that never happened.
    #[test]
    fn a_stall_near_full_that_never_climbed_announces_nothing() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 95, start + FULL_STALL_MS),
            Charge::Disbelieved
        );
        assert!(!completed_on_unplug(&watch));
    }

    /// The Ajazz flag does not sit still: it goes out for a poll or two and
    /// comes back. Handing each return a fresh grace period puts the bolt back
    /// on the card for three minutes at a time, forever.
    #[test]
    fn a_flickering_claim_does_not_buy_another_grace_period() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        assert_eq!(
            judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );

        // The flag drops, then comes back an hour later on the same level.
        watch.active = false;
        let again = start + 60 * MINUTE;
        reactivate(&mut watch, again);
        assert_eq!(
            judge_charge(&mut watch, 92, again),
            Charge::Disbelieved,
            "the same echo must not read as a fresh claim"
        );
    }

    /// But a charge that really starts later still gets believed: the level is
    /// what clears it, and the level is what a real charge moves.
    #[test]
    fn a_real_charge_after_a_flicker_is_still_believed() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS);
        watch.active = false;
        let again = start + 60 * MINUTE;
        reactivate(&mut watch, again);
        assert_eq!(judge_charge(&mut watch, 93, again), Charge::Filling);
    }

    #[test]
    fn a_hundred_percent_is_full_however_it_got_there() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(96, start);
        assert_eq!(judge_charge(&mut watch, 100, start + MINUTE), Charge::Full);
        assert!(full_charge_due(&watch, Charge::Full));
    }

    #[test]
    fn startup_at_full_is_not_a_new_completion() {
        let mut watch = watch_at(100, 0);
        let decision = judge_charge(&mut watch, 100, MINUTE);
        assert_eq!(decision, Charge::Full);
        assert!(!full_charge_due(&watch, decision));
        assert!(!claim_full_completion(&mut watch, decision));
        assert!(!full_level_transition(None, 100));
        assert!(!full_level_transition(Some(100), 100));
    }

    #[test]
    fn a_full_gauge_after_the_dongle_was_unplugged_is_recorded() {
        let mut seen = HashMap::new();
        assert!(!note_level(&mut seen, "mouse", 41));
        // The dongle is out: nothing removes the last level.
        assert_eq!(seen.get("mouse"), Some(&41));
        assert!(note_level(&mut seen, "mouse", 100));
        assert!(!note_level(&mut seen, "mouse", 100));
    }

    #[test]
    fn sustained_full_claim_produces_one_completion_event() {
        let mut watch = watch_at(99, 0);
        let decision = judge_charge(&mut watch, 100, MINUTE);
        assert!(claim_full_completion(&mut watch, decision));
        let next = judge_charge(&mut watch, 100, 2 * MINUTE);
        assert!(!claim_full_completion(&mut watch, next));
    }

    #[test]
    fn full_transition_works_without_charging_flag() {
        assert!(full_level_transition(Some(99), 100));
        assert!(full_level_transition(Some(96), 100));
        assert!(!full_level_transition(Some(99), 99));
    }

    #[test]
    fn unplug_does_not_rearm_the_same_full_notification() {
        assert!(!full_can_rearm(Some(94), false, true));
        assert!(full_can_rearm(Some(94), false, false));
        assert!(!full_can_rearm(Some(97), false, false));
        assert!(full_pending_is_recent(0, FULL_NOTIFICATION_PENDING_MS));
        assert!(!full_pending_is_recent(0, FULL_NOTIFICATION_PENDING_MS + 1));
    }

    #[test]
    fn unplugging_after_a_real_charge_announces_it() {
        let mut watch = watch_at(97, 0);
        watch.climbed = true;
        assert!(completed_on_unplug(&watch));
        watch.peak = 60;
        assert!(!completed_on_unplug(&watch));
    }

    #[test]
    fn a_cable_reading_that_stands_still_near_full_keeps_its_bolt() {
        let mut radio = watch_at(99, 0);
        assert_eq!(judge_charge_on(&mut radio, 99, CHARGE_GRACE_MS, false), Charge::Disbelieved);
        let mut cable = watch_at(99, 0);
        assert_eq!(judge_charge_on(&mut cable, 99, CHARGE_GRACE_MS, true), Charge::Filling);
        assert_eq!(judge_charge_on(&mut cable, 96, CHARGE_GRACE_MS + 1, true), Charge::Disbelieved);
    }

    #[test]
    fn a_device_plugged_in_full_is_dated_when_it_comes_off_but_not_announced() {
        let mut watch = watch_at(100, 0);
        assert!(!completed_on_unplug(&watch));
        assert!(left_the_cable_full(&watch));
        watch.stale = true;
        assert!(!left_the_cable_full(&watch));
        let low = watch_at(60, 0);
        assert!(!left_the_cable_full(&low));
    }

    #[test]
    fn unplugging_after_a_disbelieved_claim_announces_nothing() {
        let mut watch = watch_at(97, 0);
        watch.climbed = true;
        watch.stale = true;
        assert!(!completed_on_unplug(&watch));
    }
}
