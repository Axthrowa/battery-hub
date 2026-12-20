use super::{looks_like_a_name, probe_plan, ProbeMemory};
use std::time::{Duration, Instant};

#[test]
fn known_slot_is_probed_without_waiting_for_empty_receiver_slots() {
    let now = Instant::now();
    let memory = ProbeMemory {
        indices: vec![1],
        last_full: now,
    };
    assert_eq!(probe_plan(Some(&memory), now, &[1, 2, 3]), (vec![1], false));
}

#[test]
fn full_sweep_eventually_discovers_newly_paired_slots() {
    let now = Instant::now();
    let memory = ProbeMemory {
        indices: vec![1],
        last_full: now - Duration::from_secs(21),
    };
    assert_eq!(
        probe_plan(Some(&memory), now, &[1, 2, 3]),
        (vec![1, 2, 3], true)
    );
}

#[test]
fn empty_receiver_slot_is_retried_after_short_pause() {
    let now = Instant::now();
    let memory = ProbeMemory {
        indices: vec![],
        last_full: now,
    };
    assert_eq!(probe_plan(Some(&memory), now, &[1, 2]), (vec![], false));
    assert_eq!(
        probe_plan(Some(&memory), now + Duration::from_secs(10), &[1, 2]),
        (vec![1, 2], true)
    );
}

#[test]
fn a_real_model_name_passes() {
    assert!(looks_like_a_name("PRO X2 SUPERSTRIKE"));
    assert!(looks_like_a_name("MX Master 3S"));
}

/// What a sleeping mouse's receiver actually returned: one byte, repeated.
#[test]
fn a_filled_buffer_is_not_a_name() {
    assert!(!looks_like_a_name("wwwwwwww"));
    assert!(!looks_like_a_name("\u{7f}\u{7f}\u{7f}\u{7f}"));
    assert!(!looks_like_a_name("        ".trim()));
}

#[test]
fn nothing_and_near_nothing_are_refused() {
    assert!(!looks_like_a_name(""));
    assert!(!looks_like_a_name("K"));
    assert!(
        !looks_like_a_name("ab"),
        "two characters is not a product name"
    );
}

// The reply echoes index, feature and call byte, then level, next level, status.
#[test]
fn an_unknown_0x1000_level_is_not_five_percent() {
    use super::hidpp;
    use crate::devices::hid::HidDevice;
    let answer = |level: u8| HidDevice::fake(move |f| {
        let mut r = vec![0u8; 20];
        r[..4].copy_from_slice(&f[..4]);
        r[4] = level;
        Some(r)
    }).0;
    assert_eq!(hidpp::read_battery_status(&answer(0), 1, 6), None, "0 means the mouse does not know");
    assert_eq!(hidpp::read_battery_status(&answer(3), 1, 6), Some((3, false)), "3 is 3 %, not a band");
    assert_eq!(hidpp::read_battery_status(&answer(101), 1, 6), None);
}
