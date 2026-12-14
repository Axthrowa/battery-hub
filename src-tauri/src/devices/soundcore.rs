// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Soundcore — battery from the vendor RFCOMM service (`soundcore_rfcomm`),
//! with Windows' own Bluetooth battery property as the fallback and as the
//! presence report for a device that is connected but not answering.

use super::{Brand, DeviceReading};

#[cfg(windows)]
mod winbt {
    use super::{Brand, DeviceReading};
    use std::ffi::OsString;
    use std::mem::{size_of, zeroed};
    use std::os::windows::ffi::OsStringExt;
    use std::ptr;

    type Handle = *mut std::ffi::c_void;
    type DevInfo = Handle;

    const DIGCF_PRESENT: u32 = 0x0000_0002;
    const DIGCF_ALLCLASSES: u32 = 0x0000_0004;
    const INVALID_HANDLE_VALUE: isize = -1;
    const ERROR_NO_MORE_ITEMS: u32 = 259;
    const ERROR_INSUFFICIENT_BUFFER: u32 = 122;

    const SPDRP_FRIENDLYNAME: u32 = 0x0000_000C;
    const SPDRP_DEVICEDESC: u32 = 0x0000_0000;
    const SPDRP_HARDWAREID: u32 = 0x0000_0001;
    const SPDRP_ENUMERATOR_NAME: u32 = 0x0000_0016;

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

    const GUID_DEVCLASS_BLUETOOTH: Guid = Guid {
        data1: 0xE0CBF06C,
        data2: 0xCD8B,
        data3: 0x4647,
        data4: [0xBB, 0x8A, 0x26, 0x3B, 0x43, 0xF0, 0xF9, 0x74],
    };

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

    /// `DEVPKEY_Device_IsConnected`: a paired device is listed whether or not
    /// it is switched on, and only this says which.
    const DEVPKEY_IS_CONNECTED: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0x83DA_6326,
            data2: 0x97A6,
            data3: 0x4088,
            data4: [0x94, 0x53, 0xA1, 0x92, 0x3F, 0x57, 0x3B, 0x29],
        },
        pid: 15,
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

    #[link(name = "setupapi")]
    extern "system" {
        fn SetupDiGetClassDevsW(
            class_guid: *const Guid,
            enumerator: *const u16,
            hwnd: Handle,
            flags: u32,
        ) -> DevInfo;
        fn SetupDiEnumDeviceInfo(
            device_info_set: DevInfo,
            member_index: u32,
            device_info_data: *mut SpDevinfoData,
        ) -> i32;
        fn SetupDiGetDeviceRegistryPropertyW(
            device_info_set: DevInfo,
            device_info_data: *const SpDevinfoData,
            property: u32,
            property_reg_data_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: u32,
            required_size: *mut u32,
        ) -> i32;
        fn SetupDiGetDevicePropertyW(
            device_info_set: DevInfo,
            device_info_data: *const SpDevinfoData,
            property_key: *const Devpropkey,
            property_type: *mut u32,
            property_buffer: *mut u8,
            property_buffer_size: u32,
            required_size: *mut u32,
            flags: u32,
        ) -> i32;
        fn SetupDiDestroyDeviceInfoList(device_info_set: DevInfo) -> i32;
    }

    #[link(name = "kernel32")]
    extern "system" {
        fn GetLastError() -> u32;
    }

    fn invalid(handle: DevInfo) -> bool {
        handle.is_null() || handle as isize == INVALID_HANDLE_VALUE
    }

    fn wide_to_string(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        OsString::from_wide(buf.get(..len).unwrap_or(buf))
            .to_string_lossy()
            .into_owned()
    }

    fn registry_string(set: DevInfo, data: &SpDevinfoData, prop: u32) -> Option<String> {
        let mut needed = 0u32;
        // SAFETY: `set` and `data` come from SetupDiGetClassDevsW / SetupDiEnumDeviceInfo; this first call only asks for the size.
        unsafe {
            SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                prop,
                ptr::null_mut(),
                ptr::null_mut(),
                0,
                &mut needed,
            );
            if GetLastError() != ERROR_INSUFFICIENT_BUFFER || needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed as usize];
            let mut reg_type = 0u32;
            if SetupDiGetDeviceRegistryPropertyW(
                set,
                data,
                prop,
                &mut reg_type,
                buf.as_mut_ptr(),
                needed,
                ptr::null_mut(),
            ) == 0
            {
                return None;
            }
            let wide: Vec<u16> = buf.as_chunks::<2>().0.iter().map(|pair| u16::from_le_bytes(*pair)).collect();
            Some(wide_to_string(&wide))
        }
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

    fn read_battery_prop(set: DevInfo, data: &SpDevinfoData, key: &Devpropkey) -> Option<u8> {
        let mut prop_type = 0u32;
        let mut needed = 0u32;
        // SAFETY: `set`/`data` are valid; this first call only asks for the size.
        unsafe {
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
            if needed == 0 {
                return None;
            }
            let mut buf = vec![0u8; needed.max(4) as usize];
            if SetupDiGetDevicePropertyW(
                set,
                data,
                key,
                &mut prop_type,
                buf.as_mut_ptr(),
                buf.len() as u32,
                ptr::null_mut(),
                0,
            ) == 0
            {
                return None;
            }
            let kind = prop_type & DEVPROP_TYPE_BYTE_MASK;
            let value = if kind == DEVPROP_TYPE_BYTE {
                buf.first().copied()
            } else if kind == DEVPROP_TYPE_UINT32 && buf.len() >= 4 {
                buf.first_chunk::<4>().map(|bytes| u32::from_le_bytes(*bytes) as u8)
            } else {
                buf.first().copied()
            }?;
            if value == 0 || value > 100 {
                return None;
            }
            Some(value)
        }
    }

    fn is_soundcore_name(name: &str) -> bool {
        let n = name.to_ascii_lowercase();
        crate::devices::hid::SOUNDCORE_NAME_HINTS
            .iter()
            .any(|hint| n.contains(hint))
    }

    struct DeviceSet(DevInfo);
    impl Drop for DeviceSet {
        fn drop(&mut self) {
            if !invalid(self.0) {
                // SAFETY: `self.0` is the set this guard owns, destroyed once in Drop.
                unsafe {
                    SetupDiDestroyDeviceInfoList(self.0);
                }
            }
        }
    }

    pub fn read() -> Vec<DeviceReading> {
        // The vendor RFCOMM service answers for speakers, headphones and
        // earbuds alike; Windows' own battery property is the fallback, and
        // also what reports a device that is present but not answering.
        let answered = crate::devices::soundcore_rfcomm::read_all();
        if !answered.is_empty() {
            return answered;
        }
        vec![read_via_setupapi().unwrap_or_else(|| {
            DeviceReading::failed(
                Brand::soundcore(),
                "Soundcore",
                "Bluetooth",
                "No connected Soundcore Bluetooth device found.",
                false,
            )
        })]
    }

    fn read_via_setupapi() -> Option<DeviceReading> {
        // SAFETY: each set is checked with `invalid` before use and owned by a guard that destroys it; every buffer is passed with its real length.
        unsafe {
            let set = SetupDiGetClassDevsW(
                &GUID_DEVCLASS_BLUETOOTH,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT,
            );
            let set = if invalid(set) {
                SetupDiGetClassDevsW(
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    DIGCF_PRESENT | DIGCF_ALLCLASSES,
                )
            } else {
                set
            };
            if invalid(set) {
                return None;
            }
            Some(scan(DeviceSet(set)))
        }
    }

    fn scan(set: DeviceSet) -> DeviceReading {
        let mut index = 0u32;
        let mut saw_named = false;
        let mut connected = false;
        let mut last_name = String::from("Soundcore");

        loop {
            // SAFETY: SP_DEVINFO_DATA is plain data, all zeroes is a valid value; cbSize is set before use.
            let mut data: SpDevinfoData = unsafe { zeroed() };
            data.cb_size = size_of::<SpDevinfoData>() as u32;
            // SAFETY: `set` is valid and `data.cbSize` is set as the API requires.
            let ok = unsafe { SetupDiEnumDeviceInfo(set.0, index, &mut data) };
            if ok == 0 {
                // SAFETY: no preconditions.
                let err = unsafe { GetLastError() };
                if err == ERROR_NO_MORE_ITEMS {
                    break;
                }
                index += 1;
                continue;
            }
            index += 1;

            let friendly = registry_string(set.0, &data, SPDRP_FRIENDLYNAME)
                .or_else(|| registry_string(set.0, &data, SPDRP_DEVICEDESC))
                .unwrap_or_default();
            let hwid = registry_string(set.0, &data, SPDRP_HARDWAREID).unwrap_or_default();
            let enumerator =
                registry_string(set.0, &data, SPDRP_ENUMERATOR_NAME).unwrap_or_default();
            let blob = format!("{friendly} {hwid} {enumerator}").to_ascii_lowercase();

            let name_ok = (!friendly.is_empty() && is_soundcore_name(&friendly))
                || blob.contains("soundcore");
            if !name_ok {
                continue;
            }

            saw_named = true;
            connected |= read_connected(set.0, &data).unwrap_or(false);
            if !friendly.is_empty() && !friendly.to_ascii_lowercase().contains("avrcp") {
                last_name = friendly.trim().to_string();
            }

            if let Some(pct) = read_battery_prop(set.0, &data, &DEVPKEY_BLUETOOTH_BATTERY)
                .or_else(|| read_battery_prop(set.0, &data, &DEVPKEY_AEP_BATTERY))
            {
                return DeviceReading::ok(Brand::soundcore(), &last_name, "Bluetooth", pct, false);
            }
        }

        if saw_named && connected {
            DeviceReading::failed(
                Brand::soundcore(),
                &last_name,
                "Bluetooth",
                "Connected, but it did not answer the battery query.",
                true,
            )
        } else if saw_named {
            // Paired but switched off (a speaker that powered itself down):
            // not present, so the card reads as offline rather than detected.
            DeviceReading::failed(Brand::soundcore(), &last_name, "Bluetooth", "Paired but not connected.", false)
        } else {
            DeviceReading::failed(
                Brand::soundcore(),
                "Soundcore",
                "Bluetooth",
                "No connected Soundcore Bluetooth device found.",
                false,
            )
        }
    }

    pub fn diagnose_all() -> Vec<String> {
        let Some(devices) = bluetooth_devices() else {
            return vec!["  [BT] SetupDiGetClassDevsW failed".into()];
        };
        let mut lines: Vec<String> = devices
            .iter()
            .enumerate()
            .map(|(i, d)| {
                let bat_s = d.battery.map(|p| format!("battery={p}%")).unwrap_or_else(|| "battery=(none)".into());
                let blob = format!("{} {}", d.name, d.hardware_id).to_ascii_lowercase();
                let match_hint = if is_soundcore_name(&d.name) || blob.contains("soundcore") {
                    " ★ SOUNDCORE-HINT MATCH"
                } else {
                    ""
                };
                format!(
                    "  [BT {:03}] name=\"{}\" | {bat_s} | enum={} | hwid={}{match_hint}",
                    i + 1,
                    d.name,
                    d.enumerator,
                    d.hardware_id
                )
            })
            .collect();
        lines.push(format!("  [BT] total listed: {}", devices.len()));
        lines
    }

    /// One Bluetooth device as Windows lists it, with the battery it reports.
    pub struct BtDevice {
        pub name: String,
        pub enumerator: String,
        pub hardware_id: String,
        pub battery: Option<u8>,
    }

    /// Every present Bluetooth device, or `None` when Windows gave no list.
    pub fn bluetooth_devices() -> Option<Vec<BtDevice>> {
        let mut out = Vec::new();
        // SAFETY: each set is checked with `invalid` before use and owned by a guard that destroys it; every buffer is passed with its real length.
        unsafe {
            let set = SetupDiGetClassDevsW(
                &GUID_DEVCLASS_BLUETOOTH,
                ptr::null(),
                ptr::null_mut(),
                DIGCF_PRESENT,
            );
            let set = if invalid(set) {
                SetupDiGetClassDevsW(
                    ptr::null(),
                    ptr::null(),
                    ptr::null_mut(),
                    DIGCF_PRESENT | DIGCF_ALLCLASSES,
                )
            } else {
                set
            };
            if invalid(set) {
                return None;
            }
            let set = DeviceSet(set);
            let mut index = 0u32;
            loop {
                let mut data: SpDevinfoData = zeroed();
                data.cb_size = size_of::<SpDevinfoData>() as u32;
                let ok = SetupDiEnumDeviceInfo(set.0, index, &mut data);
                if ok == 0 {
                    if GetLastError() == ERROR_NO_MORE_ITEMS {
                        break;
                    }
                    index += 1;
                    continue;
                }
                index += 1;
                let friendly = registry_string(set.0, &data, SPDRP_FRIENDLYNAME)
                    .or_else(|| registry_string(set.0, &data, SPDRP_DEVICEDESC))
                    .unwrap_or_else(|| "(no name)".into());
                let hwid = registry_string(set.0, &data, SPDRP_HARDWAREID).unwrap_or_default();
                let enumerator =
                    registry_string(set.0, &data, SPDRP_ENUMERATOR_NAME).unwrap_or_default();
                let blob = format!("{friendly} {hwid} {enumerator}").to_ascii_lowercase();
                let keep = blob.contains("bth")
                    || blob.contains("bluetooth")
                    || blob.contains("soundcore")
                    || blob.contains("select")
                    || blob.contains("05d6");
                if !keep {
                    continue;
                }
                let battery = read_battery_prop(set.0, &data, &DEVPKEY_BLUETOOTH_BATTERY)
                    .or_else(|| read_battery_prop(set.0, &data, &DEVPKEY_AEP_BATTERY));
                out.push(BtDevice { name: friendly, enumerator, hardware_id: hwid, battery });
            }
        }
        Some(out)
    }
}

#[cfg(windows)]
pub fn read() -> Vec<DeviceReading> {
    winbt::read()
}

#[cfg(windows)]
pub fn diagnose_all() -> Vec<String> {
    winbt::diagnose_all()
}

#[cfg(windows)]
pub use winbt::bluetooth_devices;

#[cfg(not(windows))]
pub fn read() -> Vec<DeviceReading> {
    vec![DeviceReading::failed(
        Brand::soundcore(),
        "Soundcore",
        "Bluetooth",
        "Soundcore Bluetooth battery requires Windows.",
        false,
    )]
}

#[cfg(not(windows))]
pub fn diagnose_all() -> Vec<String> {
    vec!["  [BT] diagnose_all requires Windows".into()]
}
