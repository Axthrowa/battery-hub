// Copyright (c) 2026 AxthrowA. All rights reserved.
//! The tray process's poll loop: read every device, judge charges, notify,
//! publish, and wait for the next cadence or a nudge.

use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Emitter};

use crate::charge::apply_charge_state;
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

pub(crate) fn poll_loop(app: AppHandle, shared: Arc<Shared>) {
    loop {
        let poll_started = Instant::now();
        shared.scanning.store(true, Ordering::Release);
        let previous = shared.last_snapshot.locked().clone();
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
        crate::audio::apply(&shared, &snapshot);

        if listener_alive(&app) {
            let _ = app.emit(EVENT_BATTERY, &snapshot.primary);
            let _ = app.emit(EVENT_DEVICES, &snapshot);
        }

        let fresh = newly_connected(&mut shared.last_seen_ms.locked(), &shown.online, now_ms());
        for device in &fresh {
            crate::webhook::fire(&shared, crate::webhook::ChargeEvent::Connected, device);
        }
        crate::webhook::track_presence(&shared, &shown.online);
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

        let radio = snapshot.devices.iter().any(|d| d.present);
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
