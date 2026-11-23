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
            let descriptor = api.open_path(info.path()).ok().and_then(|dev| {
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

pub fn build(snapshot: Option<&DeviceSnapshot>, app_version: &str) -> Value {
    json!({
        "kind": "battery-hub-device-report",
        "format": 1,
        "appVersion": app_version,
        "os": std::env::consts::OS,
        "experimentalDevices": super::experimental(),
        "seen": seen(snapshot),
        "hid": hid_inventory(),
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
    }

    #[test]
    fn path_hints_keep_the_collection_but_not_the_instance() {
        let path = r"\\?\HID#VID_3151&PID_5007&MI_02&Col03#8&2b1c9e0&0&0002#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_hint(path, "col").as_deref(), Some("col03"));
        assert_eq!(path_hint(path, "mi_").as_deref(), Some("mi_02"));
        assert_eq!(path_hint(r"\\?\HID#VID_046D&PID_C54D#7&1", "col"), None);
    }
}
