// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One conversation per device at a time.
//!
//! The readers run side by side and settings are written from other threads.
//! Two of them on the same hardware read each other's replies, so whoever
//! opens a device holds its lease until the handle is closed.

use std::collections::{BTreeMap, VecDeque};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::Duration;

/// How long to wait for a device another thread is talking to.
pub const WAIT: Duration = Duration::from_secs(8);

/// Tickets per device in the order they were asked for; the first one holds
/// the device. Without an order, a reader that drops its lease and takes it
/// again for the next collection usually beats the thread it just woke.
type Lines = BTreeMap<String, VecDeque<u64>>;

static LINES: Mutex<Lines> = Mutex::new(BTreeMap::new());
static MOVED: Condvar = Condvar::new();
static NEXT_TICKET: AtomicU64 = AtomicU64::new(0);

fn lines() -> MutexGuard<'static, Lines> {
    LINES.lock().unwrap_or_else(|e| e.into_inner())
}

/// A place in a device's line, and the right to talk to the device once it is
/// the first. Dropping it leaves the line, whether its turn came or not.
pub struct Lease {
    key: String,
    ticket: u64,
}

impl Lease {
    fn is_first(&self, lines: &Lines) -> bool {
        lines.get(&self.key).and_then(VecDeque::front) == Some(&self.ticket)
    }
}

impl Drop for Lease {
    fn drop(&mut self) {
        let mut lines = lines();
        if let Some(line) = lines.get_mut(&self.key) {
            line.retain(|ticket| *ticket != self.ticket);
            if line.is_empty() {
                lines.remove(&self.key);
            }
        }
        // Waiters for every device share the condvar, so all of them look.
        MOVED.notify_all();
    }
}

/// The device behind a HID path, the same for all its interfaces and
/// collections. Two devices of one model share it too and stand in one line,
/// so a request to one can wait on the other.
pub fn key(path: &str) -> String {
    let hardware = path.split('#').nth(1).unwrap_or(path).to_ascii_lowercase();
    let parts: Vec<&str> =
        hardware.split('&').filter(|part| !part.starts_with("mi_") && !part.starts_with("col")).collect();
    parts.join("&")
}

/// The vendor in a key: `vid_046d` over USB, `vid&02046d` or `vid&0002046d`
/// over Bluetooth, where the digits in front say who assigned the number.
pub fn vendor(key: &str) -> Option<u16> {
    let at = key.find("vid_").or_else(|| key.find("vid&"))?;
    let digits: String = key.get(at + 4..)?.chars().take_while(char::is_ascii_hexdigit).collect();
    u16::from_str_radix(digits.get(digits.len().checked_sub(4)?..)?, 16).ok()
}

/// Wait until nobody talks to a device of this vendor, at most `wait`; false
/// when somebody still does.
pub fn wait_until_idle(vendor_id: u16, wait: Duration) -> bool {
    let busy = |lines: &mut Lines| lines.keys().any(|key| vendor(key) == Some(vendor_id));
    let (mut lines, _) = MOVED.wait_timeout_while(lines(), wait, busy).unwrap_or_else(|e| e.into_inner());
    !busy(&mut lines)
}

/// Take the lease for `key`, first come first served, or give up after `wait`.
/// Never call this while holding the shared HID context: lease first, context
/// second.
pub fn acquire(key: String, wait: Duration) -> Option<Lease> {
    let lease = Lease { key, ticket: NEXT_TICKET.fetch_add(1, Ordering::Relaxed) };
    let mut line = lines();
    line.entry(lease.key.clone()).or_default().push_back(lease.ticket);
    let (line, _) =
        MOVED.wait_timeout_while(line, wait, |lines| !lease.is_first(lines)).unwrap_or_else(|e| e.into_inner());
    let served = lease.is_first(&line);
    // Dropping an unserved lease locks the lines to leave them.
    drop(line);
    served.then_some(lease)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interfaces_of_one_device_share_a_key() {
        let a = key(r"\\?\HID#VID_3151&PID_5007&MI_02&Col01#7&1a2b&0&0000#{guid}");
        let b = key(r"\\?\hid#vid_3151&pid_5007&mi_01#8&9f9f&0&0000#{guid}");
        assert_eq!(a, "vid_3151&pid_5007");
        assert_eq!(a, b);
        assert_ne!(a, key(r"\\?\hid#vid_3151&pid_4026&mi_02#7&1a2b&0&0000#{guid}"));
        assert_eq!(key("odd path"), "odd path");
    }

    #[test]
    fn the_vendor_is_read_from_usb_and_bluetooth_keys() {
        let usb = key(r"\\?\HID#VID_046D&PID_C54D&MI_02&Col01#7&1a2b&0&0000#{guid}");
        // The digits before the vendor's own four say who assigned the number.
        let low_energy =
            key(r"\\?\hid#{00001812-0000-1000-8000-00805f9b34fb}_dev_vid&02046d_pid&b034_rev&0007_aa01&col02#9&1#{guid}");
        let classic = key(r"\\?\hid#{00001124-0000-1000-8000-00805f9b34fb}_vid&0002046d_pid&b342&col01#9&1#{guid}");
        for key in [usb, low_energy, classic] {
            assert_eq!(vendor(&key), Some(0x046D), "{key}");
        }
        assert_eq!(vendor("vid_1532&pid_007d"), Some(0x1532));
        for odd in ["", "odd path", "vid_", "vid_46d&pid_c54d", "vid&"] {
            assert_eq!(vendor(odd), None, "{odd}");
        }
    }

    #[test]
    fn waiting_for_a_vendor_ends_when_its_last_conversation_does() {
        let usb = acquire("vid_fe01&pid_0001".into(), Duration::from_secs(1)).unwrap();
        let bluetooth = acquire("{1812}_dev_vid&02fe01_pid&0002".into(), Duration::from_secs(1)).unwrap();
        assert!(wait_until_idle(0xFE02, Duration::ZERO), "another vendor's conversation is no reason to wait");
        assert!(!wait_until_idle(0xFE01, Duration::from_millis(10)), "gives up instead of hanging");
        drop(usb);
        assert!(!wait_until_idle(0xFE01, Duration::from_millis(10)), "the Bluetooth one is still running");
        let waiter = std::thread::spawn(|| wait_until_idle(0xFE01, Duration::from_secs(5)));
        drop(bluetooth);
        assert!(waiter.join().unwrap());
    }

    #[test]
    fn a_second_conversation_waits_for_the_first() {
        let k = "test-wait".to_string();
        let held = acquire(k.clone(), Duration::from_secs(1)).unwrap();
        assert!(acquire(k.clone(), Duration::from_millis(30)).is_none(), "gives up instead of hanging");
        let waiter = std::thread::spawn({ let k = k.clone(); move || acquire(k, Duration::from_secs(2)).is_some() });
        std::thread::sleep(Duration::from_millis(50));
        drop(held);
        assert!(waiter.join().unwrap());
        assert!(acquire("another".into(), Duration::from_millis(30)).is_some(), "other devices are not held up");
    }

    /// A reader goes from one collection to the next with a drop and an open
    /// right after it; a waiter must get in between.
    #[test]
    fn a_looping_holder_lets_a_waiter_in_after_one_hold() {
        use std::sync::atomic::AtomicBool;
        let k = "test-loop";
        let served = std::sync::Arc::new(AtomicBool::new(false));
        let held = acquire(k.into(), Duration::from_secs(1)).unwrap();
        let waiter = std::thread::spawn({
            let served = served.clone();
            move || {
                let _lease = acquire(k.into(), Duration::from_secs(5)).unwrap();
                served.store(true, Ordering::SeqCst);
            }
        });
        while lines().get(k).map_or(0, VecDeque::len) < 2 {
            std::thread::sleep(Duration::from_millis(1));
        }
        drop(held);
        let _again = acquire(k.into(), Duration::from_secs(5)).unwrap();
        assert!(served.load(Ordering::SeqCst), "the holder went again before the waiter");
        waiter.join().unwrap();
    }

    #[test]
    fn a_waiter_that_gave_up_does_not_block_the_next_one() {
        let k = "test-gave-up";
        let held = acquire(k.into(), Duration::from_secs(1)).unwrap();
        assert!(acquire(k.into(), Duration::from_millis(10)).is_none());
        drop(held);
        assert!(acquire(k.into(), Duration::from_millis(10)).is_some());
        assert!(!lines().contains_key(k), "an empty line is forgotten");
    }
}
