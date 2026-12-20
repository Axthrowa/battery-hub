// Copyright (c) 2026 AxthrowA. All rights reserved.
//! How long a device has not answered, and whether to ask it again yet.
//!
//! A receiver stays plugged in while its device is off, and nothing it says
//! tells the two apart: it just does not answer. Asking at full effort on
//! every poll costs seconds of waiting and radio traffic for nothing, so after
//! a few silent polls a device is asked less often, or more briefly with a
//! full attempt every few polls. Silence means the device was opened, asked,
//! and gave no usable answer; one that could not be opened was not asked, and
//! an "I am off" from the receiver is an answer.
//!
//! Nothing here reaches the readings: a reader reports a device it did not ask
//! the way it reports one that stayed silent.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use super::hid::{self, HidDevice};

/// A frame is lost now and then, so a missed poll or two changes nothing.
const SILENT_POLLS: u32 = 3;
/// One silent poll in this many is at full effort. A device that is back may
/// need longer than the brief question waits, and switching it on is no event
/// that `reset` hears of.
const FULL_EVERY: u32 = 5;
/// How long a silent device is left alone between two questions.
const REST: Duration = Duration::from_secs(30);

#[derive(Default)]
struct Silence {
    /// Polls in a row without an answer.
    polls: u32,
    /// When the last of them ended.
    asked: Option<Instant>,
}

impl Silence {
    fn brief(&self) -> bool {
        self.polls >= SILENT_POLLS && !self.polls.is_multiple_of(FULL_EVERY)
    }

    fn due(&self, now: Instant) -> bool {
        self.polls < SILENT_POLLS || self.asked.is_none_or(|asked| now.saturating_duration_since(asked) >= REST)
    }
}

#[cfg(not(test))]
fn with<T>(f: impl FnOnce(&mut HashMap<String, Silence>) -> T) -> T {
    use std::sync::{Mutex, OnceLock};
    static SILENT: OnceLock<Mutex<HashMap<String, Silence>>> = OnceLock::new();
    f(&mut SILENT.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner()))
}

// `reset` clears every device, so one test's must not reach the tests beside it.
#[cfg(test)]
fn with<T>(f: impl FnOnce(&mut HashMap<String, Silence>) -> T) -> T {
    thread_local! {
        static SILENT: std::cell::RefCell<HashMap<String, Silence>> = std::cell::RefCell::default();
    }
    SILENT.with_borrow_mut(f)
}

/// What a device is remembered by here. Two of one model share it, and either
/// one's answer counts for both.
pub fn key(reader: &str, vendor_id: u16, product_id: u16) -> String {
    format!("{reader}:{vendor_id:04x}:{product_id:04x}")
}

/// Whether to ask this device now.
pub fn due(key: &str) -> bool {
    with(|all| all.get(key).is_none_or(|silence| silence.due(Instant::now())))
}

/// Whether the device counts as off and this poll is to ask it briefly. Not so
/// after every fifth silent poll: the next one then asks at full effort.
pub fn silent(key: &str) -> bool {
    with(|all| all.get(key).is_some_and(Silence::brief))
}

/// Note the outcome of one poll. A device has several collections, most of
/// which never answer, so readers go through `Poll` to note it only once.
pub fn note(key: &str, answered: bool) {
    with(|all| {
        if answered {
            all.remove(key);
        } else {
            let silence = all.entry(key.to_string()).or_default();
            silence.polls = silence.polls.saturating_add(1);
            silence.asked = Some(Instant::now());
        }
    });
}

/// Ask every device at full effort again: the user wants a fresh look, or
/// something was plugged in or out.
pub fn reset() {
    with(HashMap::clear);
}

/// One pass of a reader over the collections it found. What the devices did is
/// noted when it ends, so the first collection's silence neither counts twice
/// nor keeps the next one from being asked.
pub struct Poll {
    reader: &'static str,
    asked: HashMap<(u16, u16), Asked>,
}

struct Asked {
    /// Decided once, before the first collection.
    due: bool,
    /// `None` while no collection could be opened.
    answered: Option<bool>,
    /// Another thread kept the device for the whole wait.
    busy: bool,
}

impl Poll {
    pub fn new(reader: &'static str) -> Self {
        Self { reader, asked: HashMap::new() }
    }

    fn device(&mut self, vendor_id: u16, product_id: u16) -> &mut Asked {
        let reader = self.reader;
        self.asked
            .entry((vendor_id, product_id))
            .or_insert_with(|| Asked { due: due(&key(reader, vendor_id, product_id)), answered: None, busy: false })
    }

    /// Open one collection of a device, unless another one was busy in this
    /// poll: they share the lease, so it would be the same wait once more.
    pub fn open(
        &mut self,
        vendor_id: u16,
        product_id: u16,
        open: impl FnOnce() -> Result<HidDevice, String>,
    ) -> Option<HidDevice> {
        let device = self.device(vendor_id, product_id);
        if device.busy {
            return None;
        }
        let opened = open();
        device.busy = opened.as_ref().is_err_and(|err| err == hid::BUSY);
        opened.ok()
    }

    /// Open one collection of a device and ask it, unless the device is not
    /// due. `None` is no answer, for whichever reason.
    pub fn ask<T>(
        &mut self,
        vendor_id: u16,
        product_id: u16,
        open: impl FnOnce() -> Result<HidDevice, String>,
        ask: impl FnOnce(HidDevice) -> Option<T>,
    ) -> Option<T> {
        if !self.device(vendor_id, product_id).due {
            return None;
        }
        let answer = ask(self.open(vendor_id, product_id, open)?);
        self.note(vendor_id, product_id, answer.is_some());
        answer
    }

    /// One collection of the device was opened and asked.
    pub fn note(&mut self, vendor_id: u16, product_id: u16, answered: bool) {
        let device = self.device(vendor_id, product_id);
        device.answered = Some(answered || device.answered == Some(true));
    }

    /// Whether a collection of the device has answered in this poll.
    pub fn answered(&mut self, vendor_id: u16, product_id: u16) -> bool {
        self.device(vendor_id, product_id).answered == Some(true)
    }
}

impl Drop for Poll {
    fn drop(&mut self) {
        for ((vendor_id, product_id), device) in &self.asked {
            // A busy device was not asked everywhere, so it is not silent.
            if let Some(answered) = device.answered.filter(|answered| *answered || !device.busy) {
                note(&key(self.reader, *vendor_id, *product_id), answered);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_silent_device_is_asked_less_often_and_an_answer_restores_it() {
        let now = Instant::now();
        let quiet = |polls| Silence { polls, asked: Some(now) };
        assert!(quiet(0).due(now) && quiet(2).due(now), "a missed poll or two changes nothing");
        assert!(!quiet(3).due(now + Duration::from_secs(29)));
        assert!(quiet(3).due(now + Duration::from_secs(30)));
    }

    #[test]
    fn an_answer_or_a_refresh_clears_the_silence() {
        for _ in 0..3 { note("t:1", false); }
        assert!(silent("t:1") && !due("t:1"));
        note("t:1", true);
        assert!(due("t:1"));
        for _ in 0..3 { note("t:2", false); }
        reset();
        assert!(due("t:2"));
    }

    #[test]
    fn every_fifth_silent_poll_is_followed_by_one_at_full_effort() {
        let after = |polls| {
            reset();
            for _ in 0..polls { note("t:1", false); }
            silent("t:1")
        };
        assert_eq!([2, 3, 4, 5, 6, 9, 10, 11].map(after), [false, true, true, false, true, true, false, true]);
        for _ in 0..4 { note("t:1", false); }
        assert!(!silent("t:1") && !due("t:1"), "15 silent polls: full effort, but no sooner");
    }

    /// One poll of a device with three collections, of which `answering` (if
    /// any) answers. Returns how many were opened.
    fn poll_of_three(answering: Option<usize>) -> usize {
        let mut opened = 0;
        let mut poll = Poll::new("t");
        for collection in 0..3 {
            let open = || {
                opened += 1;
                Ok(HidDevice::fake(|_| None).0)
            };
            poll.ask(1, 2, open, |_| (answering == Some(collection)).then_some(()));
        }
        opened
    }

    #[test]
    fn a_poll_counts_once_whatever_the_number_of_collections() {
        let key = key("t", 1, 2);
        for _ in 0..3 {
            assert!(!silent(&key));
            assert_eq!(poll_of_three(None), 3, "silence within a poll does not end it");
        }
        assert!(silent(&key));
        assert_eq!(poll_of_three(None), 0, "not due, so nothing is opened");
        assert!(due(&self::key("t", 1, 3)), "another product is asked as ever");
        reset();
        for _ in 0..4 {
            poll_of_three(Some(0));
        }
        assert!(!silent(&key), "one collection answers, the two after it never do");
    }

    #[test]
    fn a_poll_that_could_not_open_the_device_says_nothing_about_it() {
        let key = key("t", 1, 2);
        let refused = || {
            let mut poll = Poll::new("t");
            poll.ask(1, 2, || Err(crate::devices::hid::BUSY.into()), |_| Some(()));
        };
        for _ in 0..5 { refused(); }
        assert!(!silent(&key), "a busy device is not silent");
        for _ in 0..3 { note(&key, false); }
        refused();
        assert!(silent(&key), "nor has it answered");
    }

    #[test]
    fn a_busy_device_is_waited_for_once_per_poll() {
        use crate::devices::hid::{BUSY, PAUSED};
        // What opening each of three collections comes to, and how many are tried.
        for (opens, tried) in [([Some(BUSY); 3], 1), ([None, Some(BUSY), None], 2), ([Some(PAUSED); 3], 3)] {
            reset();
            for _ in 0..5 {
                let mut opened = 0;
                let mut poll = Poll::new("t");
                for refusal in opens {
                    let open = || {
                        opened += 1;
                        refusal.map_or_else(|| Ok(HidDevice::fake(|_| None).0), |e: &str| Err(e.into()))
                    };
                    poll.ask(1, 2, open, |_| None::<()>);
                }
                assert!(poll.ask(1, 3, || Ok(HidDevice::fake(|_| None).0), |_| Some(())).is_some(), "another product");
                assert_eq!(opened, tried, "{opens:?}");
            }
            assert!(!silent(&key("t", 1, 2)), "not every collection was asked: {opens:?}");
        }
    }
}
