use super::*;
use crate::devices::hid::Sent;

#[test]
fn two_identical_receivers_are_not_guessed_between() {
    let usb = |col: u8, instance: &str| {
        let path = format!(r"\\?\HID#VID_046D&PID_C54D&MI_02&Col0{col}#{instance}&0&000{}#{{guid}}", col - 1);
        (if col == 2 { 100 } else { 40 }, CString::new(path).unwrap())
    };
    let one = vec![usb(1, "8&1a2b3c"), usb(2, "8&1a2b3c")];
    assert_eq!(best_path(one.clone()), Ok(one[1].1.clone()), "siblings score lower");
    let two = [one, vec![usb(1, "8&9f9f9f"), usb(2, "8&9f9f9f")]].concat();
    let refused = Err("two identical receivers are connected; unplug one to change settings".into());
    assert_eq!(best_path(two), refused);
    assert_eq!(best_path(Vec::new()), Err("the mouse is not connected".into()));
    // Over Bluetooth the address in the path differs as well.
    let bluetooth = |address: &str| {
        let path = format!(r"\\?\hid#{{00001812}}_dev_vid&02046d_pid&b034_rev&0007_{address}&col02#9&{address}&0&0001#{{guid}}");
        (30, CString::new(path).unwrap())
    };
    assert_eq!(best_path(vec![bluetooth("aa01"), bluetooth("aa02")]), refused);
}

#[test]
fn equal_collections_of_one_device_are_not_two_receivers() {
    let at = |interface: &str| (20, CString::new(format!(r"\\?\hid#vid_046d&pid_c54d&{interface}&0&0000#{{guid}}")).unwrap());
    let collections = vec![at("mi_02&col03#8&1a2b3c"), at("mi_02&col04#8&1a2b3c")];
    assert_eq!(best_path(collections.clone()), Ok(collections[0].1.clone()), "the one the card is read from");
    let interfaces = vec![at("mi_01#8&1a2b3c"), at("mi_02#8&4d5e6f")];
    assert_eq!(best_path(interfaces.clone()), Ok(interfaces[0].1.clone()));
}

/// A mouse at 1600 DPI and 1000 Hz with Adjustable DPI at `dpi_at`, firmware
/// info at 2, analog buttons at 5, report rate at 8 and onboard profiles at 7,
/// which takes the return to onboard mode without ever answering it.
fn scripted(dpi_at: u8) -> (HidDevice, Sent) {
    scripted_with(dpi_at, 7, |_| false)
}

/// The same mouse with onboard profiles elsewhere (0 for none), leaving the
/// frames `lost` picks unanswered.
fn scripted_with(
    dpi_at: u8,
    onboard_at: u8,
    mut lost: impl FnMut(&[u8]) -> bool + Send + 'static,
) -> (HidDevice, Sent) {
    let answer = answers(dpi_at, onboard_at);
    HidDevice::fake(move |frame| if lost(frame) { None } else { answer(frame) })
}

fn answers(dpi_at: u8, onboard_at: u8) -> impl Fn(&[u8]) -> Option<Vec<u8>> + Send {
    let features =
        [(0x0001u16, 1), (0x0003, 2), (0x1B0C, 5), (0x8060, 8), (0x2201, dpi_at), (0x8100, onboard_at)];
    move |frame| {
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
            (2, 0) => reply[4] = 1,
            (2, 1) => reply[4..12].copy_from_slice(&[0, b'R', b'Q', b'M', 0x68, 0x01, 0, 0x12]),
            (5, 0) => reply[5] = 2,
            (8, 0 | 1) => reply[4] = 1,
            (7, 1) if frame[4] == 1 => return None,
            (at, 1) if at == dpi_at => reply[5..9].copy_from_slice(&[0x03, 0x20, 0x06, 0x40]),
            (at, 2) if at == dpi_at => reply[5..7].copy_from_slice(&[0x06, 0x40]),
            _ => {}
        }
        Some(reply)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Ends {
    Taken,
    /// Taken, but the answer never came.
    Lost,
    Refused,
}

const SET_DPI: (u8, u8) = (9, 3);
const SET_RATE: (u8, u8) = (8, 2);

/// `scripted(9)` at `dpi`, which takes a new one over. `ends` says how each of
/// its SETs ends; after `then_silent` it does not answer at all.
fn holding(mut dpi: u16, ends: &'static [((u8, u8), Ends)], then_silent: bool) -> (HidDevice, Sent) {
    let answer = answers(9, 7);
    let mut silent = false;
    HidDevice::fake(move |frame| {
        let call = (frame[2], frame[3] >> 4);
        if silent {
            return None;
        }
        silent = then_silent && call == SET_RATE;
        let end = ends.iter().find(|(set, _)| *set == call).map_or(Ends::Taken, |(_, end)| *end);
        if end == Ends::Refused {
            return Some(vec![frame[0], frame[1], 0xFF, frame[2], frame[3], 2]);
        }
        if call == SET_DPI {
            dpi = u16::from_be_bytes([frame[5], frame[6]]);
        }
        let mut reply = answer(frame)?;
        if call == (9, 2) {
            reply[5..7].copy_from_slice(&dpi.to_be_bytes());
        }
        (end == Ends::Taken).then_some(reply)
    })
}

/// The user chose 800 DPI on the mouse now in the slot, and the settings read
/// back then are due to be read again.
fn choose_800_dpi(dev: &HidDevice, index: u8) -> Slot {
    let key = slot(dev, index);
    let features = features_for(dev, index);
    let config = logitech_config::read_config(dev, index, 0xC54D, &features).unwrap();
    let old = Instant::now() - CONFIG_TTL;
    config_cache().lock().unwrap().insert(key.clone(), (MouseConfig { dpi: Some(800), ..config }, Some(old)));
    let change = MouseChange { dpi: Some(800), ..Default::default() };
    wanted().lock().unwrap().insert(key.clone(), Wanted { change, features, last: None });
    key
}

fn remembered_features(key: &Slot) -> Option<Features> {
    feature_cache().lock().unwrap().get(key).and_then(|(learned, _)| learned.clone().ok())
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
        assert_eq!(remembered_features(&key), logitech_config::features(&other, index).ok());
    }
}

#[test]
fn a_change_chosen_for_another_mouse_is_refused() {
    let dpi = MouseChange { dpi: Some(800), ..Default::default() };
    let onboard = MouseChange { onboard: true, ..Default::default() };
    for (index, change) in [(8, dpi), (9, onboard)] {
        let key = choose_800_dpi(&scripted(9).0, index);
        let (other, sent) = scripted(10);
        assert_eq!(change_settings(&other, 0xC54D, index, &change), Err(logitech_config::TABLE_CHANGED.into()));
        assert!(sent.lock().unwrap().iter().all(|f| f[2] == 0x00), "only root lookups were sent");
        assert_eq!(last_config(&key), None);
        assert_eq!(mouse_config(&other, 0xC54D, index).and_then(|c| c.dpi), Some(1600), "the next poll learns it");
        assert!(!wanted().lock().unwrap().contains_key(&key));
    }
}

#[test]
fn a_change_chosen_before_a_replug_is_refused_on_another_mouse() {
    let dpi = MouseChange { dpi: Some(800), ..Default::default() };
    let onboard = MouseChange { onboard: true, ..Default::default() };
    for (index, change) in [(14, dpi.clone()), (15, onboard)] {
        let key = choose_800_dpi(&scripted(9).0, index);
        feature_cache().lock().unwrap().remove(&key);
        let (other, sent) = scripted(10);
        assert_eq!(change_settings(&other, 0xC54D, index, &change), Err(logitech_config::TABLE_CHANGED.into()));
        assert_eq!(last_config(&key), None, "the old mouse's settings are not shown any more");
        let setters = [(10, 3), (7, 1)];
        assert!(sent.lock().unwrap().iter().all(|f| !setters.contains(&(f[2], f[3] >> 4))));
        assert!(change_settings(&other, 0xC54D, index, &dpi).is_ok(), "trying again is meant for this mouse");
    }
}

#[test]
fn a_mouse_that_never_answers_an_optional_read_keeps_its_settings() {
    // Firmware info, the analog capabilities, the rate list.
    for (index, silent) in [(16, (2, 0)), (17, (5, 0)), (18, (8, 0))] {
        let key = choose_800_dpi(&scripted(9).0, index);
        feature_cache().lock().unwrap().remove(&key);
        let (dev, sent) = scripted_with(9, 7, move |f| (f[2], f[3] >> 4) == silent);
        let config = mouse_config(&dev, 0xC54D, index).unwrap();
        assert_eq!((config.dpi, config.polling_hz, config.volatile), (Some(1600), Some(1000), true));
        assert!(sent.lock().unwrap().iter().all(|f| (f[2], f[3] >> 4) != (9, 3)), "no re-apply from a partial look");
        assert!(wanted().lock().unwrap().contains_key(&key));

        let dpi = MouseChange { dpi: Some(800), ..Default::default() };
        assert!(change_settings(&dev, 0xC54D, index, &dpi).is_ok());
        assert!(sent.lock().unwrap().iter().any(|f| (f[2], f[3] >> 4) == (9, 3)));
        assert!(wanted().lock().unwrap().contains_key(&key));

        let rate = MouseChange { polling_hz: Some(1000), ..Default::default() };
        let refused = change_settings(&dev, 0xC54D, index, &rate).is_err();
        assert_eq!(refused, silent == (8, 0), "a rate is refused only without the list to check it against");
    }
}

#[test]
fn a_choice_on_an_incomplete_look_is_tied_to_the_full_one() {
    let key = choose_800_dpi(&scripted_with(9, 7, |f| f[2] == 2).0, 19);
    assert!(wanted().lock().unwrap()[&key].features.incomplete);
    feature_cache().lock().unwrap().remove(&key);
    let (dev, _) = scripted(9);
    mouse_config(&dev, 0xC54D, 19);
    assert_eq!(wanted().lock().unwrap()[&key].features, logitech_config::features(&dev, 19).unwrap());
}

#[test]
fn one_lost_reply_while_relearning_costs_nothing_the_user_chose() {
    // The onboard lookup, without which nothing is read, and the DPI list.
    for (index, lost, shown) in [(10, [0x00, 0x00, 0x81], 800), (11, [0x09, 0x01, 0x00], 1600)] {
        let key = choose_800_dpi(&scripted(9).0, index);
        feature_cache().lock().unwrap().remove(&key);
        let mut left = 1;
        let (dev, sent) = scripted_with(9, 7, move |f| {
            let drop = left > 0 && [f[2], f[3] >> 4, f[4]] == lost;
            left -= i32::from(drop);
            drop
        });
        let set_800 = |sent: &Sent| sent.lock().unwrap().iter().any(|f| f[2] == 9 && f[3] >> 4 == 3 && f[5..7] == [0x03, 0x20]);
        assert_eq!(mouse_config(&dev, 0xC54D, index).and_then(|c| c.dpi), Some(shown));
        assert!(wanted().lock().unwrap().contains_key(&key));
        assert!(!set_800(&sent), "not re-applied through half a table");

        sent.lock().unwrap().clear();
        mouse_config(&dev, 0xC54D, index);
        assert!(sent.lock().unwrap().is_empty(), "asked again later, not on every poll");

        feature_cache().lock().unwrap().get_mut(&key).unwrap().1 = Instant::now() - EMPTY_FEATURES_RETRY;
        if let Some((_, at)) = config_cache().lock().unwrap().get_mut(&key) {
            *at = None;
        }
        mouse_config(&dev, 0xC54D, index);
        assert!(set_800(&sent));
        assert!(wanted().lock().unwrap().contains_key(&key));
    }
}

#[test]
fn a_change_does_not_wait_for_the_next_learning() {
    let key = choose_800_dpi(&scripted(9).0, 12);
    feature_cache().lock().unwrap().remove(&key);
    mouse_config(&HidDevice::fake(|_| None).0, 0xC54D, 12);
    let change = MouseChange { dpi: Some(800), ..Default::default() };
    assert!(change_settings(&scripted(9).0, 0xC54D, 12, &change).is_ok());
}

#[test]
fn a_refused_return_to_onboard_forgets_nothing() {
    let (dev, _) = scripted_with(9, 0, |_| false);
    let key = choose_800_dpi(&dev, 13);
    let onboard = MouseChange { onboard: true, ..Default::default() };
    assert_eq!(change_settings(&dev, 0xC54D, 13, &onboard), Err("this mouse has no onboard mode".into()));
    assert!(wanted().lock().unwrap().contains_key(&key));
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
fn a_choice_g_hub_overrides_is_not_brought_back_later() {
    // Due for a re-apply, and re-applied just now.
    for (index, last) in [(20, None), (21, Some(Instant::now()))] {
        let (dev, sent) = scripted(9);
        let key = choose_800_dpi(&dev, index);
        wanted().lock().unwrap().get_mut(&key).unwrap().last = last;
        let shown = write_gate::while_running(&["lghub_agent.exe"], || mouse_config(&dev, 0xC54D, index));
        assert_eq!(shown.and_then(|c| c.dpi), Some(1600), "what G HUB set");
        assert!(!wanted().lock().unwrap().contains_key(&key));

        // G HUB is closed; the next read leaves the mouse as it was set there.
        config_cache().lock().unwrap().get_mut(&key).unwrap().1 = None;
        mouse_config(&dev, 0xC54D, index);
        assert!(sent.lock().unwrap().iter().all(|f| !(f[2] == 9 && f[3] >> 4 == 3)));
    }
}

#[test]
fn a_choice_the_mouse_still_holds_outlives_g_hub() {
    let (dev, _) = scripted(9);
    let key = choose_800_dpi(&dev, 22);
    wanted().lock().unwrap().get_mut(&key).unwrap().change.dpi = Some(1600);
    write_gate::while_running(&["lghub_agent.exe"], || mouse_config(&dev, 0xC54D, 22));
    assert!(wanted().lock().unwrap().contains_key(&key));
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
    mouse_config(&dev, 0xC54D, 7);
    let onboard = MouseChange { onboard: true, ..Default::default() };
    assert!(change_settings(&dev, 0xC54D, 7, &onboard).is_err());
    assert!(sent.lock().unwrap().iter().any(|f| f[2] == 7 && f[3] >> 4 == 1), "the release was sent");
    assert!(!wanted().lock().unwrap().contains_key(&key));
    sent.lock().unwrap().clear();
    mouse_config(&dev, 0xC54D, 7);
    assert!(!sent.lock().unwrap().is_empty(), "the next poll asks what the mouse holds now");
}

/// 800 DPI was chosen before; now 1600 DPI and 1000 Hz are.
#[test]
fn a_change_that_failed_half_way_is_shown_and_not_undone() {
    for (index, ends, then_silent, held, chosen) in [
        (23, &[(SET_RATE, Ends::Refused)][..], false, 1600, (Some(1600), None)),
        (24, &[(SET_RATE, Ends::Lost)], false, 1600, (Some(1600), None)),
        // It may or may not have been taken, so neither is written again.
        (25, &[(SET_DPI, Ends::Lost)], false, 1600, (None, None)),
        (26, &[(SET_DPI, Ends::Refused)], false, 800, (Some(800), None)),
        // Every part was confirmed, only the look at the result was not.
        (27, &[], true, 1600, (Some(1600), Some(1000))),
    ] {
        let (dev, _) = holding(800, ends, then_silent);
        let key = choose_800_dpi(&dev, index);
        assert_eq!(mouse_config(&dev, 0xC54D, index).and_then(|c| c.dpi), Some(800), "read just now");
        let change = MouseChange { dpi: Some(1600), polling_hz: Some(1000), ..Default::default() };
        assert!(change_settings(&dev, 0xC54D, index, &change).is_err(), "{ends:?}");
        let left = wanted().lock().unwrap()[&key].change.clone();
        assert_eq!((left.dpi, left.polling_hz), chosen, "{ends:?}");

        // The mouse as the next poll finds it, with a re-apply due.
        wanted().lock().unwrap().get_mut(&key).unwrap().last = None;
        let (dev, sent) = holding(held, &[], false);
        assert_eq!(mouse_config(&dev, 0xC54D, index).and_then(|c| c.dpi), Some(held), "{ends:?}");
        assert!(sent.lock().unwrap().iter().all(|f| (f[2], f[3] >> 4) != SET_DPI), "{ends:?}");
    }
}

#[test]
fn a_reapply_that_failed_half_way_is_shown() {
    let (dev, _) = holding(1600, &[(SET_RATE, Ends::Refused)], false);
    let key = choose_800_dpi(&dev, 29);
    wanted().lock().unwrap().get_mut(&key).unwrap().change.polling_hz = Some(500);
    mouse_config(&dev, 0xC54D, 29);
    assert_eq!(mouse_config(&dev, 0xC54D, 29).and_then(|c| c.dpi), Some(800));
    let left = wanted().lock().unwrap()[&key].change.clone();
    assert_eq!((left.dpi, left.polling_hz), (Some(800), Some(500)), "still what the user chose");
}

#[test]
fn a_refused_change_is_not_remembered() {
    let (dev, _) = holding(800, &[(SET_DPI, Ends::Refused)], false);
    let change = MouseChange { dpi: Some(1600), ..Default::default() };
    assert!(change_settings(&dev, 0xC54D, 28, &change).is_err());
    assert!(!wanted().lock().unwrap().contains_key(&slot(&dev, 28)));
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

#[test]
fn a_slow_recharge_on_0x1000_is_charging() {
    let charging = |status: u8| {
        let (dev, _) = HidDevice::fake(move |frame| {
            let mut reply = frame.to_vec();
            reply[4..7].copy_from_slice(&[40, 30, status]);
            Some(reply)
        });
        hidpp::read_battery_status(&dev, 1, 6).map(|(_, charging)| charging)
    };
    // 0 on battery, 1 to 4 on the cable (4 slowly), 5 and up a charging fault.
    assert_eq!([0, 1, 2, 3, 4, 5].map(charging), [false, true, true, true, true, false].map(Some));
}

#[test]
fn a_hidpp10_device_on_battery_is_not_charging() {
    let read = |status: u8| {
        let (dev, _) = HidDevice::fake(move |frame| Some(vec![0x10, frame[1], 0x81, 0x0D, 70, 0, status]));
        hidpp::read_hidpp10_battery(&dev, 1)
    };
    assert_eq!(read(0x30), Some((70, false)), "on battery");
    assert_eq!(read(0x50), Some((70, true)), "charging");
    assert_eq!(read(0x90), Some((70, true)), "full on the cable");
}

/// A receiver at `path` with one device in slot 1 that carries a name, a
/// firmware version and 0x1004 but no sensor, and does not answer while `silent`.
fn receiver_with(
    path: &CStr,
    name: &'static str,
    level: u8,
    silent: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> HidDevice {
    const FEATURES: [(u16, u8); 4] = [(0x0001, 1), (0x0003, 2), (0x0005, 3), (0x1004, 6)];
    HidDevice::fake_at(path, move |frame| {
        if silent.load(std::sync::atomic::Ordering::SeqCst) {
            return None;
        }
        let mut reply = frame.to_vec();
        match (frame[2], frame[3] >> 4) {
            (0, 0) => {
                let id = u16::from_be_bytes([frame[4], frame[5]]);
                reply[4] = FEATURES.iter().find(|(known, _)| *known == id).map_or(0, |(_, at)| *at);
            }
            (1, 1) => {
                let id = FEATURES.iter().find(|(_, at)| *at == frame[4]).map_or(0, |(id, _)| *id);
                reply[4..6].copy_from_slice(&id.to_be_bytes());
            }
            (2, 0) => reply[4] = 1,
            // The build tells the two models apart.
            (2, 1) => reply[4..12].copy_from_slice(&[0, b'R', b'Q', b'M', 1, 1, 0, level]),
            (3, 0) => reply[4] = name.len() as u8,
            (3, 1) => reply[4..4 + name.len()].copy_from_slice(name.as_bytes()),
            (6, 1) => reply[4..7].copy_from_slice(&[level, 0, 0]),
            _ => {}
        }
        Some(reply)
    })
    .0
}

fn cards(dev: &HidDevice) -> Vec<(String, Option<u8>)> {
    probe_devices(dev, "USB Receiver", 0x046D, 0xC54D, &[1]).0.into_iter().map(|r| (r.product, r.percent)).collect()
}

#[test]
fn two_receivers_do_not_share_a_slots_level_and_name() {
    let (awake, asleep) = (std::sync::Arc::default(), std::sync::Arc::new(true.into()));
    let a = receiver_with(c"two-receivers-a", "Mouse A", 80, awake);
    assert_eq!(cards(&a), [("Mouse A".to_string(), Some(80))]);
    let b = receiver_with(c"two-receivers-b", "Mouse B", 30, asleep);
    assert_eq!(cards(&b), [], "the mouse on the first receiver is not shown for the silent second");
    let b = receiver_with(c"two-receivers-b", "Mouse B", 30, Default::default());
    assert_eq!(cards(&b), [("Mouse B".to_string(), Some(30))]);
}

#[test]
fn a_sleeping_mouse_keeps_its_name_and_recent_level() {
    let silent = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
    let dev = receiver_with(c"sleeper", "Sleeper", 55, silent.clone());
    assert_eq!(cards(&dev), [("Sleeper".to_string(), Some(55))]);
    silent.store(true, std::sync::atomic::Ordering::SeqCst);
    feature_cache().lock().unwrap().remove(&slot(&dev, 1));
    assert_eq!(cards(&dev), [("Sleeper".to_string(), Some(55))]);
}

#[test]
fn another_model_in_a_slot_does_not_keep_the_old_name() {
    let old = receiver_with(c"slot-replaced", "Old Keys", 60, Default::default());
    assert_eq!(cards(&old), [("Old Keys".to_string(), Some(60))]);
    let new = receiver_with(c"slot-replaced", "New Keys", 90, Default::default());
    // The next look at the features, a minute later or after a replug.
    feature_cache().lock().unwrap().remove(&slot(&new, 1));
    assert_eq!(cards(&new), [("New Keys".to_string(), Some(90))]);
}
