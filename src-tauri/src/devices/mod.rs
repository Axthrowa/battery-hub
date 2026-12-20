// Device code runs on reader threads and release builds abort on a panic,
// so an unwrap — or an index past the end of what a device sent — here would
// take the whole tray process down. Tests may index freely.
#![warn(clippy::unwrap_used)]
#![cfg_attr(not(test), warn(clippy::indexing_slicing))]
mod ajazz;
pub mod autolearn;
mod ajazz_config;
mod aula;
pub mod ble_gatt;
mod brand;
mod corsair;
mod catalog;
pub mod diagnostics;
pub mod discover;
pub mod hid;
mod hid_battery;
mod headsets;
mod hid_descriptor;
mod hyperx;
mod kind;
pub mod learned;
mod lease;
pub mod ghub;
mod icue;
mod logitech;
mod logitech_config;
mod logitech_headset;
mod mouse;
mod razer;
mod razer_config;
pub mod rules;
pub mod razer_headset;
pub mod report;
pub mod soundcore;
#[cfg(windows)]
mod soundcore_rfcomm;
mod known;
mod steelseries;
mod target;
mod trust;
pub mod stepped;
mod windows_battery;
mod known_names;
mod merge;
mod poll;
pub mod plausibility;
mod reading;
#[cfg(test)]
mod replay_tests;
mod wireless_inventory;

pub(crate) use merge::generic_model;
pub use brand::Brand;
pub use kind::DeviceKind;
pub use mouse::{MouseChange, MouseConfig};
pub use known_names::keep_known_names;
pub use merge::overlay_previous;
pub use poll::read_all_with_partial;
pub use reading::{BatteryReading, DeviceReading, DeviceSnapshot, RANK_DESCRIPTOR, RANK_VENDOR};
pub use windows_battery::SYSTEM_BATTERY_ID;

use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

pub fn on_bluetooth_inventory_update(callback: impl Fn() + Send + Sync + 'static) {
    wireless_inventory::set_bluetooth_update_notifier(Arc::new(callback));
}

/// Vendor protocols built from published documentation but not proven on
/// hardware here (Razer today) stay off until the user opts in.
static EXPERIMENTAL: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

pub fn set_experimental(enabled: bool) {
    EXPERIMENTAL.store(enabled, std::sync::atomic::Ordering::Relaxed);
}

pub fn experimental() -> bool {
    EXPERIMENTAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// Change a mouse's DPI, stage or report rate. `target` is the one the mouse
/// reported in its `MouseConfig`; the returned config is read back from it.
pub fn apply_mouse_change(target: &str, change: &MouseChange) -> Result<MouseConfig, String> {
    let parts: Vec<&str> = target.split(':').collect();
    let hex = |s: &str| u16::from_str_radix(s, 16).map_err(|_| format!("bad target {target}"));
    match parts.as_slice() {
        ["ajazz" | "razer", _] if change.onboard => Err(mouse::NO_ONBOARD_MODE.into()),
        ["ajazz", pid] => ajazz::apply(hex(pid)?, change),
        ["logitech", pid, index] => {
            let index: u8 = index.parse().map_err(|_| format!("bad target {target}"))?;
            logitech::apply(hex(pid)?, index, change)
        }
        ["razer", pid] if experimental() => razer_config::apply(hex(pid)?, change),
        ["razer", _] => Err("experimental device support is off".into()),
        _ => Err(format!("unknown mouse {target}")),
    }
}

pub fn any_radio_present() -> bool {
    razer::dongle_present()
        || logitech::receiver_present()
        || ajazz::receiver_present()
        || aula::receiver_present()
}

/// Random and mutated byte strings for the "no panic on any input" tests of
/// the parsers that read what a device sends. A USB or Bluetooth device
/// chooses those bytes, and with `panic = "abort"` one panic ends the tray
/// process. Deterministic (fixed seed), so a failure reproduces.
#[cfg(test)]
pub(crate) fn fuzz_inputs(seeds: &[&[u8]]) -> Vec<Vec<u8>> {
    let mut state: u64 = 0x9E37_79B9_7F4A_7C15;
    let mut next = move || {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state
    };
    let mut out: Vec<Vec<u8>> = (0..=80).map(|len| vec![0u8; len]).collect();
    out.extend((0..=80).map(|len| vec![0xFFu8; len]));
    for _ in 0..4000 {
        let len = (next() % 300) as usize;
        out.push((0..len).map(|_| next() as u8).collect());
    }
    for seed in seeds {
        for _ in 0..2000 {
            let mut bytes = seed.to_vec();
            for _ in 0..1 + next() % 4 {
                match next() % 4 {
                    0 if !bytes.is_empty() => {
                        let at = (next() as usize) % bytes.len();
                        bytes[at] = next() as u8;
                    }
                    1 if !bytes.is_empty() => {
                        let keep = (next() as usize) % bytes.len();
                        bytes.truncate(keep);
                    }
                    2 => bytes.push(next() as u8),
                    _ => {
                        let at = (next() as usize) % (bytes.len() + 1);
                        bytes.insert(at, if next() % 2 == 0 { 0xFF } else { 0x00 });
                    }
                }
            }
            out.push(bytes);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn other_brands_have_no_onboard_mode_to_return_to() {
        let onboard = MouseChange { onboard: true, ..Default::default() };
        for target in ["ajazz:5007", "razer:0084"] {
            assert_eq!(apply_mouse_change(target, &onboard), Err("this mouse has no onboard mode".into()), "{target}");
        }
    }

    /// What the vendor readers report on this machine, read-only.
    /// `cargo test readers_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn readers_live() {
        for reading in logitech::read_all().into_iter().chain(ajazz::read_all()) {
            println!(
                "{:<26} ok={} percent={:?} transport={} config={}",
                reading.product,
                reading.ok,
                reading.percent,
                reading.transport,
                reading
                    .mouse_config
                    .as_ref()
                    .map(|c| format!("{:?} DPI {:?} Hz", c.dpi, c.polling_hz))
                    .unwrap_or_else(|| "-".into())
            );
        }
    }
}
