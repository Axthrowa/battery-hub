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

pub(crate) fn same_device(existing: &DeviceReading, incoming: &DeviceReading) -> bool {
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
        // Two sources reading one device ten points apart: one of them is wrong.
        let disagree = matches!(
            (existing.ok, device.ok, existing.percent, device.percent),
            (true, true, Some(a), Some(b)) if a.abs_diff(b) > 10
        );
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
        if disagree && !existing.doubts.contains(&super::plausibility::DOUBT_SOURCES) {
            existing.doubts.push(super::plausibility::DOUBT_SOURCES);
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
        reading.vendor_app = crate::firmware::has_vendor_app(&reading.brand_label);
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
mod tests;
