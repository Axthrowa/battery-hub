// Copyright (c) 2026 AxthrowA. All rights reserved.
//! A device report the user can send so support for their hardware can be
//! added from facts rather than guesses.
//!
//! Everything here is read-only: HID enumeration and each collection's report
//! descriptor (what reports the device accepts and sends), plus what Battery
//! Hub itself made of the devices. Nothing is sent to any device. Serial
//! numbers, device paths and Windows device IDs (which can carry a Bluetooth
//! address) are left out, as are pictures; addresses anywhere else are masked.
//! The name of a paired Bluetooth device is often a person's ("Ada's
//! AirPods"), and so is the one typed for a taught device, so those names are
//! only in it when the user asks for them.

use super::{hid, DeviceReading, DeviceSnapshot};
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

/// Whether the device's name is the one it is paired under.
fn is_bluetooth(device: &DeviceReading) -> bool {
    [&device.transport, &device.device_id].iter().any(|text| text.to_ascii_lowercase().contains("bluetooth"))
}

/// What Battery Hub reported for each device, minus anything identifying.
/// `taught` are the names the user gave to taught devices.
fn seen(snapshot: Option<&DeviceSnapshot>, names: bool, taught: &[String]) -> Vec<Value> {
    let Some(snapshot) = snapshot else {
        return Vec::new();
    };
    snapshot
        .devices
        .iter()
        .filter_map(|device| {
            let mut value = serde_json::to_value(device).ok()?;
            if let Some(map) = value.as_object_mut() {
                for key in ["deviceId", "image", "catalogImage", "catalogLogo", "movedFrom"] {
                    map.remove(key);
                }
                let key = device.history_key.as_deref().map(crate::public_id::public_key_of);
                // The other kinds of key are spelled from the device's name.
                let typed = device.taught
                    || taught.iter().any(|name| [&device.product, &device.model].iter().any(|text| text.eq_ignore_ascii_case(name)));
                let nameless = !names && (typed || is_bluetooth(device));
                if nameless {
                    map.remove("product");
                    map.remove("model");
                    // The brand of an unknown maker is the first word of the name.
                    if !device.brand.is_known() {
                        for key in ["brand", "brandLabel", "manufacturer"] {
                            map.remove(key);
                        }
                    }
                }
                map.insert("historyKey".into(), json!(key.filter(|key| !nameless || key.starts_with("id:"))));
            }
            Some(value)
        })
        .collect()
}

/// Take out of a finished report what must not be in it: every address, and
/// without `names` the names Bluetooth devices are paired under.
fn leave_out(report: &mut Value, names: bool) {
    if !names {
        if let Some(map) = report.as_object_mut() {
            map.remove("bluetooth");
        }
        remove_name(report, "hid", "product", |entry| entry.get("bus").is_some_and(|bus| bus == "Bluetooth"));
        // Windows names a headset's output after the headset, and an output
        // does not say whether it is a Bluetooth one.
        remove_name(report, "audioOutputs", "name", |_| true);
    }
    mask_all(report);
}

fn remove_name(report: &mut Value, list: &str, key: &str, when: impl Fn(&Value) -> bool) {
    for entry in report.get_mut(list).and_then(Value::as_array_mut).into_iter().flatten().filter(|entry| when(entry)) {
        if let Some(map) = entry.as_object_mut() {
            map.remove(key);
        }
    }
}

/// `public_id::mask_addresses` on every text in the report: a device without a name of
/// its own is listed by Windows as "Bluetooth" and its address.
fn mask_all(value: &mut Value) {
    match value {
        Value::String(text) => *text = crate::public_id::mask_addresses(text),
        Value::Array(list) => list.iter_mut().for_each(mask_all),
        // The key is a public one already, and its hash is longer than an address.
        Value::Object(map) => map.iter_mut().filter(|(key, _)| *key != "historyKey").for_each(|(_, value)| mask_all(value)),
        _ => {}
    }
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
                    "hardwareId": d.hardware_id,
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

/// The report. `names`: with the names of paired Bluetooth devices.
pub fn build(snapshot: Option<&DeviceSnapshot>, app_version: &str, names: bool) -> Value {
    let taught: Vec<String> = super::learned::all().into_iter().map(|device| device.name).collect();
    let mut report = json!({
        "kind": "battery-hub-device-report",
        "format": 1,
        "appVersion": app_version,
        "os": std::env::consts::OS,
        "experimentalDevices": super::experimental(),
        "seen": seen(snapshot, names, &taught),
        "hid": hid_inventory(),
        "bluetooth": bluetooth(),
        "audioOutputs": audio_outputs(),
        "vendorApps": vendor_apps(),
        "hidTrace": hid::trace(),
    });
    leave_out(&mut report, names);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices::Brand;

    /// `cargo test report_live -- --ignored --nocapture` — read-only.
    #[test]
    #[ignore]
    fn report_live() {
        let report = build(None, "test", true);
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
        let report = build(None, "test", true);
        println!("bluetooth: {}", report["bluetooth"]);
        println!("audio: {}  vendor apps: {}", report["audioOutputs"], report["vendorApps"]);
        let trace = report["hidTrace"].as_array().unwrap();
        println!("{} traced frames", trace.len());
        for entry in trace.iter().take(6) {
            println!("  {entry}");
        }
        println!("{} bytes", serde_json::to_string(&report).unwrap().len());
    }

    /// A report as `build` puts it together, without asking the hardware.
    fn report(names: bool) -> Value {
        let paired = |id: &str, transport: &str, key: Option<&str>| DeviceReading {
            history_key: key.map(String::from),
            ..DeviceReading::ok(Brand::generic(), "Pad Pro", transport, 80, false).identified_as(id, "", "Pad Pro")
        };
        let usb = DeviceReading {
            history_key: Some("model:logitech:prox2".into()),
            ..DeviceReading::ok(Brand::logitech(), "PRO X2", "2.4 GHz", 70, false)
        };
        let devices = vec![
            paired("bluetooth:001122334455", "Bluetooth", Some("id:bluetooth:001122334455:Device")),
            paired("BluetoothLE#BluetoothLE00:11:22:33:44:55-aa:bb:cc:dd:ee:ff", "Bluetooth LE", Some("model:device:padpro")),
            paired("bluetooth:001122334455", "USB", None),
            DeviceReading { product: "Bluetooth 00:11:22:33:44:55".into(), ..usb.clone() },
            usb.clone(),
            // An unknown maker: the brand is the first word of the name.
            DeviceReading {
                moved_from: Some(crate::history::CardKeys { identity: "Ada Ada's Buds".into(), history_key: "model:ada:adasbuds".into() }),
                ..DeviceReading::ok(Brand::classify("", "Ada's Buds"), "Ada's Buds", "Bluetooth", 60, false)
                    .identified_as("bluetooth:0a0b0c0d0e0f", "Ada", "Ada's Buds")
            },
            DeviceReading::taught(Brand::classify("", "Ada's Desk"), "Ada's Desk", "2.4 GHz", 50, true),
            // The typed name on a reading another source won.
            DeviceReading { model: "ada's keys".into(), history_key: Some("model:logitech:adaskeys".into()), ..usb },
        ];
        let primary = (&devices[0]).into();
        let snapshot = DeviceSnapshot { devices, online: vec![], updated_at_ms: 5, primary };
        let mut report = json!({
            "seen": seen(Some(&snapshot), names, &["Ada's Keys".into()]),
            "hid": [
                { "bus": "Bluetooth", "product": "Pad Pro", "usagePage": "0001" },
                { "bus": "Usb", "product": "PRO X2 Receiver" },
            ],
            "bluetooth": [{ "name": "Pad Pro", "hardwareId": "BTHLE\\Dev_001122334455" }],
            "audioOutputs": [{ "name": "Headphones (Pad Pro Stereo)", "default": true }],
        });
        leave_out(&mut report, names);
        report
    }

    #[test]
    fn the_report_carries_no_address() {
        for names in [false, true] {
            let text = report(names).to_string();
            assert!(!crate::public_id::tests::has_address(&text), "{text}");
            let digits = crate::public_id::tests::squeezed(&text);
            assert!(!digits.contains("001122334455") && !digits.contains("aabbccddeeff"), "{text}");
        }
    }

    #[test]
    fn paired_names_are_left_out_unless_asked_for() {
        let without = report(false);
        let text = without.to_string();
        assert!(!text.contains("Pad Pro") && !text.contains("padpro"), "{text}");
        assert!(without.get("bluetooth").is_none());
        assert_eq!(without["audioOutputs"], json!([{ "default": true }]));
        assert_eq!(without["hid"][0]["usagePage"], "0001", "the rest of the entry stays");
        assert!(text.contains("PRO X2 Receiver") && text.contains("model:logitech:prox2"), "a USB name is the maker's");
        assert_eq!(without["seen"][0]["percent"], 80);
        assert!(!text.to_lowercase().contains("ada"), "{text}");
        assert_eq!(without["seen"][7]["brandLabel"], "Logitech", "a brand from the list stays");

        let with = report(true);
        assert_eq!(with["bluetooth"][0]["name"], "Pad Pro");
        assert_eq!(with["seen"][0]["model"], "Pad Pro");
        assert_eq!(with["seen"][5]["brandLabel"], "Ada");
        assert_eq!(with["audioOutputs"][0]["name"], "Headphones (Pad Pro Stereo)");
    }

    #[test]
    fn the_history_key_goes_out_as_the_public_id() {
        for names in [false, true] {
            let key = report(names)["seen"][0]["historyKey"].clone();
            assert_eq!(key, crate::public_id::public_key_of("id:bluetooth:001122334455:Device"));
        }
    }

    #[test]
    fn path_hints_keep_the_collection_but_not_the_instance() {
        let path = r"\\?\HID#VID_3151&PID_5007&MI_02&Col03#8&2b1c9e0&0&0002#{4d1e55b2-f16f-11cf-88cb-001111000030}";
        assert_eq!(path_hint(path, "col").as_deref(), Some("col03"));
        assert_eq!(path_hint(path, "mi_").as_deref(), Some("mi_02"));
        assert_eq!(path_hint(r"\\?\HID#VID_046D&PID_C54D#7&1", "col"), None);
    }
}
