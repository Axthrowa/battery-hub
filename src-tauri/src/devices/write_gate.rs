// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Whether a device's settings may be written now.
//!
//! G HUB and Synapse talk to the same collections as the readers here. Two
//! programs writing to one device can take each other's replies, and whoever
//! writes last undoes the other, so while the maker's app runs it has the
//! settings to itself. The user can also keep this app from writing at all.

use std::sync::atomic::{AtomicBool, Ordering};

use super::hid::{LOGITECH_VID, RAZER_VID};

/// Off until the user asks for it.
static READ_ONLY: AtomicBool = AtomicBool::new(false);

/// Whether that changed anything.
pub fn set_read_only(enabled: bool) -> bool {
    READ_ONLY.swap(enabled, Ordering::Relaxed) != enabled
}

/// The maker's app and the processes that mean it is running, matched whole:
/// `lghub_updater.exe` is a service that runs whether G HUB is open or not.
fn vendor_app(vendor_id: u16) -> Option<(&'static str, &'static [&'static str])> {
    match vendor_id {
        LOGITECH_VID => Some(("G HUB", &["lghub_agent.exe", "lghub.exe"])),
        RAZER_VID => Some(("Razer Synapse", &["RazerAppEngine.exe", "Razer Synapse 3.exe"])),
        _ => None,
    }
}

fn decide(read_only: bool, running: &[String], vendor_id: u16) -> Result<(), String> {
    if read_only {
        return Err("read-only mode is on in the settings; switch it off to change this device".into());
    }
    match vendor_app(vendor_id) {
        Some((app, processes)) if running.iter().any(|name| processes.iter().any(|p| p.eq_ignore_ascii_case(name))) => {
            Err(format!("{app} is running and manages this device; quit it, also from the tray, and try again"))
        }
        _ => Ok(()),
    }
}

/// Asked before every settings write. It lists the running processes, so not
/// while holding a lock others wait on.
///
/// When Windows cannot list them the list is empty and the write goes ahead:
/// a refusal would name an app that may not even be installed, and leave the
/// user nothing to close.
pub(super) fn check(vendor_id: u16) -> Result<(), String> {
    decide(read_only(), &running(), vendor_id)
}

#[cfg(not(test))]
fn read_only() -> bool {
    READ_ONLY.load(Ordering::Relaxed)
}

#[cfg(not(test))]
use super::report::process_names as running;

// What runs on the PC the tests run on must not decide whether they pass, nor
// must one test's read-only mode reach the tests beside it.
#[cfg(test)]
thread_local! {
    static READ_ONLY_HERE: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static RUNNING: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

#[cfg(test)]
fn read_only() -> bool {
    READ_ONLY_HERE.get()
}

#[cfg(test)]
fn running() -> Vec<String> {
    RUNNING.with_borrow(Clone::clone)
}

/// Runs `body` as if these processes, and no others, were running.
#[cfg(test)]
pub(super) fn while_running<T>(names: &[&str], body: impl FnOnce() -> T) -> T {
    RUNNING.set(names.iter().map(|name| name.to_string()).collect());
    let result = body();
    RUNNING.take();
    result
}

/// Runs `body` with read-only mode on.
#[cfg(test)]
pub(super) fn while_read_only<T>(body: impl FnOnce() -> T) -> T {
    READ_ONLY_HERE.set(true);
    let result = body();
    READ_ONLY_HERE.set(false);
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_not_written_while_the_vendor_app_runs() {
        let run = |names: &[&str]| names.iter().map(|n| n.to_string()).collect::<Vec<_>>();
        assert!(decide(false, &run(&["lghub_agent.exe"]), 0x046D).unwrap_err().contains("G HUB"));
        assert!(decide(false, &run(&["LGHUB_AGENT.EXE"]), 0x046D).is_err());
        assert!(decide(false, &run(&["lghub_updater.exe"]), 0x046D).is_ok(), "the updater service always runs");
        assert!(decide(false, &run(&["RazerAppEngine.exe"]), 0x1532).unwrap_err().contains("Synapse"));
        assert!(decide(false, &run(&["RazerAppEngine.exe"]), 0x046D).is_ok(), "another vendor's app");
        assert!(decide(false, &run(&["lghub_agent.exe"]), 0x3151).is_ok());
    }

    #[test]
    fn read_only_mode_refuses_every_vendor() {
        for vendor in [0x046D, 0x1532, 0x3151] {
            assert!(decide(true, &[], vendor).unwrap_err().contains("read-only"));
        }
    }

    /// The window sends the switch each time it opens.
    #[test]
    fn the_switch_says_whether_it_moved() {
        assert_eq!([true, true, false, false].map(set_read_only), [true, false, true, false]);
    }

    #[test]
    fn the_check_follows_the_setting() {
        assert_eq!(check(0x3151), Ok(()));
        let refused = while_read_only(|| check(0x3151));
        // No label: the settings window is in the user's language, this is not.
        assert_eq!(refused, Err("read-only mode is on in the settings; switch it off to change this device".into()));
        assert_eq!(check(0x3151), Ok(()));
    }
}
