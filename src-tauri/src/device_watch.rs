// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Poll as soon as hardware comes or goes, instead of waiting for the timer.
//!
//! Plugging in a cable to charge makes most wireless mice, keyboards and
//! headsets enumerate as their own USB device, and switching on a Bluetooth
//! headset or speaker adds its audio interfaces. Either shows up here within
//! milliseconds; the poll timer could take twenty seconds. One plug-in fires a
//! burst of notifications (one per interface), so they are folded into a poll
//! now and one shortly after, when a freshly enumerated device has settled.

#![cfg(windows)]

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::OnceLock;
use std::time::Duration;
use windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_Register_Notification, CM_NOTIFY_ACTION, CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL,
    CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, CM_NOTIFY_EVENT_DATA, CM_NOTIFY_FILTER,
    CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES, CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, CR_SUCCESS,
    HCMNOTIFICATION,
};
use windows::Win32::Devices::HumanInterfaceDevice::GUID_DEVINTERFACE_HID;

/// A device that has just enumerated often needs a moment before it answers.
const SETTLE: Duration = Duration::from_millis(2500);
/// Notifications closer together than this belong to the same plug-in.
const BURST_MS: u64 = 1500;

type Nudge = Box<dyn Fn() + Send + Sync>;

fn nudge() -> &'static OnceLock<Nudge> {
    static NUDGE: OnceLock<Nudge> = OnceLock::new();
    &NUDGE
}

static LAST_BURST_MS: AtomicU64 = AtomicU64::new(0);
/// A HID interface came or went since the last follow-up poll.
static HID_CHANGED: AtomicBool = AtomicBool::new(false);

fn now_ms() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Whether the notification is about a HID interface, the only kind that is
/// asked less often when it stays silent.
///
/// # Safety
/// `data` is null or what Windows passes along with an interface notification.
unsafe fn is_hid(data: *const CM_NOTIFY_EVENT_DATA) -> bool {
    // SAFETY: an interface notification carries the interface member of the union.
    unsafe { data.as_ref().is_some_and(|data| data.u.DeviceInterface.ClassGuid == GUID_DEVINTERFACE_HID) }
}

unsafe extern "system" fn on_change(
    _notify: HCMNOTIFICATION,
    _context: *const core::ffi::c_void,
    action: CM_NOTIFY_ACTION,
    data: *const CM_NOTIFY_EVENT_DATA,
    _size: u32,
) -> u32 {
    if action != CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL && action != CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL {
        return 0;
    }
    // A removal counts too: pulling a mouse's cable removes the wired device,
    // and the mouse is then on the receiver that was silent while it charged.
    // Windows announces an interface when its driver starts or stops, not when
    // somebody opens it, so the polls themselves cannot cause this.
    // SAFETY: `data` is what Windows passed for this interface.
    if unsafe { is_hid(data) } {
        HID_CHANGED.store(true, Ordering::Release);
        crate::devices::quiet::reset();
    }
    let Some(poll) = nudge().get() else {
        return 0;
    };
    // Always ask for a poll; the flag it sets is idempotent. Only the first
    // notification of a burst schedules the follow-up.
    poll();
    let now = now_ms();
    let last = LAST_BURST_MS.swap(now, Ordering::AcqRel);
    if now.saturating_sub(last) > BURST_MS {
        std::thread::spawn(|| {
            std::thread::sleep(SETTLE);
            follow_up();
        });
    }
    0
}

/// The poll after the device has settled. The ones before it may have found
/// the device still silent, which must not keep this one from asking it.
fn follow_up() {
    if HID_CHANGED.swap(false, Ordering::AcqRel) {
        crate::devices::quiet::reset();
    }
    if let Some(poll) = nudge().get() {
        poll();
    }
}

/// Start watching; `poll` asks the poll loop for an immediate pass. The
/// registration lives as long as the process. Returns whether Windows took it.
pub fn start(poll: impl Fn() + Send + Sync + 'static) -> bool {
    if nudge().set(Box::new(poll)).is_err() {
        return false;
    }
    let filter = CM_NOTIFY_FILTER {
        cbSize: std::mem::size_of::<CM_NOTIFY_FILTER>() as u32,
        Flags: CM_NOTIFY_FILTER_FLAG_ALL_INTERFACE_CLASSES,
        FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE,
        ..Default::default()
    };
    let mut handle = HCMNOTIFICATION::default();
    // SAFETY: `filter` and `handle` outlive the call; `on_change` is an extern "system" fn of the signature the API expects.
    let result = unsafe { CM_Register_Notification(&filter, None, Some(on_change), &mut handle) };
    if result != CR_SUCCESS {
        crate::devices::diagnostics::emit_line(&format!("[watch] device notifications unavailable: {result:?}"));
        return false;
    }
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_accepts_the_registration() {
        assert!(start(|| {}), "CM_Register_Notification refused the filter");
    }

    #[test]
    fn a_hid_interface_that_comes_or_goes_has_silent_devices_asked_at_once() {
        use crate::devices::quiet;
        let still_silent_after = |action, class| {
            for _ in 0..3 {
                quiet::note("t:1", false);
            }
            let mut data = CM_NOTIFY_EVENT_DATA { FilterType: CM_NOTIFY_FILTER_TYPE_DEVICEINTERFACE, ..Default::default() };
            data.u.DeviceInterface.ClassGuid = class;
            // SAFETY: `data` outlives the call and holds the interface member.
            unsafe { on_change(HCMNOTIFICATION::default(), std::ptr::null(), action, &data, 0) };
            let silent = quiet::silent("t:1");
            quiet::reset();
            silent
        };
        let other = windows::core::GUID::zeroed();
        assert!(!still_silent_after(CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, GUID_DEVINTERFACE_HID));
        assert!(
            !still_silent_after(CM_NOTIFY_ACTION_DEVICEINTERFACEREMOVAL, GUID_DEVINTERFACE_HID),
            "a mouse taken off its cable is on its receiver, which was silent meanwhile"
        );

        // The poll after the device has settled asks them too.
        for _ in 0..3 {
            quiet::note("t:1", false);
        }
        follow_up();
        assert!(!quiet::silent("t:1"));

        assert!(still_silent_after(CM_NOTIFY_ACTION_DEVICEINTERFACEARRIVAL, other), "a speaker, a drive");
        for _ in 0..3 {
            quiet::note("t:1", false);
        }
        follow_up();
        assert!(quiet::silent("t:1"), "no HID interface changed since the last follow-up");
    }
}
