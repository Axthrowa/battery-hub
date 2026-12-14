// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One pass over every reader, in parallel, publishing each batch as it lands.

use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Instant;

use super::merge::{merge_batches, snapshot_from_readings};
use super::{
    ajazz, aula, ble_gatt, corsair, diagnostics, ghub, headsets, icue, hid_battery, hyperx, learned, logitech,
    logitech_headset, razer, rules, soundcore, steelseries, windows_battery, wireless_inventory,
    DeviceReading, DeviceSnapshot,
};


/// Only report per-reader timings when a poll is slow enough to matter.
const SLOW_POLL_SECONDS: f32 = 3.0;

type Timings = Arc<Mutex<Vec<(&'static str, f32)>>>;

pub(super) fn record(timings: &Timings, reader: &'static str, started: Instant) {
    if let Ok(mut list) = timings.lock() {
        list.push((reader, started.elapsed().as_secs_f32()));
    }
}

/// Poll specialized brands + generic Windows/BLE/HID discovery, then merge.
/// USB/vendor readings can be shown while Windows Bluetooth metadata is still
/// loading, which may otherwise leave a newly opened window empty for a minute.
pub fn read_all_with_partial<F: FnMut(DeviceSnapshot)>(
    emit_partials: bool,
    mut on_partial: F,
) -> DeviceSnapshot {
    let poll_started = Instant::now();
    let timings: Timings = Arc::new(Mutex::new(Vec::new()));
    const READER_COUNT: usize = 19;
    const BLUETOOTH_INVENTORY: usize = READER_COUNT - 1;
    let (tx, rx) = std::sync::mpsc::channel::<(usize, Vec<DeviceReading>)>();
    let mut handles = Vec::with_capacity(READER_COUNT);

    // One channel delivers whichever reader finishes first. Preserve the old
    // reader precedence when merging so the final snapshot stays deterministic.
    macro_rules! spawn_reader {
        ($index:expr, $name:literal, $read:expr) => {{
            let tx = tx.clone();
            let timings = timings.clone();
            handles.push(thread::spawn(move || {
                let started = Instant::now();
                let readings = $read;
                record(&timings, $name, started);
                let _ = tx.send(($index, readings));
            }));
        }};
    }

    spawn_reader!(0, "razer", razer::read_all());
    spawn_reader!(1, "logitech", logitech::read_all());
    spawn_reader!(2, "ajazz", ajazz::read_all());
    spawn_reader!(3, "steelseries", steelseries::read_all());
    spawn_reader!(4, "corsair", corsair::read_all());
    spawn_reader!(5, "hyperx", hyperx::read_all());
    spawn_reader!(6, "logitech_headset", logitech_headset::read_all());
    spawn_reader!(7, "headsets", headsets::read_all());
    spawn_reader!(8, "soundcore", soundcore::read());
    spawn_reader!(9, "windows", windows_battery::read_all());
    spawn_reader!(10, "ble", ble_gatt::read_all_devices());
    spawn_reader!(11, "hid", hid_battery::read_all());
    spawn_reader!(12, "aula", aula::read_all());
    spawn_reader!(13, "learned", learned::read_all());
    spawn_reader!(
        14,
        "usb_inventory",
        wireless_inventory::read_usb_receivers()
    );
    spawn_reader!(15, "ghub", ghub::read_all());
    spawn_reader!(16, "icue", icue::read_all());
    spawn_reader!(17, "rules", rules::read_all());
    spawn_reader!(
        BLUETOOTH_INVENTORY,
        "bluetooth_inventory",
        wireless_inventory::read_bluetooth()
    );
    drop(tx);

    let mut batches: Vec<Option<Vec<DeviceReading>>> = vec![None; READER_COUNT];
    let mut last_published = None;
    for (index, readings) in rx {
        // Bluetooth inventory is a cached presence list, not a new battery
        // measurement. Do not let that old cache alone complete a manual
        // refresh before any live reader has answered.
        let useful = !readings.is_empty() && index != BLUETOOTH_INVENTORY;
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

    for handle in handles {
        let _ = handle.join();
    }

    let merged = merge_batches(&batches);

    let elapsed = poll_started.elapsed().as_secs_f32();
    if elapsed > SLOW_POLL_SECONDS {
        let mut list = timings.lock().map(|l| l.clone()).unwrap_or_default();
        list.sort_by(|a, b| b.1.total_cmp(&a.1));
        let detail = list
            .iter()
            .map(|(reader, secs)| format!("{reader} {secs:.1}s"))
            .collect::<Vec<_>>()
            .join(", ");
        diagnostics::emit_line(&format!("[timing] slow poll {elapsed:.1}s — {detail}"));
    }

    snapshot_from_readings(merged)
}
