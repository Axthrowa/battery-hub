use super::*;
use crate::devices::{read_all_with_partial, Brand, DeviceKind, DeviceReading, RANK_VENDOR};
use std::time::Instant;

fn taught_reading(percent: u8, verified: bool) -> DeviceReading {
    DeviceReading::taught(Brand::new("aula"), "Aula F75", "2.4 GHz", percent, verified)
}

fn vendor_reading(percent: u8) -> DeviceReading {
    DeviceReading::ok(Brand::new("aula"), "Aula F75", "2.4 GHz", percent, false)
        .ranked(RANK_VENDOR)
}

fn windows_reading(percent: u8) -> DeviceReading {
    DeviceReading::ok(Brand::new("aula"), "Aula F75", "Bluetooth", percent, false)
}

#[test]
fn completed_batches_keep_reader_precedence_regardless_of_arrival_order() {
    let mut batches = vec![None, None];
    batches[1] = Some(vec![DeviceReading::ok(
        Brand::ajazz(),
        "AJ159 Apex",
        "2.4 GHz",
        80,
        false,
    )]);
    assert_eq!(merge_batches(&batches)[0].percent, Some(80));

    batches[0] = Some(vec![DeviceReading::ok(
        Brand::ajazz(),
        "AJ159 Apex",
        "2.4 GHz",
        70,
        false,
    )]);
    let merged = merge_batches(&batches);
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(70));
}

/// The vendor frame is the hardware answering for itself; a taught byte is
/// a location someone recognised by sight. Order must not depend on which
/// reader happened to finish first.
#[test]
fn vendor_frame_beats_a_taught_byte_either_way_round() {
    let mut merged = Vec::new();
    push_unique(&mut merged, vendor_reading(80));
    push_unique(&mut merged, taught_reading(92, true));
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(80));

    let mut merged = Vec::new();
    push_unique(&mut merged, taught_reading(92, true));
    push_unique(&mut merged, vendor_reading(80));
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(80));
}

/// What the user confirmed still beats a value Windows cached when the
/// device last paired — that is the case teaching exists for.
#[test]
fn a_taught_byte_beats_a_cached_windows_value() {
    let mut merged = Vec::new();
    push_unique(&mut merged, windows_reading(50));
    push_unique(&mut merged, taught_reading(92, true));
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(92));
}

/// Once the evidence says the taught byte never moves, it stops winning.
#[test]
fn an_unverified_byte_loses_to_everything() {
    let mut merged = Vec::new();
    push_unique(&mut merged, taught_reading(92, false));
    push_unique(&mut merged, windows_reading(50));
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(50));
}

/// The case the user hit: a receiver names itself one thing, the person who
/// taught it typed another, so nothing merges by name and both cards stay.
#[test]
fn a_taught_byte_goes_once_its_hardware_answers_even_under_another_name() {
    let mut readings = vec![
        DeviceReading::ok(Brand::new("aula"), "Aula F75", "2.4 GHz", 78, false)
            .ranked(RANK_VENDOR)
            .measured_on(0x3554, 0xFA09),
        DeviceReading::taught(
            Brand::new("aula"),
            "2.4G Wireless Receiver",
            "2.4 GHz",
            92,
            true,
        )
        .measured_on(0x3554, 0xFA09),
    ];
    drop_superseded_taught(&mut readings);
    assert_eq!(readings.len(), 1);
    assert_eq!(readings[0].percent, Some(78));
}

/// Teaching still carries hardware nothing else can read.
#[test]
fn a_taught_byte_stays_when_nothing_answers_for_it() {
    let mut readings = vec![
        DeviceReading::ok(Brand::new("razer"), "Headset", "2.4 GHz", 40, false)
            .ranked(RANK_VENDOR)
            .measured_on(0x1532, 0x0565),
        DeviceReading::taught(Brand::new("aula"), "Keyboard", "2.4 GHz", 92, true)
            .measured_on(0x3554, 0xFA09),
    ];
    drop_superseded_taught(&mut readings);
    assert_eq!(readings.len(), 2);
}

#[test]
fn a_taught_keyboard_survives_a_mouse_answering_on_the_same_receiver() {
    let mut readings = vec![
        DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
            .measured_on(0x046D, 0xC54D)
            .of_kind(DeviceKind::Mouse),
        DeviceReading::taught(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, true)
            .measured_on(0x046D, 0xC54D)
            .of_kind(DeviceKind::Keyboard),
    ];
    drop_superseded_taught(&mut readings);
    assert_eq!(readings.len(), 2);
}

#[test]
fn a_reading_replaces_a_presence_only_entry() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::failed(Brand::new("aula"), "Aula F75", "2.4 GHz", "asleep", true),
    );
    push_unique(&mut merged, vendor_reading(80));
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(80));
}

#[test]
fn named_vendor_reading_merges_a_generic_receiver_by_hardware() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::failed(
            Brand::razer(),
            "2.4G Wireless Receiver",
            "2.4 GHz",
            "battery unavailable",
            true,
        )
        .measured_on(0x1532, 0x0565)
        .with_receiver_presence(),
    );
    push_unique(
        &mut merged,
        DeviceReading::ok(
            Brand::razer(),
            "Razer BlackShark V2 HyperSpeed",
            "2.4 GHz",
            79,
            false,
        )
        .measured_on(0x1532, 0x0565),
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(79));
}

#[test]
fn failed_logitech_probe_merges_its_usb_receiver_presence() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::failed(
            Brand::logitech(),
            "USB Receiver",
            "2.4 GHz",
            "HID++ battery unavailable",
            true,
        )
        .measured_on(0x046D, 0xC54D),
    );
    push_unique(
        &mut merged,
        DeviceReading::failed(
            Brand::logitech(),
            "USB Receiver",
            "Wireless USB",
            "battery unavailable",
            true,
        )
        .measured_on(0x046D, 0xC54D)
        .identified_as("receiver:046d:c54d:container:one", "", "")
        .with_receiver_presence(),
    );
    assert_eq!(merged.len(), 1);
}

#[test]
fn battery_reading_keeps_inventory_identity_and_artwork() {
    let inventory = DeviceReading::failed(
        Brand::new("logitech"),
        "MX Master 3S",
        "Bluetooth LE",
        "battery unavailable",
        true,
    )
    .identified_as("bluetooth:mx-master", "Logitech", "MX Master 3S")
    .with_image(Some("data:image/png;base64,AA==".into()));

    let mut merged = vec![inventory];
    push_unique(
        &mut merged,
        DeviceReading::ok(
            Brand::new("logitech"),
            "MX Master 3S",
            "Bluetooth LE",
            64,
            false,
        ),
    );

    assert_eq!(merged.len(), 1);
    assert!(merged[0].ok);
    assert_eq!(merged[0].device_id, "bluetooth:mx-master");
    assert_eq!(merged[0].manufacturer, "Logitech");
    assert!(merged[0].image.is_some());
}

#[test]
fn model_prefixes_and_generic_names_do_not_merge_different_devices() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::failed(
            Brand::logitech(),
            "MX Master 3",
            "Bluetooth",
            "battery unavailable",
            true,
        )
        .identified_as("bluetooth:first", "Logitech", "MX Master 3"),
    );
    push_unique(
        &mut merged,
        DeviceReading::ok(Brand::logitech(), "MX Master 3S", "Bluetooth", 80, false),
    );
    assert_eq!(merged.len(), 2);

    let mut generic = Vec::new();
    push_unique(
        &mut generic,
        DeviceReading::failed(
            Brand::generic(),
            "Wireless Mouse",
            "Bluetooth",
            "battery unavailable",
            true,
        )
        .identified_as("bluetooth:first", "", "Wireless Mouse"),
    );
    push_unique(
        &mut generic,
        DeviceReading::ok(Brand::generic(), "Wireless Mouse", "Bluetooth", 65, false),
    );
    assert_eq!(generic.len(), 2);
}

#[test]
fn brand_prefixed_and_unprefixed_exact_model_names_merge() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::failed(
            Brand::logitech(),
            "Logitech PRO X2 SUPERSTRIKE",
            "Bluetooth LE",
            "battery unavailable",
            true,
        )
        .identified_as(
            "bluetooth:mouse",
            "Logitech",
            "Logitech PRO X2 SUPERSTRIKE",
        ),
    );
    push_unique(
        &mut merged,
        DeviceReading::ok(
            Brand::logitech(),
            "PRO X2 SUPERSTRIKE",
            "Bluetooth LE",
            77,
            false,
        ),
    );
    assert_eq!(merged.len(), 1);
    assert_eq!(merged[0].percent, Some(77));
}

#[test]
fn two_successful_peripherals_are_not_collapsed_by_receiver_ids() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
            .measured_on(0x046D, 0xC54D),
    );
    push_unique(
        &mut merged,
        DeviceReading::ok(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, false)
            .measured_on(0x046D, 0xC54D),
    );
    assert_eq!(merged.len(), 2);
}

#[test]
fn receiver_platform_id_does_not_collapse_distinct_battery_readings() {
    let mut merged = Vec::new();
    push_unique(
        &mut merged,
        DeviceReading::ok(Brand::logitech(), "Wireless Mouse", "2.4 GHz", 70, false)
            .identified_as("receiver:046d:c54d:abc", "Logitech", "Wireless Mouse")
            .of_kind(DeviceKind::Mouse),
    );
    push_unique(
        &mut merged,
        DeviceReading::ok(Brand::logitech(), "Wireless Keyboard", "2.4 GHz", 80, false)
            .identified_as("receiver:046d:c54d:abc", "Logitech", "Wireless Keyboard")
            .of_kind(DeviceKind::Keyboard),
    );
    assert_eq!(merged.len(), 2);
}

#[test]
fn identical_models_with_distinct_platform_ids_stay_separate() {
    let first = DeviceReading::failed(
        Brand::logitech(),
        "MX Master 3S",
        "Bluetooth LE",
        "battery unavailable",
        true,
    )
    .identified_as("bluetooth:001122334455", "Logitech", "MX Master 3S");
    let second = DeviceReading::failed(
        Brand::logitech(),
        "MX Master 3S",
        "Bluetooth LE",
        "battery unavailable",
        true,
    )
    .identified_as("bluetooth:aabbccddeeff", "Logitech", "MX Master 3S");

    let mut merged = Vec::new();
    push_unique(&mut merged, first);
    push_unique(&mut merged, second);
    assert_eq!(merged.len(), 2);
}

#[test]
fn interim_poll_updates_answered_card_without_hiding_other_cards() {
    let previous = snapshot_from_readings(vec![
        DeviceReading::ok(Brand::razer(), "Razer Headset", "2.4 GHz", 79, false),
        DeviceReading::ok(Brand::ajazz(), "Ajazz Mouse", "2.4 GHz", 85, false),
    ]);
    let partial = snapshot_from_readings(vec![DeviceReading::ok(
        Brand::razer(),
        "Razer Headset",
        "2.4 GHz",
        78,
        false,
    )]);
    let displayed = overlay_previous(partial, Some(&previous));
    assert_eq!(displayed.devices.len(), 2);
    assert_eq!(
        displayed
            .devices
            .iter()
            .find(|device| device.product == "Razer Headset")
            .and_then(|device| device.percent),
        Some(78)
    );
    assert!(displayed
        .devices
        .iter()
        .any(|device| device.product == "Ajazz Mouse"));
}

#[test]
fn failed_interim_probe_does_not_flicker_a_known_percentage() {
    let previous = snapshot_from_readings(vec![DeviceReading::ok(
        Brand::razer(),
        "Razer Headset",
        "2.4 GHz",
        79,
        false,
    )]);
    let partial = snapshot_from_readings(vec![DeviceReading::failed(
        Brand::razer(),
        "Razer Headset",
        "2.4 GHz",
        "no response",
        true,
    )]);
    let displayed = overlay_previous(partial, Some(&previous));
    assert_eq!(displayed.devices[0].percent, Some(79));
}

#[test]
fn an_interim_reading_keeps_the_charge_record_already_on_the_card() {
    let mut previous_device =
        DeviceReading::ok(Brand::razer(), "Razer Headset", "2.4 GHz", 100, false);
    previous_device.full_charged_at_ms = Some(5_000);
    previous_device.battery_runtime_ms = Some(60_000);
    previous_device.consumed_percent = Some(0);
    let previous = snapshot_from_readings(vec![previous_device]);
    let partial = snapshot_from_readings(vec![DeviceReading::ok(
        Brand::razer(),
        "Razer Headset",
        "2.4 GHz",
        100,
        false,
    )]);
    let displayed = overlay_previous(partial, Some(&previous));
    assert_eq!(displayed.devices[0].percent, Some(100));
    assert_eq!(displayed.devices[0].full_charged_at_ms, Some(5_000));
    assert_eq!(displayed.devices[0].battery_runtime_ms, Some(60_000));
    assert_eq!(displayed.devices[0].consumed_percent, Some(0));
}

#[test]
fn a_headset_moving_from_dongle_to_cable_stays_one_interim_card() {
    let headset = |pid: u16, charging: bool| {
        DeviceReading::ok(
            Brand::new("razer"),
            "Razer BlackShark V2 HyperSpeed",
            "2.4 GHz",
            100,
            charging,
        )
        .ranked(RANK_VENDOR)
        .measured_on(0x1532, pid)
        .of_kind(DeviceKind::Headset)
    };
    let previous = snapshot_from_readings(vec![headset(0x0565, false)]);
    let partial = snapshot_from_readings(vec![headset(0x056E, true)]);
    let shown = overlay_previous(partial, Some(&previous));
    assert_eq!(shown.devices.len(), 1);
    assert_eq!(shown.devices[0].product_id, 0x056E);
    assert!(shown.devices[0].charging);
}

#[test]
fn interim_card_keeps_what_its_time_left_estimate_needs() {
    let mut previous = vendor_reading(64);
    previous.history_key = Some("model:aula:auladevice".into());
    previous.hours_per_full = Some(40.0);
    previous.battery_active_ms = Some(3_600_000);
    previous.previous_battery_active_ms = Some(7_200_000);
    previous.drain_points = Some(12);
    previous.drain_ms = Some(9_000_000);
    let shown = overlay_previous(
        snapshot_from_readings(vec![vendor_reading(63)]),
        Some(&snapshot_from_readings(vec![previous])),
    );
    let card = &shown.devices[0];
    assert_eq!(card.percent, Some(63), "the fresh level is shown");
    assert_eq!(card.history_key.as_deref(), Some("model:aula:auladevice"));
    assert_eq!(card.battery_active_ms, Some(3_600_000));
    assert_eq!(card.previous_battery_active_ms, Some(7_200_000));
    assert_eq!((card.drain_points, card.drain_ms), (Some(12), Some(9_000_000)));
}

#[test]
fn aula_name_change_on_one_receiver_stays_one_interim_card() {
    let previous = snapshot_from_readings(vec![DeviceReading::failed(
        Brand::new("aula"),
        "Aula F75",
        "2.4 GHz",
        "asleep",
        true,
    )
    .measured_on(0x258A, 0x010C)
    .identified_as("receiver:258a:010c:container:one", "", "")
    .of_kind(DeviceKind::Keyboard)]);
    let partial = snapshot_from_readings(vec![DeviceReading::failed(
        Brand::new("aula"),
        "Aula",
        "2.4 GHz",
        "asleep",
        true,
    )
    .measured_on(0x258A, 0x010C)
    .identified_as("receiver:258a:010c:container:one", "", "")
    .of_kind(DeviceKind::Keyboard)]);
    let displayed = overlay_previous(partial, Some(&previous));
    assert_eq!(displayed.devices.len(), 1);
    assert_eq!(displayed.devices[0].kind, DeviceKind::Keyboard);
}

#[test]
fn two_aula_receivers_with_the_same_model_keep_separate_cards() {
    let mut merged = Vec::new();
    for id in [
        "receiver:258a:010c:container:one",
        "receiver:258a:010c:container:two",
    ] {
        push_unique(
            &mut merged,
            DeviceReading::failed(Brand::new("aula"), "Aula", "2.4 GHz", "asleep", true)
                .measured_on(0x258A, 0x010C)
                .identified_as(id, "", "")
                .of_kind(DeviceKind::Keyboard),
        );
    }
    assert_eq!(merged.len(), 2);
}

/// The F75 has one id on its cable and another on its receiver.
#[cfg(windows)]
fn is_local_aula(device: &DeviceReading) -> bool {
    [(0x258A, 0x010C), (0x3554, 0xFA09)].contains(&(device.vendor_id, device.product_id))
}

#[cfg(windows)]
#[test]
#[ignore = "requires the local AJ159 receiver and Aula keyboard"]
fn local_ajazz_and_aula_render_as_one_mouse_and_a_keyboard() {
    let started = Instant::now();
    let snapshot = read_all_with_partial(true, |partial| {
        eprintln!(
            "partial snapshot in {:.1}s ({} devices)",
            started.elapsed().as_secs_f32(),
            partial.devices.len()
        );
    });
    eprintln!(
        "complete snapshot in {:.1}s ({} devices)",
        started.elapsed().as_secs_f32(),
        snapshot.devices.len()
    );
    let ajazz: Vec<_> = snapshot
        .devices
        .iter()
        .filter(|device| (device.vendor_id, device.product_id) == (0x3151, 0x5007))
        .collect();
    assert_eq!(ajazz.len(), 1, "AJ159 receiver produced duplicate cards");
    assert_eq!(ajazz[0].kind, DeviceKind::Mouse);

    let aula = snapshot
        .devices
        .iter()
        .find(|device| is_local_aula(device))
        .expect("local Aula keyboard was not found");
    assert_eq!(aula.kind, DeviceKind::Keyboard);
}

#[cfg(windows)]
#[test]
#[ignore = "requires the local wireless receivers"]
fn local_interim_snapshots_keep_one_card_per_receiver() {
    let previous = read_all_with_partial(false, |_| {});
    eprintln!("previous:");
    for device in &previous.devices {
        eprintln!(
            "  {} {:04x}:{:04x} id={} ok={} percent={:?} charging={:?}",
            device.product, device.vendor_id, device.product_id, device.device_id, device.ok, device.percent, device.charging
        );
    }
    read_all_with_partial(true, |partial| {
        let shown = overlay_previous(partial, Some(&previous));
        eprintln!("partial with previous ({} cards):", shown.devices.len());
        for device in &shown.devices {
            eprintln!(
                "  {} {:04x}:{:04x} id={} ok={}",
                device.product,
                device.vendor_id,
                device.product_id,
                device.device_id,
                device.ok
            );
        }
        let ajazz = shown
            .devices
            .iter()
            .filter(|device| (device.vendor_id, device.product_id) == (0x3151, 0x5007))
            .count();
        assert_eq!(ajazz, 1, "AJ159 has duplicate interim cards");
        let aula = shown.devices.iter().filter(|device| is_local_aula(device)).count();
        assert_eq!(aula, 1, "Aula does not have exactly one interim card");
    });
}
