// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One pass over every reader, in parallel, publishing each batch as it lands.

use std::sync::mpsc::{channel, Receiver, Sender};
use std::thread;
use std::time::{Duration, Instant};

use super::merge::{merge_batches, same_device, snapshot_from_readings};
use super::{
    ajazz, aula, ble_gatt, corsair, diagnostics, ghub, headsets, icue, hid_battery, hyperx, learned, logitech,
    logitech_headset, razer, rules, soundcore, steelseries, windows_battery, wireless_inventory,
    DeviceReading, DeviceSnapshot,
};

/// Only report per-reader timings when a poll is slow enough to matter.
const SLOW_POLL_SECONDS: f32 = 3.0;

/// How long a poll waits for its readers. Nearly all are done in 6 s; a
/// Bluetooth connection that Windows does not give up on has taken 38 s, and
/// every alert waited for it.
const ANSWER_WITHIN: Duration = Duration::from_secs(20);
/// How long a reader may stay silent before its devices leave the dashboard.
const STANDS_FOR: Duration = Duration::from_secs(10 * 60);

type Reader = (&'static str, fn() -> Vec<DeviceReading>);

const BLUETOOTH_INVENTORY: &str = "bluetooth_inventory";

/// Every reader. Where two answers are worth the same, the earlier one counts.
const READERS: [Reader; 19] = [
    ("razer", razer::read_all),
    ("logitech", logitech::read_all),
    ("ajazz", ajazz::read_all),
    ("steelseries", steelseries::read_all),
    ("corsair", corsair::read_all),
    ("hyperx", hyperx::read_all),
    ("logitech_headset", logitech_headset::read_all),
    ("headsets", headsets::read_all),
    ("soundcore", soundcore::read),
    ("windows", windows_battery::read_all),
    ("ble", ble_gatt::read_all_devices),
    ("hid", hid_battery::read_all),
    ("aula", aula::read_all),
    ("learned", learned::read_all),
    ("usb_inventory", wireless_inventory::read_usb_receivers),
    ("ghub", ghub::read_all),
    ("icue", icue::read_all),
    ("rules", rules::read_all),
    (BLUETOOTH_INVENTORY, wireless_inventory::read_bluetooth),
];

/// Which reader answers, with what, and after how many seconds.
type Answer = (usize, Vec<DeviceReading>, f32);

/// What each reader answered last, for a poll that asks only some of them or
/// ends without one. An answer that is late for its poll is there for the next.
pub struct LastAnswers {
    said: Vec<Option<Vec<DeviceReading>>>,
    /// The readers that have not answered yet, and since when.
    silent: Vec<Option<Instant>>,
    tx: Sender<Answer>,
    rx: Receiver<Answer>,
}

impl Default for LastAnswers {
    fn default() -> Self {
        let (tx, rx) = channel();
        Self { said: Vec::new(), silent: Vec::new(), tx, rx }
    }
}

impl LastAnswers {
    /// The readers that know a device on a charger. Empty when no reader says
    /// that anything charges.
    fn know_a_charge(&self) -> Vec<usize> {
        let answers = || self.said.iter().map(|answer| answer.as_deref().unwrap_or_default());
        let charging: Vec<_> = answers().flatten().filter(|device| device.charging).collect();
        let knows = |device: &DeviceReading| charging.iter().any(|other| same_device(other, device));
        answers().enumerate().filter(|(_, answer)| answer.iter().any(knows)).map(|(index, _)| index).collect()
    }
}

/// Poll specialized brands + generic Windows/BLE/HID discovery, then merge.
/// USB/vendor readings can be shown while Windows Bluetooth metadata is still
/// loading, which may otherwise leave a newly opened window empty for a minute.
pub fn read_all_with_partial<F: FnMut(DeviceSnapshot)>(emit_partials: bool, on_partial: F) -> DeviceSnapshot {
    read_round(emit_partials, false, &mut LastAnswers::default(), on_partial)
}

/// The same, or with `charging_only` just the readers that know a device on a
/// charger; the others keep what they said in `last`. So does a reader that is
/// late, but its devices are marked `unasked`.
pub fn read_round<F: FnMut(DeviceSnapshot)>(
    emit_partials: bool,
    charging_only: bool,
    last: &mut LastAnswers,
    on_partial: F,
) -> DeviceSnapshot {
    ask(&READERS, ANSWER_WITHIN, STANDS_FOR, emit_partials, charging_only, last, on_partial)
}

fn ask<F: FnMut(DeviceSnapshot)>(
    readers: &[Reader],
    within: Duration,
    stands_for: Duration,
    emit_partials: bool,
    charging_only: bool,
    last: &mut LastAnswers,
    mut on_partial: F,
) -> DeviceSnapshot {
    let poll_started = Instant::now();
    let asked = if charging_only { last.know_a_charge() } else { Vec::new() };
    let mut batches: Vec<Option<Vec<DeviceReading>>> = vec![None; readers.len()];
    last.said.resize(readers.len(), None);
    last.silent.resize(readers.len(), None);
    for (index, readings, _) in last.rx.try_iter() {
        if let (Some(slot), Some(silent)) = (batches.get_mut(index), last.silent.get_mut(index)) {
            *slot = Some(readings);
            *silent = None;
        }
    }

    // One channel delivers whichever reader finishes first. Preserve the old
    // reader precedence when merging so the final snapshot stays deterministic.
    let mut waiting = Vec::new();
    let slots = batches.iter_mut().zip(&mut last.said).zip(&mut last.silent);
    for ((index, &(_, read)), ((slot, said), silent)) in readers.iter().enumerate().zip(slots) {
        if silent.is_some() {
            continue;
        }
        if !asked.is_empty() && !asked.contains(&index) {
            *slot = slot.take().or_else(|| said.take());
            continue;
        }
        *silent = Some(poll_started);
        waiting.push(index);
        let tx = last.tx.clone();
        thread::spawn(move || {
            let started = Instant::now();
            let readings = read();
            let _ = tx.send((index, readings, started.elapsed().as_secs_f32()));
        });
    }

    let mut timings = Vec::new();
    let mut last_published = None;
    while !waiting.is_empty() {
        let Ok((index, readings, seconds)) = last.rx.recv_timeout(within.saturating_sub(poll_started.elapsed())) else {
            break;
        };
        waiting.retain(|other| *other != index);
        if let Some(silent) = last.silent.get_mut(index) {
            *silent = None;
        }
        if let Some((name, _)) = readers.get(index) {
            timings.push((*name, seconds));
        }
        // Bluetooth inventory is a cached presence list, not a new battery
        // measurement. Do not let that old cache alone complete a manual
        // refresh before any live reader has answered.
        let useful = !readings.is_empty() && readers.get(index).is_some_and(|(name, _)| *name != BLUETOOTH_INVENTORY);
        if let Some(slot) = batches.get_mut(index) {
            *slot = Some(readings);
        }
        if emit_partials && useful {
            let snapshot = snapshot_from_readings(merge_batches(&batches));
            if snapshot.devices.is_empty() {
                continue;
            }
            // Duplicate receiver interfaces often contribute no new card or
            // identity. Avoid re-emitting an unchanged partial snapshot.
            let fingerprint = serde_json::to_vec(&snapshot.devices).unwrap_or_default();
            if last_published.as_ref() != Some(&fingerprint) {
                last_published = Some(fingerprint);
                on_partial(snapshot);
            }
        }
    }

    for ((slot, said), silent) in batches.iter_mut().zip(&mut last.said).zip(&last.silent) {
        if slot.is_none() && silent.is_some_and(|since| since.elapsed() < stands_for) {
            *slot = said.take();
            for device in slot.iter_mut().flatten() {
                device.unasked = true;
            }
        }
    }

    let merged = merge_batches(&batches);
    last.said = batches;

    let elapsed = poll_started.elapsed().as_secs_f32();
    if elapsed > SLOW_POLL_SECONDS {
        timings.sort_by(|a, b| b.1.total_cmp(&a.1));
        let late = waiting.iter().filter_map(|index| readers.get(*index)).map(|(reader, _)| format!("{reader} not done"));
        let done = timings.iter().map(|(reader, secs)| format!("{reader} {secs:.1}s"));
        let detail = late.chain(done).collect::<Vec<_>>().join(", ");
        diagnostics::emit_line(&format!("[timing] slow poll {elapsed:.1}s — {detail}"));
    }

    snapshot_from_readings(merged)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Brand;
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[test]
    fn a_charge_is_followed_through_every_reader_that_knows_it() {
        let device = |name: &str, charging| {
            DeviceReading::ok(Brand::classify("", name), name, "Bluetooth", 60, charging).identified_as(name, "", name)
        };
        let answers = |charging| LastAnswers {
            said: vec![
                Some(vec![device("Mouse", false)]),
                None,
                Some(vec![device("Speaker", charging)]),
                Some(Vec::new()),
                // Windows names it as well, without knowing about the charger.
                Some(vec![device("Keyboard", false), device("Speaker", false)]),
            ],
            ..Default::default()
        };
        assert_eq!(answers(true).know_a_charge(), [2, 4]);
        assert!(answers(false).know_a_charge().is_empty());
        assert!(LastAnswers::default().know_a_charge().is_empty());
    }

    static HANGS: AtomicBool = AtomicBool::new(false);
    static STARTS: AtomicUsize = AtomicUsize::new(0);

    fn named(name: &str) -> Vec<DeviceReading> {
        vec![DeviceReading::ok(Brand::classify("", name), name, "Bluetooth", 60, false).identified_as(name, "", name)]
    }

    /// Hangs while told to, but not for ever, so that a poll which waits for it fails instead of hanging too.
    fn hanging() -> Vec<DeviceReading> {
        STARTS.fetch_add(1, Ordering::SeqCst);
        let since = Instant::now();
        while HANGS.load(Ordering::SeqCst) && since.elapsed() < Duration::from_secs(10) {
            thread::sleep(Duration::from_millis(5));
        }
        named("Speaker")
    }

    #[test]
    fn a_reader_that_hangs_does_not_hold_up_the_others() {
        const TWO: [Reader; 2] = [("mouse", || named("Mouse")), ("speaker", hanging)];
        let mut last = LastAnswers::default();
        // Each device by name, and whether it is only remembered.
        let mut round = |within, stands_for| -> Vec<(String, bool)> {
            let snapshot = ask(&TWO, within, stands_for, false, false, &mut last, |_| {});
            snapshot.devices.into_iter().map(|device| (device.model, device.unasked)).collect()
        };
        let (soon, long) = (Duration::from_secs(1), Duration::from_secs(600));
        let read = |name: &str| (name.to_owned(), false);
        let remembered = |name: &str| (name.to_owned(), true);
        assert_eq!(round(long, long), [read("Mouse"), read("Speaker")]);

        HANGS.store(true, Ordering::SeqCst);
        assert_eq!(round(soon, long), [read("Mouse"), remembered("Speaker")], "what it said last stands");
        assert_eq!(round(long, long), [read("Mouse"), remembered("Speaker")]);
        assert_eq!(STARTS.load(Ordering::SeqCst), 2, "it is not started again while it hangs");
        assert_eq!(round(long, Duration::ZERO), [read("Mouse")], "but not for ever");

        HANGS.store(false, Ordering::SeqCst);
        let back = (0..200).any(|_| {
            thread::sleep(Duration::from_millis(10));
            round(long, long) == [read("Mouse"), read("Speaker")]
        });
        assert!(back, "it is asked again once it has answered");
    }
}
