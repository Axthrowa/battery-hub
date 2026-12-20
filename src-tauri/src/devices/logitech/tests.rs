use super::*;
use crate::devices::hid::Sent;

#[test]
fn two_identical_receivers_are_not_guessed_between() {
    let at = |score, path: &str| (score, CString::new(path).unwrap());
    let one = vec![at(40, "a-col01"), at(100, "a-col02")];
    assert_eq!(best_path(one.clone()), Ok(CString::new("a-col02").unwrap()), "siblings score lower");
    let two = [one, vec![at(40, "b-col01"), at(100, "b-col02")]].concat();
    assert_eq!(best_path(two), Err("two identical receivers are connected; unplug one to change settings".into()));
    assert_eq!(best_path(Vec::new()), Err("the mouse is not connected".into()));
}

/// A mouse at 1600 DPI with Adjustable DPI at `dpi_at` and onboard profiles at
/// 7, which takes the return to onboard mode without ever answering it.
fn scripted(dpi_at: u8) -> (HidDevice, Sent) {
    let features = [(0x0001u16, 1), (0x2201, dpi_at), (0x8100, 7)];
    HidDevice::fake(move |frame| {
        let mut reply = frame.to_vec();
        match (frame[2], frame[3] >> 4) {
            (0, 0) => {
                let id = u16::from_be_bytes([frame[4], frame[5]]);
                reply[4] = features.iter().find(|(known, _)| *known == id).map_or(0, |(_, at)| *at);
            }
            (1, 1) => {
                let id = features.iter().find(|(_, at)| *at == frame[4]).map_or(0, |(id, _)| *id);
                reply[4..6].copy_from_slice(&id.to_be_bytes());
            }
            (7, 1) if frame[4] == 1 => return None,
            (at, 1) if at == dpi_at => reply[5..9].copy_from_slice(&[0x03, 0x20, 0x06, 0x40]),
            (at, 2) if at == dpi_at => reply[5..7].copy_from_slice(&[0x06, 0x40]),
            _ => {}
        }
        Some(reply)
    })
}

/// The user chose 800 DPI on the mouse now in the slot, and the settings read
/// back then are due to be read again.
fn choose_800_dpi(dev: &HidDevice, index: u8) -> Slot {
    let key = slot(dev, index);
    let features = features_for(dev, index);
    let config = logitech_config::read_config(dev, index, 0xC54D, &features).unwrap();
    let old = Instant::now() - CONFIG_TTL;
    config_cache().lock().unwrap().insert(key.clone(), (MouseConfig { dpi: Some(800), ..config }, old));
    let change = MouseChange { dpi: Some(800), ..Default::default() };
    wanted().lock().unwrap().insert(key.clone(), Wanted { change, features, last: None });
    key
}

fn remembered_features(key: &Slot) -> Option<Features> {
    feature_cache().lock().unwrap().get(key).map(|(features, _)| features.clone())
}

// The caches are shared by every test, so each of these uses a slot of its own.
// Every fake has the same path: another fake on a slot is another mouse paired there.

#[test]
fn a_moved_index_is_not_even_read() {
    let key = choose_800_dpi(&scripted(9).0, 1);
    let (other, sent) = HidDevice::fake(|frame| {
        let mut reply = frame.to_vec();
        reply[4] = 0;
        Some(reply)
    });
    assert_eq!(mouse_config(&other, 0xC54D, 1), None);
    assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "only root lookups were sent");
    assert!(!config_cache().lock().unwrap().contains_key(&key));
}

#[test]
fn another_mouse_gets_nothing_of_the_one_before_it() {
    for (index, replugged) in [(2, false), (3, true)] {
        let key = choose_800_dpi(&scripted(9).0, index);
        if replugged {
            feature_cache().lock().unwrap().remove(&key);
        }
        let (other, sent) = scripted(10);
        assert_eq!(mouse_config(&other, 0xC54D, index).and_then(|c| c.dpi), Some(1600));
        let sent = sent.lock().unwrap().clone();
        assert!(sent.iter().all(|f| f[2] != 9), "the old index is not used");
        assert!(sent.iter().all(|f| !(f[2] == 10 && f[3] >> 4 == 3)), "800 DPI was chosen on another mouse");
        assert!(!wanted().lock().unwrap().contains_key(&key));
        assert_eq!(remembered_features(&key), Some(logitech_config::features(&other, index)));
    }
}

#[test]
fn the_same_mouse_gets_its_settings_back() {
    for (index, replugged) in [(4, false), (5, true)] {
        let (dev, sent) = scripted(9);
        let key = choose_800_dpi(&dev, index);
        if replugged {
            feature_cache().lock().unwrap().remove(&key);
        }
        mouse_config(&dev, 0xC54D, index);
        assert!(sent.lock().unwrap().iter().any(|f| f[2] == 9 && f[3] >> 4 == 3 && f[4..7] == [0, 0x03, 0x20]));
        assert!(wanted().lock().unwrap().contains_key(&key));
    }
}

#[test]
fn a_silent_mouse_keeps_what_is_known_about_it() {
    let key = choose_800_dpi(&scripted(9).0, 6);
    let known = remembered_features(&key);
    let (asleep, sent) = HidDevice::fake(|_| None);
    assert_eq!(mouse_config(&asleep, 0xC54D, 6).and_then(|c| c.dpi), Some(800), "the last settings stay shown");
    let change = MouseChange { dpi: Some(1600), ..Default::default() };
    assert_eq!(change_settings(&asleep, 0xC54D, 6, &change), Err("the mouse did not answer".into()));
    assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "only root lookups were sent");
    assert_eq!(remembered_features(&key), known);
    assert!(wanted().lock().unwrap().contains_key(&key));
}

#[test]
fn a_release_that_times_out_is_not_undone_by_the_reapply() {
    let (dev, sent) = scripted(9);
    let key = choose_800_dpi(&dev, 7);
    let onboard = MouseChange { onboard: true, ..Default::default() };
    assert!(change_settings(&dev, 0xC54D, 7, &onboard).is_err());
    assert!(sent.lock().unwrap().iter().any(|f| f[2] == 7 && f[3] >> 4 == 1), "the release was sent");
    assert!(!wanted().lock().unwrap().contains_key(&key));
}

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
