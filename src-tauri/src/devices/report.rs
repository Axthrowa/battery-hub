// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A device report the user can send so support for their hardware can be
//! added from facts rather than guesses.
//!
//! Everything here is read-only: HID enumeration and each collection's report
//! descriptor (what reports the device accepts and sends), plus what Battery
//! Hub itself made of the devices. Nothing is sent to any device. Serial
//! numbers, device paths and Windows device IDs (which can carry a Bluetooth
//! address) are left out, as are pictures.

use super::{hid, DeviceSnapshot};
use serde_json::{json, Value};

/// Descriptors longer than this are cut; real ones are a few hundred bytes.
const MAX_DESCRIPTOR: usize = 4096;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(" ")
}

/// `col02` / `mi_01` from a Windows HID path, which say which collection of
/// which interface this is, without the instance part that identifies it.
fn path_hint(path: &str, key: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    let at = lower.find(key)?;
    let tail: String = lower[at + key.len()..].chars().take_while(|c| c.is_ascii_hexdigit()).collect();
    (!tail.is_empty()).then(|| format!("{key}{tail}"))
}

fn hid_inventory() -> Vec<Value> {
    hid::with_api(|api| {
        let mut out: Vec<Value> = Vec::new();
        for info in api.device_list() {
            let path = info.path().to_string_lossy().to_string();
            // This open goes past `hid::open`, so it asks about the pause itself.
            let opened = if hid::is_paused(info.path()) { None } else { api.open_path(info.path()).ok() };
            let descriptor = opened.and_then(|dev| {
                let mut buf = vec![0u8; MAX_DESCRIPTOR];
                dev.get_report_descriptor(&mut buf).ok().map(|n| hex(buf.get(..n).unwrap_or(buf.as_slice())))
            });
            let entry = json!({
                "vendorId": format!("{:04x}", info.vendor_id()),
                "productId": format!("{:04x}", info.product_id()),
                "release": format!("{:04x}", info.release_number()),
                "usagePage": format!("{:04x}", info.usage_page()),
                "usage": format!("{:04x}", info.usage()),
                "interface": info.interface_number(),
                "collection": path_hint(&path, "col"),
                "interfaceHint": path_hint(&path, "mi_"),
                "bus": format!("{:?}", info.bus_type()),
                "manufacturer": info.manufacturer_string(),
                "product": info.product_string(),
                "reportDescriptor": descriptor,
            });
            if !out.contains(&entry) {
                out.push(entry);
            }
        }
        out
    })
    .unwrap_or_default()
}

/// What Battery Hub reported for each device, minus anything identifying.
fn seen(snapshot: Option<&DeviceSnapshot>) -> Vec<Value> {
    let Some(snapshot) = snapshot else {
        return Vec::new();
    };
    snapshot
        .devices
        .iter()
        .filter_map(|device| {
            let mut value = serde_json::to_value(device).ok()?;
            if let Some(map) = value.as_object_mut() {
                for key in ["deviceId", "image", "catalogImage", "catalogLogo"] {
                    map.remove(key);
                }
            }
            Some(value)
        })
        .collect()
}

/// Bluetooth addresses sit in hardware IDs as 12 hex digits
/// (`BTHLE\Dev_a1b2c3d4e5f6`) and must not leave the PC. A UUID's last
/// group is also 12 digits but follows a dash, and is kept: it names the
/// service, not the device.
fn mask_addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut run = String::new();
    let mut after_dash = false;
    let flush = |run: &mut String, after_dash: bool, out: &mut String| {
        out.push_str(if run.len() == 12 && !after_dash { "…" } else { run });
        run.clear();
    };
    for c in text.chars() {
        if c.is_ascii_hexdigit() {
            run.push(c);
            continue;
        }
        flush(&mut run, after_dash, &mut out);
        after_dash = c == '-';
        out.push(c);
    }
    flush(&mut run, after_dash, &mut out);
    out
}

/// Every Bluetooth device Windows lists, with the battery it reports there.
fn bluetooth() -> Vec<Value> {
    #[cfg(windows)]
    {
        super::soundcore::bluetooth_devices()
            .unwrap_or_default()
            .into_iter()
            .map(|d| {
                json!({
                    "name": d.name,
                    "enumerator": d.enumerator,
                    "hardwareId": mask_addresses(&d.hardware_id),
                    "battery": d.battery,
                })
            })
            .collect()
    }
    #[cfg(not(windows))]
    Vec::new()
}

fn audio_outputs() -> Vec<Value> {
    crate::audio::outputs()
        .unwrap_or_default()
        .into_iter()
        .map(|o| json!({ "name": o.name, "default": o.default }))
        .collect()
}

/// Makers' companion apps that talk to the same hardware; one running beside
/// Battery Hub explains a device that answers late or not at all.
const VENDOR_APPS: [&str; 14] = [
    "lghub", "logi", "razer", "synapse", "steelseries", "icue", "corsair", "ngenuity", "hyperx", "armoury",
    "soundcore", "ajazz", "aula", "wooting",
];

fn vendor_apps() -> Vec<String> {
    let mut names: Vec<String> = process_names()
        .into_iter()
        .filter(|name| {
            let lower = name.to_ascii_lowercase();
            VENDOR_APPS.iter().any(|v| lower.contains(v))
        })
        .collect();
    names.sort_unstable();
    names.dedup();
    names
}

#[cfg(windows)]
pub(super) fn process_names() -> Vec<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    let mut names = Vec::new();
    // SAFETY: the snapshot handle is checked and closed once; `entry.dwSize` is set as the API requires; `szExeFile` is read only up to its NUL.
    unsafe {
        let Ok(snapshot) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return names;
        };
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
            names.push(String::from_utf16_lossy(entry.szExeFile.get(..len).unwrap_or(&entry.szExeFile)));
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
    }
    names
}

#[cfg(not(windows))]
pub(super) fn process_names() -> Vec<String> {
    Vec::new()
}

pub fn build(snapshot: Option<&DeviceSnapshot>, app_version: &str) -> Value {
    json!({
        "kind": "battery-hub-device-report",
        "format": 1,
        "appVersion": app_version,
        "os": std::env::consts::OS,
        "experimentalDevices": super::experimental(),
        "seen": seen(snapshot),
        "hid": hid_inventory(),
        "bluetooth": bluetooth(),
        "audioOutputs": audio_outputs(),
        "vendorApps": vendor_apps(),
        "hidTrace": hid::trace(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `cargo test report_live -- --ignored --nocapture` — read-only.
    #[test]
    #[ignore]
    fn report_live() {
        let report = build(None, "test");
        let hid = report["hid"].as_array().unwrap();
        let with_descriptor = hid.iter().filter(|e| e["reportDescriptor"].is_string()).count();
        println!("{} HID collections, {with_descriptor} with a report descriptor", hid.len());
        for entry in hid.iter().filter(|e| e["vendorId"] == "3151" || e["vendorId"] == "046d").take(4) {
            let d = entry["reportDescriptor"].as_str().unwrap_or("");
            println!("{} {} page {} usage {} {:?}: {}…", entry["vendorId"], entry["productId"], entry["usagePage"], entry["usage"], entry["product"], &d[..d.len().min(48)]);
        }
        let text = serde_json::to_string(&report).unwrap();
        assert!(!text.to_ascii_lowercase().contains("serial"), "no serial numbers");

        // The same battery reads a poll makes, so the trace has frames in it.
        let _ = (super::super::logitech::read_all(), super::super::ajazz::read_all());
        let report = build(None, "test");
        println!("bluetooth: {}", report["bluetooth"]);
        println!("audio: {}  vendor apps: {}", report["audioOutputs"], report["vendorApps"]);
        let trace = report["hidTrace"].as_array().unwrap();
        println!("{} traced frames", trace.len());
        for entry in trace.iter().take(6) {
            println!("  {entry}");
        }
        println!("{} bytes", serde_json::to_string(&report).unwrap().len());
    }

    #[test]
    fn addresses_are_masked_but_service_uuids_kept() {
        assert_eq!(mask_addresses("BTHLE\\Dev_a1b2c3d4e5f6"), "BTHLE\\Dev_…");
        let uuid = "BTHENUM\\{0000110b-0000-1000-8000-00805f9b34fb}_VID&0001005d";
        assert_eq!(mask_addresses(uuid), uuid);
    }

    #[test]
    fn path_hints_keep_the_collection_but_not_the_instance() {
        let path = r"\\?\HID#VID_3151&PID_5007&MI_02&Col03#8&2b1c9e0&0&0002#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_hint(path, "col").as_deref(), Some("col03"));
        assert_eq!(path_hint(path, "mi_").as_deref(), Some("mi_02"));
        assert_eq!(path_hint(r"\\?\HID#VID_046D&PID_C54D#7&1", "col"), None);
    }
}
