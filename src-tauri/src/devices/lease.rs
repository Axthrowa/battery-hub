// Copyright (c) 2026 AxthrowA. All rights reserved.
//! One conversation per device at a time.
//!
//! The readers run side by side and settings are written from other threads.
//! Two of them on the same hardware read each other's replies, so whoever
//! opens a device holds its lease until the handle is closed.

use std::collections::HashSet;
use std::sync::{Condvar, Mutex};
use std::time::Duration;

/// How long to wait for a device another thread is talking to.
pub const WAIT: Duration = Duration::from_secs(8);

static HELD: Mutex<Option<HashSet<String>>> = Mutex::new(None);
static FREED: Condvar = Condvar::new();

/// The right to talk to one device, given back when dropped.
pub struct Lease(String);

impl Drop for Lease {
    fn drop(&mut self) {
        HELD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_default().remove(&self.0);
        // Waiters for every device share the condvar, so all of them look.
        FREED.notify_all();
    }
}

/// The device behind a HID path, the same for all its interfaces and
/// collections. Two devices of one model share it too and take turns, which
/// costs a little time and nothing else.
pub fn key(path: &str) -> String {
    let hardware = path.split('#').nth(1).unwrap_or(path).to_ascii_lowercase();
    let parts: Vec<&str> =
        hardware.split('&').filter(|part| !part.starts_with("mi_") && !part.starts_with("col")).collect();
    parts.join("&")
}

/// Take the lease for `key`, or give up after `wait`. Never call this while
/// holding the shared HID context: lease first, context second.
pub fn acquire(key: String, wait: Duration) -> Option<Lease> {
    let held = HELD.lock().unwrap_or_else(|e| e.into_inner());
    let (mut held, _) = FREED
        .wait_timeout_while(held, wait, |held| held.get_or_insert_default().contains(&key))
        .unwrap_or_else(|e| e.into_inner());
    held.get_or_insert_default().insert(key.clone()).then(|| Lease(key))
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
}
