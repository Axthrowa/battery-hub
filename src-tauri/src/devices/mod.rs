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
pub mod quiet;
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
mod write_gate;

pub(crate) use merge::{generic_model, same_device};
pub use brand::Brand;
pub use kind::DeviceKind;
pub use mouse::{MouseChange, MouseConfig};
pub use known_names::keep_known_names;
pub use merge::overlay_previous;
pub use poll::{read_all_with_partial, read_round, LastAnswers};
pub use reading::{BatteryReading, DeviceReading, DeviceSnapshot, RANK_DESCRIPTOR, RANK_VENDOR};
pub use windows_battery::SYSTEM_BATTERY_ID;
pub use write_gate::set_read_only;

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

/// Whether that changed anything.
pub fn set_experimental(enabled: bool) -> bool {
    EXPERIMENTAL.swap(enabled, std::sync::atomic::Ordering::Relaxed) != enabled
}

pub fn experimental() -> bool {
    EXPERIMENTAL.load(std::sync::atomic::Ordering::Relaxed)
}

/// Whether the mouse `target` names may be written to now, and if not, why.
pub fn writable(target: &str) -> Result<(), String> {
    write_gate::check(match target.split(':').next() {
        Some("ajazz") => hid::AJAZZ_VID,
        Some("logitech") => hid::LOGITECH_VID,
        Some("razer") => hid::RAZER_VID,
        _ => return Err(format!("unknown mouse {target}")),
    })
}

/// Change a mouse's DPI, stage or report rate. `target` is the one the mouse
/// reported in its `MouseConfig`; the returned config is read back from it.
pub fn apply_mouse_change(target: &str, change: &MouseChange) -> Result<MouseConfig, String> {
    let parts: Vec<&str> = target.split(':').collect();
    let hex = |s: &str| u16::from_str_radix(s, 16).map_err(|_| format!("bad target {target}"));
    match parts.as_slice() {
        ["ajazz" | "razer", _] if change.onboard => Err(mouse::NO_ONBOARD_MODE.into()),
        ["ajazz", pid] => {
            let pid = hex(pid)?;
            ajazz::changeable(pid)?;
            writable(target)?;
            ajazz::apply(pid, change)
        }
        ["logitech", pid, index] => {
            let index: u8 = index.parse().map_err(|_| format!("bad target {target}"))?;
            let pid = hex(pid)?;
            writable(target)?;
            logitech::apply(pid, index, change)
        }
        ["razer", pid] if experimental() => {
            let pid = hex(pid)?;
            writable(target)?;
            razer_config::apply(pid, change)
        }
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

    /// The products do not exist, so even without the gate nothing is written.
    #[test]
    fn a_change_is_refused_before_the_device_is_looked_for() {
        let dpi = MouseChange { dpi: Some(800), ..Default::default() };
        write_gate::while_running(&["lghub_agent.exe", "RazerAppEngine.exe"], || {
            assert!(apply_mouse_change("logitech:fffe:1", &dpi).unwrap_err().contains("G HUB"));
            assert!(razer_headset::apply(0xFFFE, &Default::default()).unwrap_err().contains("Synapse"));
            assert!(writable("logitech:c54d:1").unwrap_err().contains("G HUB"));
            assert!(writable("razer:0084").unwrap_err().contains("Synapse"));
            assert_eq!(writable("ajazz:5007"), Ok(()), "no app of its own is known");
        });
        let refused = write_gate::while_read_only(|| writable("ajazz:5007"));
        assert!(refused.unwrap_err().contains("read-only"));
        assert_eq!(writable("logitech:c54d:1"), Ok(()));
    }

    #[test]
    fn a_change_that_cannot_work_is_not_blamed_on_the_gate() {
        let dpi = MouseChange { dpi: Some(800), ..Default::default() };
        let onboard = MouseChange { onboard: true, ..Default::default() };
        write_gate::while_read_only(|| {
            for (target, change, error) in [
                ("ajazz:fffe", &dpi, "this mouse model is not known well enough to change its settings"),
                ("logitech:zz:1", &dpi, "bad target logitech:zz:1"),
                ("logitech:c54d:x", &dpi, "bad target logitech:c54d:x"),
                ("razer:0084", &onboard, "this mouse has no onboard mode"),
                ("razer:0084", &dpi, "experimental device support is off"),
                ("acme:1", &dpi, "unknown mouse acme:1"),
            ] {
                assert_eq!(apply_mouse_change(target, change), Err(error.into()));
            }
        });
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
