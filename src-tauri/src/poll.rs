// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The tray process's poll loop: read every device, judge charges, notify,
//! publish, and wait for the next cadence or a nudge.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};

use crate::charge::apply_charge_state;
use crate::devices::hid::{vendor_paused, LOGITECH_VID};
use crate::devices::{DeviceReading, DeviceSnapshot};
use crate::notify::{newly_connected, notify_connected, notify_low_battery};
use crate::store::graceful_shutdown;
use crate::tray::{apply_tray, listener_alive};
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

fn is_logitech(device: &DeviceReading) -> bool {
    device.vendor_id == LOGITECH_VID || device.brand_label.eq_ignore_ascii_case("logitech")
}

/// During a firmware update G HUB or Windows may still give a level for a
/// device its own reader leaves alone. Another source reads a point higher or
/// lower and goes by another id, which would look like a charge that finished
/// or a second low battery.
fn mark_unasked(snapshot: &mut DeviceSnapshot) {
    for device in snapshot.devices.iter_mut().filter(|device| is_logitech(device)) {
        device.unasked = true;
    }
}

/// The snapshot for whoever acts on a device leaving. While Logitech devices
/// are `paused`, the ones that were `here` still are: they were not asked.
fn still_here(here: &mut Vec<DeviceReading>, snapshot: &DeviceSnapshot, paused: bool) -> DeviceSnapshot {
    let among = |list: &[DeviceReading], device: &DeviceReading| list.iter().any(|d| d.history_key == device.history_key);
    if !paused {
        here.clear();
    }
    for device in snapshot.online.iter().filter(|device| is_logitech(device)) {
        if !among(here, device) {
            here.push(device.clone());
        }
    }
    let mut out = snapshot.clone();
    for device in here.iter().filter(|device| !among(&snapshot.online, device)) {
        out.devices.push(device.clone());
        out.online.push(device.clone());
    }
    out
}

pub(crate) fn poll_loop(app: AppHandle, shared: Arc<Shared>) {
    let mut logitech_here = Vec::new();
    loop {
        let poll_started = Instant::now();
        shared.scanning.store(true, Ordering::Release);
        let previous = shared.last_snapshot.locked().clone();
        // Asked again after the reading: an update may begin or end during it.
        let paused = vendor_paused(LOGITECH_VID);
        // Publish each live reader batch immediately, retaining cards that
        // have not answered yet. The complete result below can remove them.
        let mut snapshot = devices::read_all_with_partial(true, |partial| {
            if !partial
                .devices
                .iter()
                .any(|device| device.ok || device.present)
            {
                return;
            }
            let mut displayed = devices::overlay_previous(partial, previous.as_ref());
            devices::plausibility::apply(&mut displayed, false);
            devices::keep_known_names(&mut displayed);
            name_system_battery(&shared, &mut displayed);
            *shared.last_snapshot.locked() = Some(displayed.clone());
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
        if paused {
            mark_unasked(&mut snapshot);
        }
        apply_charge_state(&app, &shared, &mut snapshot);
        devices::plausibility::apply(&mut snapshot, true);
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
        *shared.last_snapshot.locked() = Some(snapshot.clone());
        apply_tray(&app, &shared);
        // Hidden devices are still read, recorded and served by the API; they
        // only stop speaking up.
        let shown = crate::notify::shown(&shared, &snapshot);
        notify_low_battery(&app, &shared, &crate::notify::alerting(&shared, &shown));
        crate::samples::apply(&app, &shared, &snapshot, now_ms());
        if crate::store::stored_flag(&app, "autoLearnDevices", true) {
            devices::autolearn::observe(&snapshot, now_ms());
        }
        shared.api.publish(&snapshot);
        crate::mqtt::publish(&shared, crate::api::public_state(&snapshot));
        let present = still_here(&mut logitech_here, &snapshot, paused);
        crate::audio::apply(&shared, &present);

        if listener_alive(&app) {
            let _ = app.emit(EVENT_BATTERY, &snapshot.primary);
            let _ = app.emit(EVENT_DEVICES, &snapshot);
        }

        let fresh = newly_connected(&mut shared.last_seen_ms.locked(), &shown.online, now_ms());
        for device in &fresh {
            crate::webhook::fire(&shared, crate::webhook::ChargeEvent::Connected, device);
        }
        crate::webhook::track_presence(&shared, &crate::notify::shown(&shared, &present).online);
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

        wait_for_next_poll(&shared, poll_started);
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

fn wait_for_next_poll(shared: &Shared, poll_started: Instant) {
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
    *requested = false;
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::notify::can_alert_for;

    fn snapshot_of(devices: Vec<DeviceReading>) -> DeviceSnapshot {
        let online = devices.iter().filter(|d| d.ok).cloned().collect();
        DeviceSnapshot { devices, online, updated_at_ms: 0, primary: devices::BatteryReading::from(&mouse("logitech", 50)) }
    }

    fn mouse(brand: &str, percent: u8) -> DeviceReading {
        let mut reading = DeviceReading::ok(devices::Brand::new(brand), format!("{brand} mouse"), "2.4 GHz", percent, false);
        reading.history_key = Some(format!("model:{brand}:mouse"));
        reading
    }

    #[test]
    fn a_stand_in_reading_during_an_update_is_shown_but_not_judged() {
        let mut snapshot = snapshot_of(vec![mouse("logitech", 3), mouse("razer", 3)]);
        mark_unasked(&mut snapshot);
        assert_eq!(snapshot.devices[0].percent, Some(3));
        assert!(!can_alert_for(&snapshot.devices[0]), "no alert, sample or charge history");
        assert!(can_alert_for(&snapshot.devices[1]));
    }

    #[test]
    fn a_device_not_asked_during_an_update_has_not_left() {
        let keys = |s: &DeviceSnapshot| s.online.iter().filter_map(|d| d.history_key.clone()).collect::<Vec<_>>();
        let (logitech, razer) = ("model:logitech:mouse".to_string(), "model:razer:mouse".to_string());
        let mut here = Vec::new();
        let all = snapshot_of(vec![mouse("logitech", 50), mouse("razer", 50)]);
        let none = snapshot_of(Vec::new());
        assert_eq!(keys(&still_here(&mut here, &all, false)), [logitech.clone(), razer]);
        for _ in 0..5 {
            let seen = still_here(&mut here, &none, true);
            assert_eq!(keys(&seen), vec![logitech.clone()], "the Razer mouse was asked and did leave");
            assert!(seen.devices.iter().any(|d| d.present), "nor did its radio");
        }
        let seen = still_here(&mut here, &all, true);
        assert_eq!(keys(&seen).iter().filter(|key| **key == logitech).count(), 1, "not twice when G HUB answers for it");
        assert!(keys(&still_here(&mut here, &none, false)).is_empty(), "after the update silence counts again");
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
