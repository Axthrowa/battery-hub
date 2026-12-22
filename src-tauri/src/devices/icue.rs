// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery levels as Corsair iCUE knows them, through the iCUE SDK v4.
//!
//! The SDK is a DLL that talks to a running iCUE; `CDPI_BatteryLevel` gives
//! a wireless device's level (0–100). Its licence does not clearly allow
//! shipping the DLL, so Battery Hub does not: it loads `iCUESDK.x64_2019.dll`
//! only when the user has put it next to `battery-hub.exe`, only when it
//! carries Corsair's signature, and only with experimental devices on, since
//! no Corsair hardware has been tried here.
//! Layouts and values follow the SDK's own `iCUESDK.h`.

use super::{Brand, DeviceKind, DeviceReading, RANK_DESCRIPTOR};

/// `CorsairDeviceInfo.type` bits (`CorsairDeviceType`).
fn kind(device_type: i32) -> DeviceKind {
    match device_type {
        0x0001 => DeviceKind::Keyboard,
        0x0002 => DeviceKind::Mouse,
        0x0008 | 0x0010 => DeviceKind::Headset,
        0x1000 => DeviceKind::Gamepad,
        _ => DeviceKind::Device,
    }
}

/// The text of a fixed-size, NUL-terminated SDK string.
fn text(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|b| *b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(bytes.get(..end).unwrap_or(bytes)).trim().to_string()
}

fn reading(model: &str, device_type: i32, percent: i32) -> Option<DeviceReading> {
    let percent = u8::try_from(percent).ok().filter(|p| *p <= 100)?;
    let name = if model.is_empty() { "Corsair device" } else { model };
    Some(
        DeviceReading::ok(Brand::classify("Corsair", name), name, "iCUE", percent, false)
            .ranked(RANK_DESCRIPTOR)
            .of_kind(kind(device_type)),
    )
}

#[cfg(windows)]
mod sdk {
    use std::ffi::c_void;
    use std::sync::atomic::{AtomicI32, Ordering};
    use std::sync::OnceLock;

    use windows::core::s;
    use windows::Win32::System::LibraryLoader::GetProcAddress;

    use crate::devices::diagnostics::emit_line;
    use crate::trust;

    pub const DLL: &str = "iCUESDK.x64_2019.dll";
    const STRING_SIZE_M: usize = 128;
    const DEVICE_COUNT_MAX: usize = 64;
    const CE_SUCCESS: i32 = 0;
    const CSS_CONNECTED: i32 = 6;
    const CDT_ALL: i32 = -1; // 0xFFFFFFFF
    const CDPI_BATTERY_LEVEL: i32 = 9;
    const CT_INT32: i32 = 1;

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct Version {
        major: i32,
        minor: i32,
        patch: i32,
    }

    #[repr(C)]
    struct SessionStateChanged {
        state: i32,
        details: [Version; 3],
    }

    #[repr(C)]
    struct DeviceFilter {
        device_type_mask: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub struct DeviceInfo {
        pub device_type: i32,
        id: [u8; STRING_SIZE_M],
        serial: [u8; STRING_SIZE_M],
        pub model: [u8; STRING_SIZE_M],
        led_count: i32,
        channel_count: i32,
    }

    /// `CorsairProperty`: the type, then a union whose largest member is a
    /// pointer and a count, so it starts 8 bytes in and spans 16.
    #[repr(C)]
    struct Property {
        data_type: i32,
        value: [u64; 2],
    }

    type StateHandler = extern "C" fn(*mut c_void, *const SessionStateChanged);
    type Connect = unsafe extern "C" fn(StateHandler, *mut c_void) -> i32;
    type GetDevices = unsafe extern "C" fn(*const DeviceFilter, i32, *mut DeviceInfo, *mut i32) -> i32;
    type ReadProperty = unsafe extern "C" fn(*const u8, i32, u32, *mut Property) -> i32;
    type FreeProperty = unsafe extern "C" fn(*mut Property) -> i32;

    struct Sdk {
        get_devices: GetDevices,
        read_property: ReadProperty,
        free_property: FreeProperty,
    }

    static STATE: AtomicI32 = AtomicI32::new(0);

    extern "C" fn on_state(_context: *mut c_void, event: *const SessionStateChanged) {
        // SAFETY: the SDK passes a valid event for the duration of the call.
        if let Some(event) = unsafe { event.as_ref() } {
            STATE.store(event.state, Ordering::Relaxed);
        }
    }

    /// The SDK, loaded and connected once for the life of the app. The
    /// session reconnects by itself when iCUE restarts.
    fn sdk() -> Option<&'static Sdk> {
        static SDK: OnceLock<Option<Sdk>> = OnceLock::new();
        SDK.get_or_init(|| {
            let path = std::env::current_exe().ok()?.parent()?.join(DLL);
            if !path.is_file() {
                return None;
            }
            let signed = trust::signed_by(&path, "Corsair")
                .inspect_err(|reason| emit_line(&format!("[icue] library not signed by Corsair: {reason}")))
                .ok()?;
            let module = signed
                .load()
                .inspect_err(|reason| emit_line(&format!("[icue] library did not load: {reason}")))
                .ok()?;
            // SAFETY: the DLL is the user's copy of Corsair's SDK beside our own
            // exe; each export is cast to the signature `iCUESDK.h` declares.
            unsafe {
                let connect: Connect = std::mem::transmute(GetProcAddress(module, s!("CorsairConnect"))?);
                let sdk = Sdk {
                    get_devices: std::mem::transmute::<unsafe extern "system" fn() -> isize, GetDevices>(GetProcAddress(module, s!("CorsairGetDevices"))?),
                    read_property: std::mem::transmute::<unsafe extern "system" fn() -> isize, ReadProperty>(GetProcAddress(module, s!("CorsairReadDeviceProperty"))?),
                    free_property: std::mem::transmute::<unsafe extern "system" fn() -> isize, FreeProperty>(GetProcAddress(module, s!("CorsairFreeProperty"))?),
                };
                (connect(on_state, std::ptr::null_mut()) == CE_SUCCESS).then_some(sdk)
            }
        })
        .as_ref()
    }

    /// `(device, battery level)` for every device iCUE reports a level for.
    /// Empty until the session is connected, which takes a poll or two.
    pub fn levels() -> Vec<(DeviceInfo, i32)> {
        let Some(sdk) = sdk() else {
            return Vec::new();
        };
        if STATE.load(Ordering::Relaxed) != CSS_CONNECTED {
            return Vec::new();
        }
        let filter = DeviceFilter { device_type_mask: CDT_ALL };
        // SAFETY: zeroed `DeviceInfo` is a valid value (integers and byte arrays).
        let mut devices = [unsafe { std::mem::zeroed::<DeviceInfo>() }; DEVICE_COUNT_MAX];
        let mut count = 0i32;
        // SAFETY: the buffer holds `DEVICE_COUNT_MAX` entries, as passed.
        let listed = unsafe {
            (sdk.get_devices)(&filter, DEVICE_COUNT_MAX as i32, devices.as_mut_ptr(), &mut count)
        };
        if listed != CE_SUCCESS {
            return Vec::new();
        }
        let count = usize::try_from(count).unwrap_or(0).min(DEVICE_COUNT_MAX);
        devices
            .iter()
            .take(count)
            .filter_map(|device| {
                let mut property = Property { data_type: 0, value: [0; 2] };
                // SAFETY: `id` is the SDK's own NUL-terminated id; `property` is
                // freed by the SDK that filled it.
                unsafe {
                    if (sdk.read_property)(device.id.as_ptr(), CDPI_BATTERY_LEVEL, 0, &mut property) != CE_SUCCESS {
                        return None;
                    }
                    let level = (property.data_type == CT_INT32).then_some(property.value[0] as u32 as i32);
                    (sdk.free_property)(&mut property);
                    level.map(|level| (*device, level))
                }
            })
            .collect()
    }
}

/// Every Corsair device iCUE reports a battery level for. Empty without the
/// SDK DLL, without iCUE running, or with experimental devices off.
#[cfg(windows)]
pub fn read_all() -> Vec<DeviceReading> {
    if !super::experimental() {
        return Vec::new();
    }
    sdk::levels()
        .into_iter()
        .filter_map(|(device, level)| reading(&text(&device.model), device.device_type, level))
        .collect()
}

#[cfg(not(windows))]
pub fn read_all() -> Vec<DeviceReading> {
    Vec::new()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn levels_become_readings_with_the_sdk_device_kind() {
        let r = reading("VIRTUOSO RGB WIRELESS XT", 0x0008, 64).unwrap();
        assert_eq!((r.percent, r.kind, r.transport.as_str()), (Some(64), DeviceKind::Headset, "iCUE"));
        assert!(reading("M65", 0x0002, 101).is_none());
        assert!(reading("M65", 0x0002, -1).is_none());
    }

    #[test]
    fn sdk_strings_stop_at_the_first_nul() {
        let mut model = [0u8; 128];
        model[..9].copy_from_slice(b"HS80 MAX ");
        assert_eq!(text(&model), "HS80 MAX");
    }

    #[cfg(windows)]
    #[test]
    fn struct_layouts_match_icuesdk_h() {
        // type + id[128] + serial[128] + model[128] + ledCount + channelCount
        assert_eq!(std::mem::size_of::<sdk::DeviceInfo>(), 4 + 128 * 3 + 4 + 4);
    }
}
