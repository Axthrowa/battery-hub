use super::*;

/// Against real hardware, and it writes: nudges DPI and report rate,
/// checks each by reading back, then restores them.
/// `cargo test logitech_live_write -- --ignored --nocapture --test-threads=1`
#[test]
#[ignore]
fn logitech_live_write() {
    let (pid, index) = (0xC54D, 1);
    // An empty change is refused after the read, so nothing is written.
    assert!(apply(pid, index, &MouseChange::default()).is_err());
    let current = hid::with_api(|api| {
        let path = api
            .device_list()
            .filter(|d| d.vendor_id() == LOGITECH_VID && d.product_id() == pid)
            .filter(|d| is_hidpp_interface(d.usage_page(), d.usage()))
            .max_by_key(|d| device_score(d))
            .map(|d| d.path().to_owned())
            .unwrap();
        let dev = crate::devices::hid::HidDevice::from(api.open_path(&path).unwrap());
        let features = logitech_config::features(&dev, index).unwrap();
        logitech_config::read_config(&dev, index, pid, &features)
    })
    .unwrap()
    .expect("mouse asleep?");
    println!("before: dpi {:?} rate {:?}", current.dpi, current.polling_hz);
    let dpi = current.dpi.unwrap();
    let other_dpi = if dpi == 1650 { 1600 } else { 1650 };
    let rate = current.polling_hz.unwrap();
    let other_rate = if rate == 1000 { 500 } else { 1000 };

    let changed = apply(
        pid,
        index,
        &MouseChange { dpi: Some(other_dpi), polling_hz: Some(other_rate), ..Default::default() },
    );
    println!("changed: {changed:?}");
    let restored = apply(pid, index, &MouseChange { dpi: Some(dpi), polling_hz: Some(rate), ..Default::default() });
    println!("restored: {restored:?}");
    // Leave nothing behind for the re-apply logic of a later run.
    wanted().lock().unwrap().clear();
    let changed = changed.unwrap();
    assert_eq!((changed.dpi, changed.polling_hz), (Some(other_dpi), Some(other_rate)));
    let restored = restored.unwrap();
    assert_eq!((restored.dpi, restored.polling_hz), (Some(dpi), Some(rate)));

    // HITS on the left button: one actuation step and the haptics level.
    if let Some(left) = current.buttons.first().cloned() {
        println!("left before: {left:?}");
        let act = if left.actuation < left.max_actuation { left.actuation + 1 } else { left.actuation - 1 };
        let hap = if left.haptics > 0 { 0 } else { 1 };
        let set = |actuation, haptics| MouseChange {
            button: Some(AnalogChange { index: 0, actuation: Some(actuation), rapid_trigger: None, haptics: Some(haptics) }),
            ..Default::default()
        };
        let changed = apply(pid, index, &set(act, hap));
        println!("left changed: {:?}", changed.as_ref().map(|c| c.buttons.first().cloned()));
        let restored = apply(pid, index, &set(left.actuation, left.haptics));
        println!("left restored: {:?}", restored.as_ref().map(|c| c.buttons.first().cloned()));
        let changed = changed.unwrap().buttons[0].clone();
        assert_eq!((changed.actuation, changed.haptics), (act, hap));
        assert_eq!(changed.rapid_trigger, left.rapid_trigger, "rapid trigger untouched");
        assert_eq!(restored.unwrap().buttons[0], left);
    }
}
