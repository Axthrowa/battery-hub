// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Windows SetupAPI — any Bluetooth / AEP device that exposes a battery property.

use super::{Brand, DeviceReading};

#[cfg(windows)]
mod win {
    use super::{Brand, DeviceReading};
    use crate::devices::wireless_inventory::bluetooth_id_in_path;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStringExt;
    use std::ptr;

    type Handle = *mut std::ffi::c_void;
    type DevInfo = Handle;

    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
    const INVALID_HANDLE_VALUE: isize = -1;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;
    const SPDRP_DEVICEDESC: u32 = 0x0000_0000;
    const SPDRP_MFG: u32 = 0x0000_000B;

    const DEVPROP_TYPE_BYTE: u32 = 0x0000_0003;
    const DEVPROP_TYPE_UINT32: u32 = 0x0000_0007;
    const DEVPROP_TYPE_BOOLEAN: u32 = 0x0000_0011;
    const DEVPROP_TYPE_BYTE_MASK: u32 = 0x0000_0FFF;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct SpDevinfoData {
        cb_size: u32,
        class_guid: Guid,
        dev_inst: u32,
        reserved: usize,
    }

    #[repr(C)]
    struct Devpropkey {
        fmtid: Guid,
        pid: u32,
    }

    const DEVPKEY_BLUETOOTH_BATTERY: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0x104E_A319,
            data2: 0x6EE2,
            data3: 0x4701,
            data4: [0xBD, 0x47, 0x8D, 0xDB, 0xF4, 0x25, 0xBB, 0xE5],
        },
        pid: 2,
    };

    const DEVPKEY_AEP_BATTERY: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0xA92F_26CA,
            data2: 0x7735,
            data3: 0x4E1A,
            data4: [0x89, 0x70, 0x8B, 0x44, 0xF7, 0xE4, 0xF6, 0xC5],
        },
        pid: 2,
    };

    /// Documented Windows property: System.Devices.BatteryLife /
    /// PKEY_Devices_BatteryLife (a percentage byte).
    const DEVPKEY_DEVICES_BATTERY_LIFE: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0x49CD_1F76,
            data2: 0x5626,
            data3: 0x4B17,
            data4: [0xA4, 0xE8, 0x18, 0xB4, 0xAA, 0x1A, 0x22, 0x13],
        },
        pid: 10,
    };

    /// `DEVPKEY_Device_IsConnected`.
    const DEVPKEY_IS_CONNECTED: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0x83DA_6326,
            data2: 0x97A6,
            data3: 0x4088,
            data4: [0x94, 0x53, 0xA1, 0x92, 0x3F, 0x57, 0x3B, 0x29],
        },
        pid: 15,
    };

    #[link(name = "setupapi")]
    unsafe extern "system" {
        fn SetupDiGetClassDevsW(
            class_guid: *const Guid,
            enumerator: *const u16,
            hwnd: Handle,
            flags: u32,
        ) -> DevInfo;
        fn SetupDiEnumDeviceInfo(set: DevInfo, index: u32, data: *mut SpDevinfoData) -> i32;
        fn SetupDiGetDeviceRegistryPropertyW(
            set: DevInfo,
            data: *const SpDevinfoData,
            property: u32,
            reg_type: *mut u32,
            buffer: *mut u8,
            buffer_size: u32,
            required: *mut u32,
        ) -> i32;
        fn SetupDiGetDeviceInstanceIdW(
            set: DevInfo,
            data: *const SpDevinfoData,
            buffer: *mut u16,
            buffer_size: u32,
            required: *mut u32,
        ) -> i32;
        fn SetupDiGetDevicePropertyW(
            set: DevInfo,
            data: *const SpDevinfoData,
            property_key: *const Devpropkey,
            property_type: *mut u32,
            buffer: *mut u8,
            buffer_size: u32,
            required: *mut u32,
            flags: u32,
        ) -> i32;
        fn SetupDiDestroyDeviceInfoList(set: DevInfo) -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetLastError() -> u32;
    }

    struct DeviceSet(DevInfo);
    impl Drop for DeviceSet {
        fn drop(&mut self) {
            if !self.0.is_null() && self.0 as isize != INVALID_HANDLE_VALUE {
                // SAFETY: `self.0` is the set this guard owns, destroyed once in Drop.
                unsafe {
                    SetupDiDestroyDeviceInfoList(self.0);
                }
            }
        }
    }

    fn read_reg_string(set: DevInfo, data: &SpDevinfoData, prop: u32) -> Option<String> {
        // SAFETY: `set`/`data` are valid; the size is asked first and the buffer allocated with it.
        unsafe {
            let mut needed = 0u32;
            let mut reg_type = 0u32;
            SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                prop,
                &mut reg_type,
                ptr::null_mut(),
                0,
                &mut needed,
            );
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            if SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                prop,
                &mut reg_type,
                buf.as_mut_ptr(),
                needed,
                &mut needed,
            ) == 0
            {
                return None;
            }
            let wide: &[u16] = std::slice::from_raw_parts(
                buf.as_ptr() as *const u16,
                (buf.len() / 2).saturating_sub(1),
            );
            let s = OsString::from_wide(wide)
                .to_string_lossy()
                .trim()
                .to_string();
            if s.is_empty() {
                None
            } else {
                Some(s)
            }
        }
    }

    fn read_instance_id(set: DevInfo, data: &SpDevinfoData) -> Option<String> {
        // SAFETY: `set`/`data` are valid; `wide` has the `needed` units the first call reported.
        unsafe {
            let mut needed = 0u32;
            SetupDiGetDeviceInstanceIdW(set, data, ptr::null_mut(), 0, &mut needed);
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER || needed == 0 || needed > 4096 {
                return None;
            }
            let mut wide = vec![0u16; needed as usize];
            if SetupDiGetDeviceInstanceIdW(set, data, wide.as_mut_ptr(), needed, &mut needed) == 0 {
                return None;
            }
            let end = wide.iter().position(|&c| c == 0).unwrap_or(wide.len());
            Some(
                OsString::from_wide(wide.get(..end).unwrap_or(wide.as_slice()))
                    .to_string_lossy()
                    .into_owned(),
            )
        }
    }

    /// The first part of a device instance id names the bus that found it.
    pub(super) fn enumerator_of(instance_id: &str) -> String {
        instance_id.split('\\').next().unwrap_or_default().to_ascii_lowercase()
    }

    pub(super) fn usb_ids(instance_id: &str) -> Option<(u16, u16)> {
        let lower = instance_id.to_ascii_lowercase();
        let vid = lower.split("vid_").nth(1)?.get(..4)?;
        let pid = lower.split("pid_").nth(1)?.get(..4)?;
        Some((
            u16::from_str_radix(vid, 16).ok()?,
            u16::from_str_radix(pid, 16).ok()?,
        ))
    }

    fn system_battery(name: &str, enumerator: &str) -> bool {
        let name = name.to_ascii_lowercase();
        matches!(enumerator, "acpi" | "root" | "pci")
            || name.contains("acpi")
            || name.contains("primary battery")
            || name.contains("system battery")
            || name.contains("ups battery")
    }

    fn read_battery_prop(set: DevInfo, data: &SpDevinfoData, key: &Devpropkey) -> Option<u8> {
        // SAFETY: `set`/`data` are valid; the size is asked first and the buffer allocated with it.
        unsafe {
            let mut prop_type = 0u32;
            let mut needed = 0u32;
            SetupDiGetDevicePropertyW(
                set,
                data,
                key,
                &mut prop_type,
                ptr::null_mut(),
                0,
                &mut needed,
                0,
            );
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            if SetupDiGetDevicePropertyW(
                set,
                data,
                key,
                &mut prop_type,
                buf.as_mut_ptr(),
                needed,
                &mut needed,
                0,
            ) == 0
            {
                return None;
            }
            let kind = prop_type & DEVPROP_TYPE_BYTE_MASK;
            let value = if kind == DEVPROP_TYPE_BYTE {
                buf.first().copied().map(u32::from)
            } else if kind == DEVPROP_TYPE_UINT32 && buf.len() >= 4 {
                buf.first_chunk::<4>().map(|bytes| u32::from_le_bytes(*bytes))
            } else {
                buf.first().copied().map(u32::from)
            }?;
            if value <= 100 {
                Some(value as u8)
            } else {
                None
            }
        }
    }

    fn skip_name(name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        n.is_empty()
            || n.contains("enumerator")
            || n.contains("adapter")
            || n.contains("rfcomm")
            || n.contains("avrcp transport")
            || n.contains("microsoft bluetooth")
            || n.contains("tp-link bluetooth")
            || n.contains("generic bluetooth")
            || n.contains("radio")
    }

    fn read_connected(set: DevInfo, data: &SpDevinfoData) -> Option<bool> {
        let mut prop_type = 0u32;
        let mut value = 0u8;
        // SAFETY: `set`/`data` are valid; `value` is a 1-byte buffer passed with size 1.
        let ok = unsafe {
            SetupDiGetDevicePropertyW(
                set,
                data,
                &DEVPKEY_IS_CONNECTED,
                &mut prop_type,
                &mut value,
                1,
                ptr::null_mut(),
                0,
            )
        };
        (ok != 0 && prop_type & DEVPROP_TYPE_BYTE_MASK == DEVPROP_TYPE_BOOLEAN).then_some(value != 0)
    }

    /// The id of a classic Bluetooth device, if this is its own entry
    /// (`BTHENUM\DEV_<address>`). Only that one says whether the device is
    /// connected: its service entries say "no" at all times.
    pub(super) fn device_entry(instance_id: &str) -> Option<String> {
        bluetooth_id_in_path(instance_id).filter(|_| enumerator_of(instance_id) == "bthenum")
    }

    /// The same id from a service entry, `BTHENUM\{service}...&<address>_C00000000`.
    fn service_entry(instance_id: &str) -> Option<String> {
        let id = instance_id.to_ascii_lowercase();
        let (_, address) = id.strip_prefix(r"bthenum\{")?.strip_suffix("_c00000000")?.rsplit_once('&')?;
        (address.len() == 12 && address.bytes().all(|b| b.is_ascii_hexdigit())).then(|| format!("bluetooth:{address}"))
    }

    /// Whether the level on this entry is from before the device was switched
    /// off: Windows keeps the entry and the level. `connected` is what the
    /// devices' own entries say. Classic Bluetooth only: a Bluetooth LE mouse is
    /// not connected while it sleeps, and would lose its card.
    pub(super) fn holds_an_old_level(instance_id: &str, connected: &HashMap<String, bool>) -> bool {
        device_entry(instance_id)
            .or_else(|| service_entry(instance_id))
            .is_some_and(|device| connected.get(&device) == Some(&false))
    }

    /// Every Bluetooth-class device that exposes a Windows battery percentage.
    pub fn read_all() -> Vec<DeviceReading> {
        let mut found: Vec<(String, DeviceReading)> = Vec::new();
        let mut connected: HashMap<String, bool> = HashMap::new();
        // SAFETY: each set is checked before use and owned by a guard that destroys it; every buffer is passed with its real length.
        unsafe {
            // The battery property is often attached to an AEP/System child
            // rather than to the Bluetooth-class node itself.  Restricting
            // this set to GUID_DEVCLASS_BLUETOOTH therefore misses devices
            // that Windows Settings can show correctly.
            let set = SetupDiGetClassDevsW(
                ptr::null(),
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT | DIGCF_ALLCLASSES,
            );
            if set.is_null() || set as isize == INVALID_HANDLE_VALUE {
                return Vec::new();
            }
            let set = DeviceSet(set);
            let mut index = 0u32;
            loop {
                let mut data: SpDevinfoData = zeroed();
                data.cb_size = size_of::<SpDevinfoData>() as u32;
                if SetupDiEnumDeviceInfo(set.0, index, &mut data) == 0 {
                    break;
                }
                index += 1;

                // Every question about a device goes to another process, and a
                // PC has hundreds of them; its id is at hand, so that sorts
                // out most, and only one with a level is asked for its name.
                let instance_id = read_instance_id(set.0, &data).unwrap_or_default();
                let enumerator = enumerator_of(&instance_id);
                // A device's own entry may have no level, so this comes first.
                if let Some(device) = device_entry(&instance_id) {
                    if let Some(on) = read_connected(set.0, &data) {
                        // A device paired on two adapters is on if either says so.
                        *connected.entry(device).or_default() |= on;
                    }
                }
                let bluetooth_id = bluetooth_id_in_path(&instance_id);
                let btish = enumerator.contains("bth")
                    || enumerator.contains("bluetooth")
                    || enumerator.contains("aep")
                    || bluetooth_id.is_some();
                let usbish = enumerator == "usb"
                    || enumerator == "hid"
                    || instance_id.to_ascii_lowercase().contains("vid_");
                if !btish && !usbish {
                    continue;
                }

                let pct = read_battery_prop(set.0, &data, &DEVPKEY_DEVICES_BATTERY_LIFE)
                    .or_else(|| read_battery_prop(set.0, &data, &DEVPKEY_BLUETOOTH_BATTERY))
                    .or_else(|| read_battery_prop(set.0, &data, &DEVPKEY_AEP_BATTERY));
                let Some(percent) = pct else {
                    continue;
                };
                let name = read_reg_string(set.0, &data, SPDRP_FRIENDLYNAME)
                    .or_else(|| read_reg_string(set.0, &data, SPDRP_DEVICEDESC))
                    .unwrap_or_default();
                if skip_name(&name) || system_battery(&name, &enumerator) {
                    continue;
                }
                let manufacturer = read_reg_string(set.0, &data, SPDRP_MFG).unwrap_or_default();
                // On Bluetooth this is the driver's provider: Microsoft for
                // every hands-free headset Windows drives itself.
                let manufacturer = if btish {
                    crate::devices::brand::bluetooth_maker(manufacturer, &name)
                } else {
                    manufacturer
                };
                let (vid, pid) = usb_ids(&instance_id).unwrap_or((0, 0));
                let brand = Brand::identify(vid, &manufacturer, &name);
                let kind = crate::devices::DeviceKind::from_name(&name);
                let reading = DeviceReading::ok(
                    brand,
                    name.clone(),
                    if btish { "Bluetooth" } else { "USB HID" },
                    percent,
                    false,
                )
                .identified_as(bluetooth_id.unwrap_or_default(), manufacturer, name.clone())
                .measured_on(vid, pid)
                .of_kind(kind);
                found.push((instance_id, reading));
            }
        }
        found.retain(|(instance_id, _)| !holds_an_old_level(instance_id, &connected));
        found.into_iter().map(|(_, reading)| reading).collect()
    }
}

/// The card id of this PC's own battery; see `crate::poll::name_system_battery`.
pub const SYSTEM_BATTERY_ID: &str = "windows-system-battery";

/// What `GetSystemPowerStatus` says, as a card: a laptop's battery, or a UPS
/// Windows counts as one. A desktop with neither (flag 128) or an unknown
/// level (255) gets none. The level is the one the taskbar shows.
fn system_reading(battery_flag: u8, percent: u8) -> Option<DeviceReading> {
    const NO_BATTERY: u8 = 128;
    const UNKNOWN: u8 = 255;
    const CHARGING: u8 = 8;
    if battery_flag == UNKNOWN || battery_flag & NO_BATTERY != 0 || percent > 100 {
        return None;
    }
    // The name is set in the user's language before the card is shown.
    Some(
        DeviceReading::ok(Brand::new("windows"), "", "System", percent, battery_flag & CHARGING != 0)
            .identified_as(SYSTEM_BATTERY_ID, "Windows", ""),
    )
}

#[cfg(windows)]
fn system_battery() -> Option<DeviceReading> {
    #[repr(C)]
    struct SystemPowerStatus {
        ac_line_status: u8,
        battery_flag: u8,
        battery_life_percent: u8,
        system_status_flag: u8,
        battery_life_time: u32,
        battery_full_life_time: u32,
    }
    #[link(name = "kernel32")]
    extern "system" {
        fn GetSystemPowerStatus(status: *mut SystemPowerStatus) -> i32;
    }
    let mut status = SystemPowerStatus {
        ac_line_status: 0,
        battery_flag: 255,
        battery_life_percent: 255,
        system_status_flag: 0,
        battery_life_time: 0,
        battery_full_life_time: 0,
    };
    // SAFETY: `status` is a live, correctly laid-out SYSTEM_POWER_STATUS.
    if unsafe { GetSystemPowerStatus(&mut status) } == 0 {
        return None;
    }
    system_reading(status.battery_flag, status.battery_life_percent)
}

#[cfg(windows)]
pub fn read_all() -> Vec<DeviceReading> {
    let mut out = win::read_all();
    out.extend(system_battery());
    out
}

#[cfg(not(windows))]
pub fn read_all() -> Vec<DeviceReading> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    #[test]
    fn only_a_real_system_battery_becomes_a_card() {
        assert!(super::system_reading(128, 255).is_none(), "desktop without a battery");
        assert!(super::system_reading(255, 50).is_none(), "unknown status");
        assert!(super::system_reading(1, 101).is_none());
        let laptop = super::system_reading(8 | 1, 64).unwrap();
        assert_eq!((laptop.percent, laptop.charging), (Some(64), true));
        assert_eq!(laptop.device_id, super::SYSTEM_BATTERY_ID);
        assert!(!super::system_reading(0, 90).unwrap().charging);
    }

    /// Whether the level on the entry `on` is kept, given the entries Windows
    /// lists with what each says about being connected.
    #[cfg(windows)]
    fn kept(entries: &[(&str, Option<bool>)], on: &str) -> bool {
        use super::win::{device_entry, holds_an_old_level};
        let connected = entries.iter().filter_map(|(id, flag)| Some((device_entry(id)?, (*flag)?))).collect();
        !holds_an_old_level(on, &connected)
    }

    #[cfg(windows)]
    #[test]
    fn only_a_classic_bluetooth_device_that_is_off_has_an_old_level() {
        const ON: Option<bool> = Some(true);
        const OFF: Option<bool> = Some(false);
        let device = |address: &str| format!(r"BTHENUM\DEV_{address}\8&1A2B3C4D&0&BLUETOOTHDEVICE_{address}");
        let service = |address: &str| {
            format!(r"BTHENUM\{{0000111E-0000-1000-8000-00805F9B34FB}}_LOCALMFG&0000\8&1A2B3C4D&0&{address}_C00000000")
        };
        let [first, second] = ["001122AABBCC", "001122AABBDD"].map(device);
        let [first_level, second_level] = ["001122AABBCC", "001122AABBDD"].map(service);

        // A service entry says "not connected" whether the device is on or off.
        assert!(kept(&[(&first_level, OFF), (&first, ON)], &first_level), "on");
        assert!(!kept(&[(&first_level, OFF), (&first, OFF)], &first_level), "off");
        assert!(!kept(&[(&first, OFF)], &first), "off, with the level on its own entry");
        // Windows does not say.
        assert!(kept(&[(&first_level, OFF)], &first_level), "no device entry");
        assert!(kept(&[(&first_level, OFF), (&first, None)], &first_level), "no property");
        assert!(kept(&[(&first, OFF)], r"BTHENUM\{0000111E-0000-1000-8000-00805F9B34FB}\8&1&0&1"), "no address");
        // Each device for itself.
        let both = [(&*first_level, OFF), (&*second_level, OFF), (&*first, OFF), (&*second, ON)];
        assert!(!kept(&both, &first_level) && kept(&both, &second_level));

        // A Bluetooth LE mouse that sleeps is not connected either, and says
        // nothing about a classic device.
        let le = r"BTHLE\DEV_001122AABBCC\8&1A2B3C4D&0&001122AABBCC";
        assert!(kept(&[(le, OFF)], le));
        assert!(kept(&[(&first_level, OFF), (le, OFF)], &first_level));
    }

    #[cfg(windows)]
    #[test]
    fn usb_hardware_ids_are_extracted_from_windows_instance_ids() {
        assert_eq!(
            super::win::usb_ids(r"HID\VID_3151&PID_5007&MI_01\123"),
            Some((0x3151, 0x5007))
        );
        assert_eq!(super::win::usb_ids("BTHENUM\\DEV_001122334455"), None);
        assert_eq!(super::win::enumerator_of("BTHENUM\\DEV_001122334455\\7&1"), "bthenum");
        assert_eq!(super::win::enumerator_of(""), "");
    }
}
