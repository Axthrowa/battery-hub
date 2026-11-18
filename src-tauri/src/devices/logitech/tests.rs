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
