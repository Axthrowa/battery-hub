// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The tray process's poll loop: read every device, judge charges, notify,
//! publish, and wait for the next cadence or a nudge.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};

use crate::charge::apply_charge_state;
use crate::devices::hid::{vendor_paused, LOGITECH_VID};
use crate::devices::plausibility::Round;
use crate::devices::{DeviceReading, DeviceSnapshot};
use crate::notify::{newly_connected, notify_connected, notify_low_battery};
use crate::store::graceful_shutdown;
use crate::tray::{apply_tray, listener_alive, WINDOW_READY};
use crate::{devices, now_ms, LockExt, Shared, EVENT_BATTERY, EVENT_DEVICES};

pub(crate) const DEFAULT_POLL_SECONDS: u64 = 60;
pub(crate) const MIN_POLL_SECONDS: u64 = 5;
/// In the tray a connected device is read once a minute: levels move slowly,
/// and plugging or unplugging wakes the poll at once (see `device_watch`).
/// Every poll starts a reader thread per brand, so 10 s cost ~2% of a core.
const WATCH_POLL_SECONDS: u64 = 60;
/// A visible dashboard should notice a cable/radio handoff without a click.
/// Logitech HID++ reuses known endpoints; other readers retain their own
/// protocol-safe retry and cache behavior on foreground polls.
const FOREGROUND_POLL_SECONDS: u64 = 5;
/// A charge is the one time the number is expected to move, so it is watched
/// more closely than a device sitting on its own battery.
const CHARGING_POLL_SECONDS: u64 = 8;
const DISCONNECT_STRIKES: u32 = 2;

pub(crate) fn effective_poll_seconds(
    configured: u64,
    visible: bool,
    charging: bool,
    connected: bool,
    radio_present: bool,
) -> u64 {
    if visible {
        configured.min(FOREGROUND_POLL_SECONDS)
    } else if charging {
        configured.min(CHARGING_POLL_SECONDS)
    } else if connected || radio_present {
        configured.min(WATCH_POLL_SECONDS)
    } else {
        configured
    }
}

/// Whether this poll asks only what is on a charger. In the tray a charge is
/// the one level expected to move, so the other devices keep the pace they have
/// without it (`full_every`). A poll that somebody or something `asked` for, and
/// one with an open window, always asks them all.
fn only_the_charge(asked: bool, visible: bool, charging: bool, since_full: Option<Duration>, full_every: Duration) -> bool {
    !asked
        && !visible
        && charging
        && since_full.is_some_and(|since| since + Duration::from_secs(CHARGING_POLL_SECONDS) <= full_every)
}

fn is_logitech(device: &DeviceReading) -> bool {
    device.vendor_id == LOGITECH_VID || (device.vendor_id == 0 && device.brand_label.eq_ignore_ascii_case("logitech"))
}

/// During a firmware update G HUB or Windows may still give a level for a
/// device its own reader leaves alone. Another source reads a point higher or
/// lower and goes by another id, which would look like a charge that finished
/// or a second low battery.
///
fn mark_unasked(snapshot: &mut DeviceSnapshot, here: &[DeviceReading]) {
    for device in &mut snapshot.devices {
        device.unasked |= stands_in(device, here);
    }
}

/// Windows may name a Bluetooth device without its maker. One that would merge
/// with a Logitech that was `here` is that device.
fn stands_in(device: &DeviceReading, here: &[DeviceReading]) -> bool {
    is_logitech(device) || (device.vendor_id == 0 && here.iter().any(|known| devices::same_device(known, device)))
}

/// The snapshot for whoever acts on a device coming or leaving. While Logitech
/// devices are `paused`, the ones that were `here` still are: they were not
/// asked. What another source says meanwhile is left out, since it may name
/// the same device differently and would look like a second one.
fn still_here(here: &mut Vec<DeviceReading>, snapshot: &DeviceSnapshot, paused: bool) -> DeviceSnapshot {
    let mut out = snapshot.clone();
    if paused {
        out.devices.retain(|device| !(device.ok && stands_in(device, here)));
        out.online.retain(|device| !stands_in(device, here));
        out.devices.extend(here.iter().cloned());
        out.online.extend(here.iter().cloned());
    } else {
        *here = snapshot.online.iter().filter(|device| is_logitech(device)).cloned().collect();
    }
    out
}

/// Make the snapshot of the poll that began at `poll_started` the current one.
/// The poll may have read a mouse before its settings were changed here, so
/// settings applied since then take the place of what it read. The `complete`
/// snapshot is the last of a poll that asked every device; the settings it could
/// not have seen stay, so that the next one asks the mouse as well.
fn store_snapshot(shared: &Shared, snapshot: &mut DeviceSnapshot, poll_started: Instant, complete: bool) {
    let mut current = shared.last_snapshot.locked();
    let mut applied = shared.applied_configs.locked();
    for config in snapshot.devices.iter_mut().filter_map(|device| device.mouse_config.as_mut()) {
        if let Some((newer, _)) = applied.get(&config.target).filter(|(_, at)| *at >= poll_started) {
            *config = newer.clone();
        }
    }
    if complete {
        applied.retain(|_, (_, at)| *at >= poll_started);
    }
    *current = Some(snapshot.clone());
}

pub(crate) fn poll_loop(app: AppHandle, shared: Arc<Shared>) {
    let mut logitech_here = Vec::new();
    let mut last_answers = devices::LastAnswers::default();
    let mut last_full = None;
    let mut asked = true;
    let mut was_paused = false;
    loop {
        let poll_started = Instant::now();
        // Asked again after the reading: an update may begin or end during it.
        let paused = vendor_paused(LOGITECH_VID);
        // A mouse whose setting was just changed is read again, not remembered,
        // and what was said during a firmware update is not remembered either.
        let charging_only = !paused
            && !was_paused
            && shared.applied_configs.locked().is_empty()
            && only_the_charge(
                asked,
                WINDOW_READY.load(Ordering::Acquire),
                shared.charging.load(Ordering::Acquire),
                last_full.map(|at| poll_started.duration_since(at)),
                Duration::from_secs(shared.poll_seconds.load(Ordering::Relaxed).clamp(MIN_POLL_SECONDS, WATCH_POLL_SECONDS)),
            );
        if !charging_only {
            last_full = Some(poll_started);
        }
        shared.scanning.store(true, Ordering::Release);
        let previous = shared.last_snapshot.locked().clone();
        // Publish each live reader batch immediately, retaining cards that
        // have not answered yet. The complete result below can remove them.
        let mut snapshot = devices::read_round(true, charging_only, &mut last_answers, |partial| {
            if !partial
                .devices
                .iter()
                .any(|device| device.ok || device.present)
            {
                return;
            }
            let mut displayed = devices::overlay_previous(partial, previous.as_ref());
            devices::plausibility::apply(&mut displayed, Round::Interim);
            devices::keep_known_names(&mut displayed);
            name_system_battery(&shared, &mut displayed);
            store_snapshot(&shared, &mut displayed, poll_started, false);
            *shared.last.locked() = Some(displayed.primary.clone());
            apply_tray(&app, &shared);
            if listener_alive(&app) {
                let _ = app.emit(EVENT_BATTERY, &displayed.primary);
                let _ = app.emit(EVENT_DEVICES, &displayed);
            }
        });
        shared.scanning.store(false, Ordering::Release);
        devices::keep_known_names(&mut snapshot);
        name_system_battery(&shared, &mut snapshot);
        let paused = paused || vendor_paused(LOGITECH_VID);
        was_paused = paused;
        if paused {
            mark_unasked(&mut snapshot, &logitech_here);
        }
        apply_charge_state(&app, &shared, &mut snapshot);
        devices::plausibility::apply(&mut snapshot, if charging_only { Round::Between } else { Round::Full });
        for d in &snapshot.devices {
            let line = match (d.ok, d.percent) {
                (true, Some(p)) => format!(
                    "[poll] {} OK {}%{}{} ({}) {}",
                    d.brand.label(),
                    p,
                    if d.full {
                        " FULL"
                    } else if d.charging {
                        " CHARGING"
                    } else {
                        ""
                    },
                    if d.unverified { " UNVERIFIED" } else { "" },
                    d.transport,
                    d.product
                ),
                _ => format!(
                    "[poll] {} FAIL present={} err={}",
                    d.brand.label(),
                    d.present,
                    d.error.as_deref().unwrap_or("-")
                ),
            };
            devices::diagnostics::emit_line(&line);
        }
        *shared.last.locked() = Some(snapshot.primary.clone());
        store_snapshot(&shared, &mut snapshot, poll_started, !charging_only);
        apply_tray(&app, &shared);
        // Hidden devices are still read, recorded and served by the API; they
        // only stop speaking up.
        let shown = crate::notify::shown(&shared, &snapshot);
        if !charging_only {
            notify_low_battery(&app, &shared, &shown);
        }
        crate::samples::apply(&app, &shared, &snapshot, now_ms());
        if !charging_only && crate::store::stored_flag(&app, "autoLearnDevices", true) {
            devices::autolearn::observe(&snapshot, now_ms());
        }
        shared.api.publish(&snapshot);
        crate::mqtt::publish(&app, &shared, crate::api::public_state(&snapshot));
        if listener_alive(&app) {
            let _ = app.emit(EVENT_BATTERY, &snapshot.primary);
            // Not this poll's own: a setting may have been applied since it was stored.
            let latest = shared.last_snapshot.locked().clone();
            let _ = app.emit(EVENT_DEVICES, &latest);
        }

        // What follows, like the low battery alert, takes the same answer from
        // two polls as proof. A remembered one proves nothing.
        if charging_only {
            asked = wait_for_next_poll(&shared, poll_started);
            continue;
        }

        let present = still_here(&mut logitech_here, &snapshot, paused);
        crate::audio::apply(&shared, &present);
        let present_shown = crate::notify::shown(&shared, &present);
        let fresh = newly_connected(&mut shared.last_seen_ms.locked(), &present_shown.online, now_ms());
        for device in &fresh {
            crate::webhook::fire(&shared, crate::webhook::ChargeEvent::Connected, device);
        }
        crate::webhook::track_presence(&shared, &present_shown.online);
        if !fresh.is_empty() {
            notify_connected(&app, &shared, &fresh);
        }
        if !snapshot.online.is_empty() {
            shared.misses.store(0, Ordering::Relaxed);
            shared.connected.store(true, Ordering::Release);
        } else if shared.connected.load(Ordering::Acquire)
            && shared.misses.fetch_add(1, Ordering::AcqRel) + 1 >= DISCONNECT_STRIKES
        {
            shared.connected.store(false, Ordering::Release);
            shared.misses.store(0, Ordering::Relaxed);
        }

        let radio = present.devices.iter().any(|d| d.present);
        shared.radio_present.store(radio, Ordering::Release);
        if radio {
            shared.dongle_misses.store(0, Ordering::Relaxed);
            shared.dongle_seen.store(true, Ordering::Release);
        } else if shared.exit_with_radio.load(Ordering::Acquire)
            && shared.dongle_seen.load(Ordering::Acquire)
            && shared.dongle_misses.fetch_add(1, Ordering::AcqRel) + 1 >= DISCONNECT_STRIKES
        {
            graceful_shutdown(&app, "radio-removed");
            return;
        }

        // Full hardware dumps are debug-only; routine diagnostics are cheap.
        devices::diagnostics::run_poll_diagnostics();

        asked = wait_for_next_poll(&shared, poll_started);
    }
}

/// The system battery's card, named in the user's language.
fn name_system_battery(shared: &Shared, snapshot: &mut devices::DeviceSnapshot) {
    let lang = crate::i18n::Lang::of(&shared.locale.locked());
    name_system_battery_in(lang, snapshot);
}

/// The same for a caller without settings (`--json`).
pub(crate) fn name_system_battery_in(lang: crate::i18n::Lang, snapshot: &mut devices::DeviceSnapshot) {
    let name = lang.system_battery();
    for device in snapshot.devices.iter_mut().chain(snapshot.online.iter_mut()) {
        if device.device_id == devices::SYSTEM_BATTERY_ID {
            device.product = name.into();
            device.model = name.into();
        }
    }
}

/// Wait for the next cadence. Returns whether a poll was asked for instead.
fn wait_for_next_poll(shared: &Shared, poll_started: Instant) -> bool {
    // Count scan time toward the configured cadence. A fast reader should not
    // need to wait a whole extra interval just because another reader was slow.
    // Give the hardware at least one second of rest after a long scan.
    let rest_started = Instant::now();
    let mut requested = shared.refresh_requested.locked();
    while !*requested {
        let until_cadence = shared
            .poll_interval()
            .checked_sub(poll_started.elapsed())
            .unwrap_or_default();
        let until_rest = Duration::from_secs(1)
            .checked_sub(rest_started.elapsed())
            .unwrap_or_default();
        let remaining = until_cadence.max(until_rest);
        if remaining.is_zero() {
            break;
        }
        let (guard, _) = shared
            .wake
            .wait_timeout(requested, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        requested = guard;
    }
    std::mem::take(&mut *requested)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::charge_history_key;
    use crate::notify::can_alert_for;

    fn snapshot_of(devices: Vec<DeviceReading>) -> DeviceSnapshot {
        let online = devices.iter().filter(|d| d.ok).cloned().collect();
        DeviceSnapshot { devices, online, updated_at_ms: 0, primary: devices::BatteryReading::from(&own()) }
    }

    fn headset(name: &str, transport: &str) -> DeviceReading {
        DeviceReading::ok(devices::Brand::classify("", name), name, transport, 60, false).of_kind(devices::DeviceKind::Headset)
    }

    /// The same headset as its own reader and as G HUB name it.
    fn own() -> DeviceReading {
        headset("Logitech G522 LIGHTSPEED", "2.4 GHz").measured_on(LOGITECH_VID, 0x0B18)
    }

    fn by_ghub() -> DeviceReading {
        DeviceReading { brand_label: "Logitech".into(), ..headset("G522 LIGHTSPEED", "G HUB") }
    }

    /// Who is told that devices come and go, fed as the poll loop feeds them.
    #[derive(Default)]
    struct Told {
        here: Vec<DeviceReading>,
        last_seen: std::collections::HashMap<String, u64>,
        webhook: std::collections::HashMap<String, (String, u8)>,
        audio: crate::audio::AudioSwitch,
    }

    impl Told {
        /// One poll: the devices that came, and those that left for the
        /// webhook and for the audio switch.
        fn poll(&mut self, paused: bool, devices: &[DeviceReading]) -> (usize, usize, usize) {
            let mut snapshot = snapshot_of(devices.to_vec());
            if paused {
                mark_unasked(&mut snapshot, &self.here);
            }
            let keys: Vec<String> = snapshot.devices.iter().map(|d| charge_history_key(d, &snapshot.devices)).collect();
            for (device, key) in snapshot.devices.iter_mut().zip(keys) {
                device.history_key = Some(key);
            }
            snapshot.online = snapshot.devices.iter().filter(|d| d.ok).cloned().collect();
            let present = still_here(&mut self.here, &snapshot, paused);
            assert_eq!(present.devices.len(), present.online.len());
            let came = newly_connected(&mut self.last_seen, &present.online, 1).len();
            let online: Vec<_> = present.online.iter().map(|d| (d.history_key.clone().unwrap(), d.product.clone())).collect();
            let left = crate::webhook::note_presence(&mut self.webhook, &online).len();
            let keys: Vec<String> = online.into_iter().map(|(key, _)| key).collect();
            (came, left, self.audio.observe(&keys).1.len())
        }
    }

    /// A mouse that a poll read at this DPI.
    fn mouse_at(dpi: u16) -> devices::MouseConfig {
        devices::MouseConfig {
            target: "ajazz:5007".into(),
            dpi: Some(dpi),
            stage: None,
            stages: Vec::new(),
            dpi_ranges: Vec::new(),
            polling_hz: None,
            polling_choices: Vec::new(),
            volatile: false,
            verified: true,
            buttons: Vec::new(),
        }
    }

    #[test]
    fn a_poll_does_not_undo_a_setting_applied_while_it_ran() {
        let shared = Shared::new();
        let apply = |dpi| crate::commands::patch_mouse_config(&shared, mouse_at(dpi));
        // What a poll read, stored; the DPI on the card, in the poll's own
        // snapshot and in the one the game profiles read.
        let store = |read: u16, poll_started, complete| {
            let mut snapshot = snapshot_of(vec![DeviceReading { mouse_config: Some(mouse_at(read)), ..own() }]);
            store_snapshot(&shared, &mut snapshot, poll_started, complete);
            let shown = |snapshot: &DeviceSnapshot| snapshot.devices[0].mouse_config.as_ref().and_then(|c| c.dpi);
            assert_eq!(shown(&snapshot), shown(shared.last_snapshot.locked().as_ref().unwrap()));
            shown(&snapshot).unwrap()
        };

        let first = Instant::now();
        assert!(apply(1600).is_none(), "nothing is published yet");
        assert_eq!(store(800, first, false), 1600);
        apply(400);
        assert_eq!([store(800, first, false), store(800, first, true)], [400, 400]);
        assert!(!shared.applied_configs.locked().is_empty(), "this poll may have read the mouse before");

        // Applied between two polls; the second one sees the mouse's button.
        apply(1600);
        assert_eq!(store(3200, Instant::now(), true), 3200);
        assert!(shared.applied_configs.locked().is_empty(), "the mouse has been read since");
    }

    #[test]
    fn a_wait_says_whether_a_poll_was_asked_for() {
        let shared = Shared::new();
        shared.nudge(true);
        assert!(wait_for_next_poll(&shared, Instant::now()));
        assert!(!*shared.refresh_requested.locked());
        assert!(!wait_for_next_poll(&shared, Instant::now() - Duration::from_secs(120)));
    }

    #[test]
    fn a_stand_in_under_another_name_is_no_second_device() {
        let mut told = Told::default();
        assert_eq!(told.poll(false, &[own()]), (1, 0, 0));
        for _ in 0..5 {
            assert_eq!(told.poll(true, &[by_ghub()]), (0, 0, 0));
        }
        for _ in 0..3 {
            assert_eq!(told.poll(true, &[]), (0, 0, 0), "nobody answers for it, and nobody asked it");
        }
        for _ in 0..3 {
            assert_eq!(told.poll(false, &[own()]), (0, 0, 0));
        }
    }

    #[test]
    fn who_left_during_the_update_is_told_after_it() {
        let mut told = Told::default();
        let razer = headset("Razer BlackShark", "2.4 GHz");
        told.poll(false, &[own()]);
        assert_eq!(told.poll(true, std::slice::from_ref(&razer)), (1, 0, 0), "other makes are asked as ever");
        told.poll(true, &[]);
        assert_eq!(told.poll(true, &[]), (0, 1, 1));
        told.poll(false, &[]);
        assert_eq!(told.poll(false, &[]), (0, 1, 1));
    }

    #[test]
    fn a_stand_in_reading_during_an_update_is_shown_but_not_judged() {
        // Windows names a Bluetooth mouse by its model, without the maker.
        let windows = headset("MX Master 3S", "Bluetooth");
        assert_eq!(windows.brand_label, "Device");
        let mine = DeviceReading { brand_label: "Logitech".into(), ..windows.clone() };
        let mut snapshot = snapshot_of(vec![by_ghub(), windows, headset("Razer BlackShark", "2.4 GHz")]);
        mark_unasked(&mut snapshot, &[mine]);
        assert_eq!(snapshot.devices[0].percent, Some(60));
        let judged: Vec<bool> = snapshot.devices.iter().map(can_alert_for).collect();
        assert_eq!(judged, [false, false, true], "no alert, sample or charge history");
    }

    #[test]
    fn a_reading_without_a_maker_is_a_stand_in_for_what_it_would_merge_with() {
        let mine = headset("Logitech MX Master 3S", "Bluetooth").measured_on(LOGITECH_VID, 0xB034);
        let windows = headset("MX Master 3S", "Bluetooth");
        let marked = |reading: DeviceReading| {
            let mut snapshot = snapshot_of(vec![reading]);
            mark_unasked(&mut snapshot, std::slice::from_ref(&mine));
            snapshot.devices[0].unasked
        };
        assert!(marked(windows.clone()));
        assert!(!marked(headset("MX Anywhere 3S", "Bluetooth")));
    }

    #[test]
    fn what_another_maker_s_late_reader_said_last_stays_through_an_update() {
        let razer = DeviceReading { unasked: true, ..headset("Razer BlackShark", "2.4 GHz") };
        let mut told = Told::default();
        told.poll(false, &[own(), razer.clone()]);
        for _ in 0..3 {
            assert_eq!(told.poll(true, std::slice::from_ref(&razer)), (0, 0, 0), "it did not leave");
        }
        let mut snapshot = snapshot_of(vec![razer]);
        mark_unasked(&mut snapshot, &[]);
        assert!(!can_alert_for(&snapshot.devices[0]), "and is still only remembered");
    }

    #[test]
    fn a_reading_with_the_id_of_another_vendor_is_no_stand_in() {
        let mine = DeviceReading { brand_label: "Logitech".into(), ..headset("MX Master 3S", "Bluetooth") };
        let others = [headset("MX Master 3S", "Bluetooth"), mine.clone()].map(|d| d.measured_on(0x1532, 1));
        let mut snapshot = snapshot_of(others.to_vec());
        mark_unasked(&mut snapshot, &[mine]);
        assert!(snapshot.devices.iter().all(|d| !d.unasked), "only Logitech's ids are paused");
    }

    #[test]
    fn a_radio_of_its_own_does_not_leave_with_the_readings() {
        let mut here = Vec::new();
        still_here(&mut here, &snapshot_of(vec![own()]), false);
        assert!(still_here(&mut here, &snapshot_of(Vec::new()), true).devices.iter().any(|d| d.present));
    }

    #[test]
    fn only_the_charge_is_read_between_the_tray_s_full_polls() {
        let (soon, minute) = (Some(Duration::from_secs(8)), Duration::from_secs(60));
        assert!(only_the_charge(false, false, true, soon, minute));
        assert!(!only_the_charge(true, false, true, soon, minute), "a cable came in, or Refresh was pressed");
        assert!(!only_the_charge(false, true, true, soon, minute), "the window is open");
        assert!(!only_the_charge(false, false, false, soon, minute), "nothing charges");
        assert!(!only_the_charge(false, false, true, Some(minute), minute), "the others are due");
        assert!(!only_the_charge(false, false, true, Some(Duration::from_secs(56)), minute), "the next round would be late");
        assert!(!only_the_charge(false, false, true, None, minute), "nothing is known yet");
    }

    #[test]
    fn open_dashboard_polls_for_cable_handoffs_without_changing_tray_cadence() {
        assert_eq!(effective_poll_seconds(60, true, false, true, true), 5);
        assert_eq!(effective_poll_seconds(60, false, false, true, true), 60);
        assert_eq!(effective_poll_seconds(3600, false, false, true, true), 60);
        assert_eq!(effective_poll_seconds(30, false, false, true, true), 30);
        assert_eq!(effective_poll_seconds(60, false, true, true, true), 8);
        assert_eq!(effective_poll_seconds(10, true, false, true, true), 5);
        assert_eq!(effective_poll_seconds(60, false, false, false, true), 60);
        assert_eq!(effective_poll_seconds(60, false, false, false, false), 60);
    }
}
