// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Folding the readers' results into one card per physical device: which
//! readings describe the same device, which of them wins, and what an
//! interim snapshot keeps from the previous one.


use super::{catalog, now_ms, BatteryReading, DeviceKind, DeviceReading, DeviceSnapshot};


pub(super) fn normalize_name(s: &str) -> String {
    s.to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect()
}

fn comparable_names(device: &DeviceReading) -> Vec<String> {
    let brand = normalize_name(&device.brand_label);
    let mut names = Vec::new();
    for value in [&device.product, &device.model] {
        if generic_model(value) {
            continue;
        }
        let normalized = normalize_name(value);
        if normalized.len() < 6 {
            continue;
        }
        names.push(normalized.clone());
        if brand != "device" {
            if let Some(without_brand) = normalized.strip_prefix(&brand) {
                if without_brand.len() >= 6 {
                    names.push(without_brand.to_string());
                }
            }
        }
    }
    names
}

fn same_device(existing: &DeviceReading, incoming: &DeviceReading) -> bool {
    if !existing.device_id.is_empty() && !incoming.device_id.is_empty() {
        // Two endpoints that merely report the same model are still two
        // physical devices. Name matching is only a legacy fallback when one
        // of the readers has no stable platform identity.
        if existing.device_id != incoming.device_id {
            return false;
        }
        // A USB receiver identifies the dongle, not necessarily the
        // peripheral. It may carry independent mouse and keyboard battery
        // reports, or two differently named devices. Do not turn those into
        // a single battery card just because their receiver ID is shared.
        if existing.device_id.starts_with("receiver:") && existing.ok && incoming.ok {
            if existing.kind != DeviceKind::Device
                && incoming.kind != DeviceKind::Device
                && existing.kind != incoming.kind
            {
                return false;
            }
            let existing_names = comparable_names(existing);
            let incoming_names = comparable_names(incoming);
            if !existing_names.is_empty()
                && !incoming_names.is_empty()
                && !existing_names
                    .iter()
                    .any(|name| incoming_names.contains(name))
            {
                return false;
            }
        }
        return true;
    }
    if existing.vendor_id != 0
        && incoming.vendor_id != 0
        && (existing.vendor_id, existing.product_id) != (incoming.vendor_id, incoming.product_id)
    {
        return false;
    }

    // A USB receiver generally reports a generic name while the vendor
    // protocol reports the peripheral's real model.  Collapse only the
    // presence-only half by VID/PID; two successful peripherals behind one
    // receiver must remain two cards.
    if existing.vendor_id != 0
        && existing.vendor_id == incoming.vendor_id
        && existing.product_id == incoming.product_id
        && (existing.receiver_only || incoming.receiver_only)
    {
        return true;
    }

    if existing.brand_label != "Device"
        && incoming.brand_label != "Device"
        && !existing
            .brand_label
            .eq_ignore_ascii_case(&incoming.brand_label)
    {
        return false;
    }
    let incoming_names = comparable_names(incoming);
    comparable_names(existing)
        .iter()
        .any(|name| incoming_names.contains(name))
}

pub(crate) fn generic_model(model: &str) -> bool {
    let model = model.trim().to_ascii_lowercase();
    model.is_empty()
        || model == "device"
        || model == "bluetooth device"
        || model == "wireless device"
        || model == "wireless mouse"
        || model == "wireless keyboard"
        || model == "bluetooth mouse"
        || model == "bluetooth keyboard"
        || model == "hid battery device"
        || model == "usb gaming mouse"
        || model.contains("wireless receiver")
        || model.contains("usb receiver")
        || model.contains("2.4g receiver")
}

fn enrich_identity(target: &mut DeviceReading, source: &DeviceReading) {
    if target.device_id.is_empty() && !source.device_id.is_empty() {
        target.device_id = source.device_id.clone();
    }
    if (target.manufacturer.trim().is_empty() || target.manufacturer == "Device")
        && !source.manufacturer.trim().is_empty()
    {
        target.manufacturer = source.manufacturer.clone();
    }
    if generic_model(&target.model) && !generic_model(&source.model) {
        target.model = source.model.clone();
    }
    if target.image.is_none() {
        target.image = source.image.clone();
    }
    if target.kind == DeviceKind::Device && source.kind != DeviceKind::Device {
        target.kind = source.kind;
    }
    if target.vendor_id == 0 && source.vendor_id != 0 {
        target.vendor_id = source.vendor_id;
        target.product_id = source.product_id;
    }
    if target.brand_label == "Device" && source.brand_label != "Device" {
        target.brand = source.brand.clone();
        target.brand_label = source.brand_label.clone();
    }
    // Shown on the card; a reading that did not ask for them must not make
    // the firmware line and the DPI button blink out until the next one does.
    if target.firmware.is_none() {
        target.firmware.clone_from(&source.firmware);
    }
    if target.mouse_config.is_none() {
        target.mouse_config.clone_from(&source.mouse_config);
    }
}

/// A fresh reading is built without charge history. Keep the last record on
/// the card until the completed poll writes the new one, or the statistics
/// vanish for every reader that answers early.
fn carry_charge_record(target: &mut DeviceReading, source: &DeviceReading) {
    // The keys and estimates the history attached, so an interim card keeps
    // its battery graph and its warning level between full polls.
    if target.history_key.is_none() {
        target.history_key.clone_from(&source.history_key);
        target.low_threshold = source.low_threshold;
        target.hours_per_full = source.hours_per_full;
        target.health_percent = source.health_percent;
        // What the time-left estimate is worked out from. Without these an
        // interim card lost its estimate on every poll and got it back when
        // the poll finished, and the card changed height each time.
        target.battery_active_ms = source.battery_active_ms;
        target.previous_battery_active_ms = source.previous_battery_active_ms;
        target.drain_points = source.drain_points;
        target.drain_ms = source.drain_ms;
    }
    if target.full_charged_at_ms.is_some() || source.full_charged_at_ms.is_none() {
        return;
    }
    target.full_charged_at_ms = source.full_charged_at_ms;
    target.battery_runtime_ms = source.battery_runtime_ms;
    target.previous_battery_runtime_ms = source.previous_battery_runtime_ms;
    target.consumed_percent = source.consumed_percent;
    target.previous_consumed_percent = source.previous_consumed_percent;
    target.battery_runtime_complete = source.battery_runtime_complete;
}

fn push_unique(out: &mut Vec<DeviceReading>, device: DeviceReading) {
    if !device.ok && !device.present {
        return;
    }
    if let Some(existing) = out.iter_mut().find(|d| same_device(d, &device)) {
        // Prefer a successful SOC reading over presence-only / weaker sources.
        let replace = match (existing.ok, device.ok) {
            (false, true) => true,
            (true, true) if existing.unverified != device.unverified => {
                // A byte the evidence has turned against loses to anything that
                // actually asked the hardware.
                !device.unverified
            }
            (true, true) if existing.rank != device.rank => device.rank > existing.rank,
            (true, true) => {
                // Same kind of source: prefer a dedicated radio over Bluetooth.
                let ex_spec = is_specialized_transport(&existing.transport);
                let new_spec = is_specialized_transport(&device.transport);
                new_spec && !ex_spec
            }
            _ => false,
        };
        if replace {
            let mut replacement = device;
            enrich_identity(&mut replacement, existing);
            *existing = replacement;
        } else {
            enrich_identity(existing, &device);
        }
        return;
    }
    out.push(device);
}

/// A taught byte is a stand-in for a reader that did not exist yet. Once one
/// does and it answers for the same hardware, drop the stand-in.
///
/// USB ids identify a receiver, which may carry multiple peripherals. A
/// generic receiver placeholder can be dropped once a real reading answers,
/// but a separately identified mouse must not erase a taught keyboard.
fn drop_superseded_taught(readings: &mut Vec<DeviceReading>) {
    let answered: Vec<DeviceReading> = readings
        .iter()
        .filter(|d| d.ok && !d.taught && d.vendor_id != 0)
        .cloned()
        .collect();
    readings.retain(|d| {
        !(d.taught
            && d.vendor_id != 0
            && answered.iter().any(|measured| {
                if (measured.vendor_id, measured.product_id) != (d.vendor_id, d.product_id) {
                    return false;
                }
                if measured.kind != DeviceKind::Device
                    && d.kind != DeviceKind::Device
                    && measured.kind != d.kind
                {
                    return false;
                }
                let measured_names = comparable_names(measured);
                let taught_names = comparable_names(d);
                measured_names.is_empty()
                    || taught_names.is_empty()
                    || measured_names
                        .iter()
                        .any(|name| taught_names.contains(name))
            }))
    });
}

fn is_specialized_transport(t: &str) -> bool {
    let t = t.to_ascii_lowercase();
    t.contains("2.4") || t.contains("hid++") || (t.contains("usb") && !t.contains("bluetooth"))
}

pub(super) fn merge_batches(batches: &[Option<Vec<DeviceReading>>]) -> Vec<DeviceReading> {
    let mut merged = Vec::new();
    for batch in batches.iter().flatten() {
        for reading in batch {
            push_unique(&mut merged, reading.clone());
        }
    }
    merged
}

/// A mouse charging on its cable enumerates under its own wired PID and
/// answers there, while its dongle is still listed by the USB inventory as an
/// empty "USB Receiver". That placeholder says nothing the live card does not.
fn drop_answered_receiver_placeholders(readings: &mut Vec<DeviceReading>) {
    let answered: Vec<u16> = readings
        .iter()
        .filter(|d| d.ok && d.vendor_id != 0)
        .map(|d| d.vendor_id)
        .collect();
    readings.retain(|d| {
        let placeholder = !d.ok && {
            let name = d.product.to_ascii_lowercase();
            name.contains("receiver") || name.contains("dongle")
        };
        !(placeholder && answered.contains(&d.vendor_id))
    });
}

pub(super) fn snapshot_from_readings(mut merged: Vec<DeviceReading>) -> DeviceSnapshot {
    drop_superseded_taught(&mut merged);
    drop_answered_receiver_placeholders(&mut merged);

    for reading in &mut merged {
        catalog::enrich(reading);
        reading.trust = super::trust::of(reading);
    }

    // Stable-ish order: OK first, then by brand label.
    merged.sort_by(|a, b| {
        b.ok.cmp(&a.ok)
            .then_with(|| a.brand_label.cmp(&b.brand_label))
            .then_with(|| a.product.cmp(&b.product))
    });

    // `online` is retained for compatibility, but the UI now renders
    // `devices`. Do not serialize every thumbnail twice in one snapshot.
    let online: Vec<DeviceReading> = merged
        .iter()
        .filter(|d| d.ok)
        .cloned()
        .map(|mut device| {
            device.image = None;
            device
        })
        .collect();
    let primary = online
        .first()
        .or_else(|| merged.first())
        .map(BatteryReading::from)
        .unwrap_or_else(|| BatteryReading {
            ok: false,
            percent: None,
            charging: false,
            transport: String::new(),
            product: "Battery Hub".into(),
            error: Some("No devices".into()),
            dongle_present: false,
            updated_at_ms: now_ms(),
        });

    DeviceSnapshot {
        devices: merged,
        online,
        updated_at_ms: now_ms(),
        primary,
    }
}

/// Keep cards from the last complete poll visible while reader batches arrive.
/// A failed interim probe must not erase a previously measured percentage;
/// the final snapshot is published separately and may remove disconnected
/// devices once all readers have answered.
/// A headset or mouse put on its cable while the dongle stays in re-enumerates
/// under the wired PID of the same vendor. The card left from the dongle poll
/// is the same device, not a second one to keep on screen.
fn moved_to_another_link(fresh: &DeviceReading, old: &DeviceReading) -> bool {
    if !fresh.ok
        || fresh.vendor_id == 0
        || fresh.vendor_id != old.vendor_id
        || fresh.product_id == old.product_id
    {
        return false;
    }
    if fresh.kind != DeviceKind::Device && old.kind != DeviceKind::Device && fresh.kind != old.kind {
        return false;
    }
    let old_names = comparable_names(old);
    comparable_names(fresh)
        .iter()
        .any(|name| old_names.contains(name))
}

pub fn overlay_previous(
    partial: DeviceSnapshot,
    previous: Option<&DeviceSnapshot>,
) -> DeviceSnapshot {
    let Some(previous) = previous else {
        return partial;
    };
    let mut readings = partial.devices;
    for old in &previous.devices {
        if let Some(fresh) = readings.iter_mut().find(|fresh| moved_to_another_link(fresh, old)) {
            enrich_identity(fresh, old);
            carry_charge_record(fresh, old);
            continue;
        }
        if let Some(fresh) = readings.iter_mut().find(|fresh| same_device(fresh, old)) {
            if !fresh.ok && old.ok {
                let mut retained = old.clone();
                enrich_identity(&mut retained, fresh);
                *fresh = retained;
            } else {
                enrich_identity(fresh, old);
                carry_charge_record(fresh, old);
            }
        } else {
            readings.push(old.clone());
        }
    }
    snapshot_from_readings(readings)
}

#[cfg(test)]
mod tests {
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
            .find(|device| (device.vendor_id, device.product_id) == (0x258A, 0x010C))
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
                "  {} {:04x}:{:04x} id={} ok={}",
                device.product, device.vendor_id, device.product_id, device.device_id, device.ok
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
            let aula = shown
                .devices
                .iter()
                .filter(|device| (device.vendor_id, device.product_id) == (0x258A, 0x010C))
                .count();
            assert_eq!(aula, 1, "Aula has duplicate interim cards");
        });
    }
}
