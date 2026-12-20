//! HID++ transport: writing a request, reading its answer, and the battery
//! features (UnifiedBattery 0x1004, BatteryStatus 0x1000, HID++ 1.0).

use super::*;

pub(in crate::devices) fn drain(dev: &HidDevice) {
    let mut buf = [0u8; 64];
    for _ in 0..24 {
        match dev.read_timeout(&mut buf, 5) {
            Ok(0) | Err(_) => break,
            Ok(_) => {}
        }
    }
}

pub(in crate::devices) fn write_msg(dev: &HidDevice, data: &[u8]) -> bool {
    matches!(dev.write(data), Ok(sent) if sent > 0)
}

/// Third byte of a HID++ 2.0 call: the function in the high nibble, the
/// software id in the low one. The reply echoes it whole, which is what
/// separates an answer from a notification the device sent unprompted.
pub(super) fn call_byte(function: u8) -> u8 {
    (function << 4) | SW_ID
}

pub(super) fn read_matching(
    dev: &HidDevice,
    report_id: u8,
    device_index: u8,
    feature_index: u8,
    fn_id: u8,
    timeout_ms: u64,
) -> Option<Vec<u8>> {
    read_answer_as(dev, report_id, device_index, feature_index, (fn_id << 4) | SW_ID, timeout_ms).ok().flatten()
}

/// Whether an error frame says the device does not know the call or what it was
/// asked for: invalid sub-ID, address, value or parameter in HID++ 1.0; invalid
/// argument, out of range, invalid feature or function, unsupported in 2.0.
/// The other codes are trouble (busy, a hardware fault, a receiver answering
/// for a device that is off the link) and say nothing about what it has.
fn is_refusal(marker: u8, code: Option<&u8>) -> bool {
    matches!((marker, code), (0x8F, Some(0x01..=0x03 | 0x0B)) | (0xFF, Some(0x02 | 0x03 | 0x06 | 0x07 | 0x09)))
}

/// Wait for the reply to one call, identified by its whole third byte
/// (function and software id), skipping anything else on the pipe. `Ok(None)`
/// is the device refusing the call; `Err` is no answer at all.
pub(in crate::devices) fn read_answer_as(
    dev: &HidDevice,
    report_id: u8,
    device_index: u8,
    feature_index: u8,
    call: u8,
    timeout_ms: u64,
) -> Result<Option<Vec<u8>>, ()> {
    let deadline = Instant::now() + Duration::from_millis(timeout_ms);
    let mut buf = [0u8; 64];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            return Err(());
        }
        let wait = (remaining.as_millis() as i32).clamp(1, 200);
        let Ok(n) = dev.read_timeout(&mut buf, wait) else {
            continue;
        };
        if n == 0 {
            continue;
        }
        let Some(msg) = buf.get(..n) else {
            continue;
        };
        let (id, body) = match msg {
            [first, rest @ ..] if *first == report_id => (*first, rest),
            [first, ..] if matches!(report_id, LONG_ID | SHORT_ID) && *first != 0x00 => (report_id, msg),
            [_, second, rest @ ..] if *second == report_id => (*second, rest),
            _ => continue,
        };
        let [at, function_at, call_at, ..] = *body else {
            continue;
        };
        if id != report_id {
            continue;
        }
        // HID++ error frame: [device, marker, feature index, call byte, code],
        // where the marker is 0x8F in HID++ 1.0 and 0xFF in 2.0.
        // Only an error about this call ends the wait; one about somebody
        // else's (another program on the same receiver) is not our answer.
        if matches!(function_at, 0x8F | 0xFF) {
            if at == device_index && call_at == feature_index && body.get(3) == Some(&call) {
                return if is_refusal(function_at, body.get(4)) { Ok(None) } else { Err(()) };
            }
            continue;
        }
        if at != device_index || function_at != feature_index {
            continue;
        }
        // A reply echoes the software id it was asked with; a notification the
        // device sends on its own carries none. Matching on the function nibble
        // alone lets those through, and their payload lands in the same places
        // a battery answer would — which is how a mouse sitting at 100% came
        // back as 15% for a few polls after the real answer timed out.
        if call_at != call {
            continue;
        }
        return Ok(Some(body.to_vec()));
    }
}

pub(super) fn get_feature_index(dev: &HidDevice, device_index: u8, feature_id: u16) -> Option<u8> {
    lookup_feature(dev, device_index, feature_id).ok().flatten()
}

/// `Ok(None)` is the device saying it lacks the feature; `Err` is no answer at
/// all, which says nothing about what the device carries.
pub(super) fn lookup_feature(dev: &HidDevice, device_index: u8, feature_id: u16) -> Result<Option<u8>, ()> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = 0x00;
    msg[3] = call_byte(0x00);
    msg[4] = (feature_id >> 8) as u8;
    msg[5] = (feature_id & 0xFF) as u8;

    drain(dev);
    if !write_msg(dev, &msg) {
        return Err(());
    }
    let body = read_matching(dev, LONG_ID, device_index, 0x00, 0x00, 600).ok_or(())?;
    let index = *body.get(3).ok_or(())?;
    // Root is index 0 — a real feature must map elsewhere.
    Ok((index != 0).then_some(index))
}

/// State of charge from UnifiedBattery on a device addressed directly (a
/// headset's own dongle answers as device index 0xFF), for `logitech_headset`.
pub(in crate::devices) fn unified_battery_direct(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    let index = get_feature_index(dev, device_index, FEAT_UNIFIED_BATTERY)?;
    read_unified_battery(dev, device_index, index)
}

/// 0x1004 UnifiedBattery.get_battery_info (function 1).
pub(super) fn read_unified_battery(dev: &HidDevice, device_index: u8, feat_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = feat_index;
    msg[3] = call_byte(0x01);

    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching(dev, LONG_ID, device_index, feat_index, 0x01, 700)?;
    let percent = *body.get(3)?;
    if percent == 0 || percent > 100 {
        return None;
    }
    let status = body.get(5).copied().unwrap_or(0);
    // 1=charging, 2=charging nearly full, 3=charge complete (common mapping)
    let charging = matches!(status, 1..=3);
    Some((percent, charging))
}

/// 0x1000 Battery Level Status. Level 0 is "unknown" and 1..=100 is the
/// percent; the band mapping that used to live here read both wrongly.
pub(super) fn read_battery_status(dev: &HidDevice, device_index: u8, feat_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; LONG_LEN];
    msg[0] = LONG_ID;
    msg[1] = device_index;
    msg[2] = feat_index;
    msg[3] = call_byte(0x00);

    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let body = read_matching(dev, LONG_ID, device_index, feat_index, 0x00, 600)?;
    let discharge = *body.get(3)?;
    if !(1..=100).contains(&discharge) {
        return None;
    }
    let status = body.get(5).copied().unwrap_or(0);
    Some((discharge, matches!(status, 1..=3)))
}

/// HID++ 1.0 GetRegister(0x0D) — only accept real replies, never error frames.
pub(super) fn read_hidpp10_battery(dev: &HidDevice, device_index: u8) -> Option<(u8, bool)> {
    let mut msg = [0u8; SHORT_LEN];
    msg[0] = SHORT_ID;
    msg[1] = device_index;
    msg[2] = 0x81;
    msg[3] = 0x0D;
    drain(dev);
    if !write_msg(dev, &msg) {
        return None;
    }
    let deadline = Instant::now() + Duration::from_millis(400);
    let mut buf = [0u8; 64];
    while Instant::now() < deadline {
        let Ok(n) = dev.read_timeout(&mut buf, 80) else {
            continue;
        };
        if n < 5 {
            continue;
        }
        let Some(read) = buf.get(..n) else {
            continue;
        };
        let body = match read {
            [SHORT_ID | LONG_ID, rest @ ..] => rest,
            _ => read,
        };
        let [at, kind, register, level, ..] = *body else {
            continue;
        };
        if at != device_index && at != 0xFF {
            continue;
        }
        // Error: [di, 0x8F, ...] — do NOT treat 0x0D address echo as percent.
        if kind == 0x8F {
            return None;
        }
        // Expected: [di, 0x81, 0x0D, discharge, next, status]
        if kind != 0x81 || register != 0x0D {
            continue;
        }
        if (1..=100).contains(&level) {
            let status = body.get(5).copied().unwrap_or(0);
            let charging = status != 0;
            return Some((level, charging));
        }
    }
    None
}
