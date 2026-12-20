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
