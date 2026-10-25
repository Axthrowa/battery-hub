mod ajazz;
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
mod logitech;
mod logitech_config;
mod logitech_headset;
mod mouse;
mod razer;
mod razer_config;
pub mod report;
pub mod soundcore;
#[cfg(windows)]
mod soundcore_rfcomm;
mod known;
mod steelseries;
mod trust;
pub mod stepped;
mod windows_battery;
mod known_names;
mod merge;
mod poll;
mod reading;
mod wireless_inventory;

pub(crate) use merge::generic_model;
pub use brand::Brand;
pub use kind::DeviceKind;
pub use mouse::{MouseChange, MouseConfig};
pub use known_names::keep_known_names;
pub use merge::overlay_previous;
pub use poll::read_all_with_partial;
pub use reading::{BatteryReading, DeviceReading, DeviceSnapshot, RANK_DESCRIPTOR, RANK_VENDOR};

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

#[cfg(test)]
mod tests {
    use super::*;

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
