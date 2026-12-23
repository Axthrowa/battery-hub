// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Connected wireless-device inventory.
//!
//! Battery readers deliberately return only measurements they trust.  That is
//! the right rule for a percentage, but it used to make a connected device
//! disappear completely when its vendor did not expose a standard battery
//! service.  This module is the complementary presence layer: Windows tells
//! us which Bluetooth endpoints are connected and HID tells us which USB
//! entries explicitly identify themselves as wireless receivers.  A presence
//! entry is later enriched/replaced by a real battery reading when one exists.

use super::{Brand, DeviceKind, DeviceReading};
use hidapi::BusType;
use std::collections::HashMap;

#[cfg(windows)]
mod win {
    use super::{Brand, DeviceKind, DeviceReading};
    use base64::{engine::general_purpose::STANDARD, Engine as _};
    use std::collections::HashMap;
    use std::sync::{Arc, Mutex, OnceLock};
    use std::thread;
    use std::time::{Duration, Instant};
    use windows::core::{Interface, HSTRING};
    use windows::Devices::Bluetooth::{
        BluetoothConnectionStatus, BluetoothDevice, BluetoothLEDevice,
    };
    use windows::Devices::Enumeration::{DeviceInformation, DeviceInformationKind};
    use windows::Foundation::IPropertyValue;
    use windows::Storage::Streams::DataReader;
    use windows::Win32::System::WinRT::{RoInitialize, RoUninitialize, RO_INIT_MULTITHREADED};
    use windows_collections::IIterable;

    const MANUFACTURER: &str = "System.Devices.Manufacturer";
    const DEVICE_MANUFACTURER: &str = "System.Devices.DeviceManufacturer";
    const MODEL_NAME: &str = "System.Devices.ModelName";
    const PRIMARY_CATEGORY: &str = "System.Devices.PrimaryCategory";
    const AEP_MANUFACTURER: &str = "System.Devices.Aep.Manufacturer";
    const AEP_MODEL_NAME: &str = "System.Devices.Aep.ModelName";
    const AEP_DEVICE_ADDRESS: &str = "System.Devices.Aep.DeviceAddress";
    const AEP_IS_CONNECTED: &str = "System.Devices.Aep.IsConnected";
    // Association Endpoint protocol IDs from the Windows Bluetooth samples.
    const CLASSIC_AQS: &str =
        "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\")";
    const LE_AQS: &str =
        "(System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\")";
    const MAX_THUMBNAIL_BYTES: u64 = 128 * 1024;
    const POSITIVE_CACHE_TTL: Duration = Duration::from_secs(6 * 60 * 60);
    const NEGATIVE_CACHE_TTL: Duration = Duration::from_secs(5 * 60);
    const MAX_CACHE_ENTRIES: usize = 128;
    // Windows may spend a full minute in an AEP enumeration. Its result is
    // identity/presence metadata, not a battery measurement, and must never
    // hold up a user-requested battery refresh.
    const BLUETOOTH_CACHE_TTL: Duration = Duration::from_secs(30);

    #[derive(Default)]
    struct BluetoothCache {
        devices: Vec<DeviceReading>,
        finished_at: Option<Instant>,
        in_flight: bool,
    }

    fn bluetooth_cache() -> &'static Mutex<BluetoothCache> {
        static CACHE: OnceLock<Mutex<BluetoothCache>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(BluetoothCache::default()))
    }

    type BluetoothUpdateNotifier = Arc<dyn Fn() + Send + Sync>;

    fn bluetooth_update_notifier() -> &'static Mutex<Option<BluetoothUpdateNotifier>> {
        static NOTIFIER: OnceLock<Mutex<Option<BluetoothUpdateNotifier>>> = OnceLock::new();
        NOTIFIER.get_or_init(|| Mutex::new(None))
    }

    pub fn set_bluetooth_update_notifier(notifier: BluetoothUpdateNotifier) {
        *bluetooth_update_notifier()
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner()) = Some(notifier);
    }

    fn should_start_bluetooth_scan(
        finished_at: Option<Instant>,
        in_flight: bool,
        now: Instant,
    ) -> bool {
        !in_flight
            && finished_at.is_none_or(|at| now.saturating_duration_since(at) >= BLUETOOTH_CACHE_TTL)
    }

    #[derive(Clone)]
    struct ThumbnailCacheEntry {
        stored_at: Instant,
        image: Option<String>,
    }

    fn thumbnail_cache() -> &'static Mutex<HashMap<String, ThumbnailCacheEntry>> {
        static CACHE: OnceLock<Mutex<HashMap<String, ThumbnailCacheEntry>>> = OnceLock::new();
        CACHE.get_or_init(|| Mutex::new(HashMap::new()))
    }

    struct RoGuard(bool);

    impl RoGuard {
        fn initialise() -> Self {
            // SAFETY: no pointer arguments.
            Self(unsafe { RoInitialize(RO_INIT_MULTITHREADED) }.is_ok())
        }
    }

    impl Drop for RoGuard {
        fn drop(&mut self) {
            if self.0 {
                // SAFETY: only reached when RoInitialize succeeded on this thread, so the calls are balanced.
                unsafe { RoUninitialize() };
            }
        }
    }

    fn requested_properties() -> IIterable<HSTRING> {
        vec![
            HSTRING::from(MANUFACTURER),
            HSTRING::from(DEVICE_MANUFACTURER),
            HSTRING::from(MODEL_NAME),
            HSTRING::from(PRIMARY_CATEGORY),
            HSTRING::from(AEP_MANUFACTURER),
            HSTRING::from(AEP_MODEL_NAME),
            HSTRING::from(AEP_DEVICE_ADDRESS),
            HSTRING::from(AEP_IS_CONNECTED),
        ]
        .into()
    }

    fn string_property(info: &DeviceInformation, property: &str) -> Option<String> {
        let properties = info.Properties().ok()?;
        let value = properties.Lookup(&HSTRING::from(property)).ok()?;
        let value: IPropertyValue = value.cast().ok()?;
        let value = value.GetString().ok()?.to_string();
        let value = value.trim();
        (!value.is_empty()).then(|| value.to_string())
    }

    fn bool_property(info: &DeviceInformation, property: &str) -> Option<bool> {
        let properties = info.Properties().ok()?;
        let value = properties.Lookup(&HSTRING::from(property)).ok()?;
        let value: IPropertyValue = value.cast().ok()?;
        value.GetBoolean().ok()
    }

    fn useful_model(value: Option<String>, fallback: &str) -> String {
        let Some(model) = value else {
            return fallback.to_string();
        };
        let lower = model.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "bluetooth device"
                | "bluetooth peripheral device"
                | "unknown device"
                | "generic device"
        ) {
            fallback.to_string()
        } else {
            model
        }
    }

    fn image_mime(bytes: &[u8]) -> Option<&'static str> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some("image/png")
        } else if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            Some("image/jpeg")
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP".as_slice()) {
            Some("image/webp")
        } else if bytes.starts_with(b"BM") {
            Some("image/bmp")
        } else if bytes.starts_with(&[0, 0, 1, 0]) {
            Some("image/x-icon")
        } else {
            None
        }
    }

    fn thumbnail_data_uri(info: &DeviceInformation) -> Option<String> {
        let thumbnail = info.GetThumbnailAsync().ok()?.get().ok()?;
        let size = thumbnail.Size().ok()?;
        if size == 0 || size > MAX_THUMBNAIL_BYTES || size > u32::MAX as u64 {
            let _ = thumbnail.Close();
            return None;
        }

        let input = thumbnail.GetInputStreamAt(0).ok()?;
        let reader = DataReader::CreateDataReader(&input).ok()?;
        let loaded = reader.LoadAsync(size as u32).ok()?.get().ok()?;
        if loaded == 0 || loaded as u64 > MAX_THUMBNAIL_BYTES {
            let _ = reader.Close();
            let _ = thumbnail.Close();
            return None;
        }

        let mut bytes = vec![0u8; loaded as usize];
        if reader.ReadBytes(&mut bytes).is_err() {
            let _ = reader.Close();
            let _ = thumbnail.Close();
            return None;
        }
        let _ = reader.Close();
        let _ = thumbnail.Close();
        // Device metadata comes from drivers/Windows packages. Validate the
        // bytes instead of trusting their declared MIME type; in particular,
        // never hand an SVG/scriptable payload to WebView.
        let mime = image_mime(&bytes)?;
        Some(format!("data:{mime};base64,{}", STANDARD.encode(bytes)))
    }

    fn image_for(info: &DeviceInformation, id: &str) -> Option<String> {
        if let Ok(cache) = thumbnail_cache().lock() {
            if let Some(entry) = cache.get(id) {
                let ttl = if entry.image.is_some() {
                    POSITIVE_CACHE_TTL
                } else {
                    NEGATIVE_CACHE_TTL
                };
                if entry.stored_at.elapsed() < ttl {
                    return entry.image.clone();
                }
            }
        }

        let image = thumbnail_data_uri(info);
        if let Ok(mut cache) = thumbnail_cache().lock() {
            if cache.len() >= MAX_CACHE_ENTRIES {
                cache.retain(|_, entry| entry.stored_at.elapsed() < POSITIVE_CACHE_TTL);
                if cache.len() >= MAX_CACHE_ENTRIES {
                    if let Some(oldest) = cache
                        .iter()
                        .min_by_key(|(_, entry)| entry.stored_at)
                        .map(|(key, _)| key.clone())
                    {
                        cache.remove(&oldest);
                    }
                }
            }
            cache.insert(
                id.to_string(),
                ThumbnailCacheEntry {
                    stored_at: Instant::now(),
                    image: image.clone(),
                },
            );
        }
        image
    }

    fn skip_name(name: &str) -> bool {
        let lower = name.trim().to_ascii_lowercase();
        lower.is_empty()
            || lower.contains("bluetooth adapter")
            || lower.contains("bluetooth radio")
            || lower.contains("rfcomm")
            || lower.contains("avrcp transport")
    }

    fn canonical_bluetooth_id(address: Option<String>, endpoint_id: String) -> String {
        let address = address
            .unwrap_or_default()
            .chars()
            .filter(|c| c.is_ascii_hexdigit())
            .map(|c| c.to_ascii_lowercase())
            .collect::<String>();
        if address.len() == 12 {
            format!("bluetooth:{address}")
        } else {
            endpoint_id
        }
    }

    fn enumerate(
        selector: HSTRING,
        transport: &str,
        association_endpoint: bool,
    ) -> windows::core::Result<Vec<DeviceReading>> {
        let properties = requested_properties();
        let devices = if association_endpoint {
            DeviceInformation::FindAllAsyncWithKindAqsFilterAndAdditionalProperties(
                &selector,
                &properties,
                DeviceInformationKind::AssociationEndpoint,
            )?
            .get()?
        } else {
            DeviceInformation::FindAllAsyncAqsFilterAndAdditionalProperties(&selector, &properties)?
                .get()?
        };
        let mut out = Vec::new();

        for index in 0..devices.Size()? {
            let Ok(info) = devices.GetAt(index) else {
                continue;
            };
            if !info.IsEnabled().unwrap_or(true) {
                continue;
            }
            if association_endpoint && bool_property(&info, AEP_IS_CONNECTED) != Some(true) {
                continue;
            }
            let reported_name = info.Name().map(|name| name.to_string()).unwrap_or_default();
            let reported_name = reported_name.trim();
            let reported_name = if reported_name.is_empty() {
                string_property(&info, AEP_MODEL_NAME)
                    .or_else(|| string_property(&info, MODEL_NAME))
                    .unwrap_or_default()
            } else {
                reported_name.to_string()
            };
            if skip_name(&reported_name) {
                continue;
            }

            let Ok(endpoint_id) = info.Id() else {
                continue;
            };
            let endpoint_id = endpoint_id.to_string();
            let id = canonical_bluetooth_id(
                string_property(&info, AEP_DEVICE_ADDRESS),
                endpoint_id.clone(),
            );
            let manufacturer = string_property(&info, AEP_MANUFACTURER)
                .or_else(|| string_property(&info, MANUFACTURER))
                .or_else(|| string_property(&info, DEVICE_MANUFACTURER))
                .unwrap_or_default();
            let manufacturer = crate::devices::brand::bluetooth_maker(manufacturer, &reported_name);
            let model = useful_model(
                string_property(&info, AEP_MODEL_NAME)
                    .or_else(|| string_property(&info, MODEL_NAME)),
                &reported_name,
            );
            let identity_text = format!("{reported_name} {model}");
            let brand = Brand::classify(&manufacturer, &identity_text);
            let manufacturer = if manufacturer.trim().is_empty() {
                brand.label()
            } else {
                manufacturer
            };
            let category = string_property(&info, PRIMARY_CATEGORY).unwrap_or_default();
            let kind = DeviceKind::from_name(&format!("{category} {identity_text}"));
            let image = image_for(&info, &endpoint_id);

            out.push(
                DeviceReading::failed(
                    brand,
                    model.clone(),
                    transport,
                    "Connected; battery level is not exposed by this device",
                    true,
                )
                .identified_as(id, manufacturer, model)
                .with_image(image)
                .of_kind(kind),
            );
        }
        Ok(out)
    }

    fn enumerate_bluetooth() -> Vec<DeviceReading> {
        let _ro = RoGuard::initialise();
        let mut classic =
            enumerate(HSTRING::from(CLASSIC_AQS), "Bluetooth", true).unwrap_or_default();
        let mut le = enumerate(HSTRING::from(LE_AQS), "Bluetooth LE", true).unwrap_or_default();
        // Older Windows builds and drivers may expose only device interfaces.
        // Fall back for each transport independently so Classic discovery does
        // not suppress LE fallback, or vice versa.
        if classic.is_empty() {
            if let Ok(selector) = BluetoothDevice::GetDeviceSelectorFromConnectionStatus(
                BluetoothConnectionStatus::Connected,
            ) {
                if let Ok(mut devices) = enumerate(selector, "Bluetooth", false) {
                    classic.append(&mut devices);
                }
            }
        }
        if le.is_empty() {
            if let Ok(selector) = BluetoothLEDevice::GetDeviceSelectorFromConnectionStatus(
                BluetoothConnectionStatus::Connected,
            ) {
                if let Ok(mut devices) = enumerate(selector, "Bluetooth LE", false) {
                    le.append(&mut devices);
                }
            }
        }
        classic.append(&mut le);
        classic
    }

    /// Whether two scans found the same, whenever they ran.
    fn same_inventory(before: &[DeviceReading], now: &[DeviceReading]) -> bool {
        let told = |devices: &[DeviceReading]| -> Vec<_> {
            devices.iter().map(|device| serde_json::to_value(DeviceReading { updated_at_ms: 0, ..device.clone() }).ok()).collect()
        };
        told(before) == told(now)
    }

    /// Return the latest complete Windows Bluetooth inventory immediately.
    /// A stale result starts one background enumeration; concurrent refreshes
    /// reuse the same worker instead of stacking minute-long WinRT calls.
    pub fn read_bluetooth_cached() -> Vec<DeviceReading> {
        let (cached, start_scan) = {
            let mut cache = bluetooth_cache()
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner());
            let start_scan =
                should_start_bluetooth_scan(cache.finished_at, cache.in_flight, Instant::now());
            if start_scan {
                cache.in_flight = true;
            }
            (cache.devices.clone(), start_scan)
        };

        if start_scan {
            let spawned = thread::Builder::new()
                .name("battery-hub-bluetooth-inventory".into())
                .spawn(|| {
                    // A panic must not leave in_flight set forever. Keep the
                    // previous complete result if enumeration fails.
                    let fresh = std::panic::catch_unwind(enumerate_bluetooth);
                    let changed;
                    {
                        let mut cache = bluetooth_cache()
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        changed = fresh.as_ref().is_ok_and(|devices| !same_inventory(&cache.devices, devices));
                        if let Ok(devices) = fresh {
                            cache.devices = devices;
                        }
                        cache.finished_at = Some(Instant::now());
                        cache.in_flight = false;
                    }
                    // The same list again is no reason to read every device again.
                    if changed {
                        let notifier = bluetooth_update_notifier()
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner())
                            .clone();
                        if let Some(notifier) = notifier {
                            notifier();
                        }
                    }
                });
            if spawned.is_err() {
                let mut cache = bluetooth_cache()
                    .lock()
                    .unwrap_or_else(|poisoned| poisoned.into_inner());
                cache.finished_at = Some(Instant::now());
                cache.in_flight = false;
            }
        }

        cached
    }

    #[cfg(test)]
    mod tests {
        use super::{
            canonical_bluetooth_id, image_mime, same_inventory, should_start_bluetooth_scan, BLUETOOTH_CACHE_TTL,
        };
        use crate::devices::{Brand, DeviceReading};
        use std::time::{Duration, Instant};

        #[test]
        fn only_a_changed_inventory_asks_for_a_poll() {
            let speaker = DeviceReading::ok(Brand::new("soundcore"), "Speaker", "Bluetooth", 60, false);
            let later = DeviceReading { updated_at_ms: speaker.updated_at_ms + 30_000, ..speaker.clone() };
            let one = std::slice::from_ref(&speaker);
            assert!(same_inventory(one, std::slice::from_ref(&later)));
            assert!(!same_inventory(one, &[]));
            assert!(!same_inventory(one, &[DeviceReading { ok: false, ..later.clone() }]));
            assert!(!same_inventory(one, &[DeviceReading { percent: Some(59), ..later }]));
        }

        #[test]
        fn bluetooth_inventory_runs_single_flight_and_respects_cache_age() {
            let now = Instant::now();
            assert!(should_start_bluetooth_scan(None, false, now));
            assert!(!should_start_bluetooth_scan(None, true, now));
            assert!(!should_start_bluetooth_scan(Some(now), false, now));
            assert!(!should_start_bluetooth_scan(
                Some(now - BLUETOOTH_CACHE_TTL + Duration::from_millis(1)),
                false,
                now,
            ));
            assert!(should_start_bluetooth_scan(
                Some(now - BLUETOOTH_CACHE_TTL),
                false,
                now,
            ));
        }

        #[test]
        fn bluetooth_addresses_are_canonical_across_classic_and_le_endpoints() {
            assert_eq!(
                canonical_bluetooth_id(Some("00:11:22:AA:BB:CC".into()), "endpoint-a".into()),
                "bluetooth:001122aabbcc"
            );
            assert_eq!(
                canonical_bluetooth_id(None, "endpoint-b".into()),
                "endpoint-b"
            );
        }

        #[test]
        fn thumbnails_are_accepted_by_signature_not_declared_content_type() {
            assert_eq!(image_mime(b"\x89PNG\r\n\x1a\nrest"), Some("image/png"));
            assert_eq!(image_mime(b"<svg><script /></svg>"), None);
        }
    }
}

#[cfg(windows)]
mod pnp {
    use super::stable_id_hash;

    const DEVPROP_TYPE_GUID: u32 = 0x0000_000D;

    #[repr(C)]
    struct Guid {
        data1: u32,
        data2: u16,
        data3: u16,
        data4: [u8; 8],
    }

    #[repr(C)]
    struct Devpropkey {
        fmtid: Guid,
        pid: u32,
    }

    // DEVPKEY_Device_ContainerId groups the HID functions of one physical
    // receiver. In particular, MI_00/01/02 of the AJ159 dongle have different
    // HID instance paths but the same Windows container ID.
    const CONTAINER_ID: Devpropkey = Devpropkey {
        fmtid: Guid {
            data1: 0x8C7E_D206,
            data2: 0x3F8A,
            data3: 0x4827,
            data4: [0xB3, 0xAB, 0xAE, 0x9E, 0x1F, 0xAE, 0xFC, 0x6C],
        },
        pid: 2,
    };

    #[link(name = "cfgmgr32")]
    unsafe extern "system" {
        fn CM_Locate_DevNodeW(node: *mut u32, instance_id: *const u16, flags: u32) -> u32;
        fn CM_Get_DevNode_PropertyW(
            node: u32,
            key: *const Devpropkey,
            property_type: *mut u32,
            buffer: *mut u8,
            buffer_size: *mut u32,
            flags: u32,
        ) -> u32;
    }

    fn hid_instance_id(path: &str) -> Option<String> {
        let path = path.to_ascii_lowercase();
        let (prefix, rest) = path.split_once('#')?;
        if prefix != r"\\?\hid" {
            return None;
        }
        let (hardware, rest) = rest.split_once('#')?;
        let (instance, _) = rest.split_once('#')?;
        if hardware.is_empty() || instance.is_empty() {
            return None;
        }
        Some(format!(r"HID\{hardware}\{instance}"))
    }

    pub(super) fn container_hash(path: &str) -> Option<u64> {
        let instance = hid_instance_id(path)?;
        let wide: Vec<u16> = instance.encode_utf16().chain(std::iter::once(0)).collect();
        let mut node = 0u32;
        // SAFETY: `wide` is NUL-terminated and outlives the call; `node` is a valid out-pointer.
        if unsafe { CM_Locate_DevNodeW(&mut node, wide.as_ptr(), 0) } != 0 {
            return None;
        }
        let mut property_type = 0u32;
        let mut bytes = [0u8; 16];
        let mut size = bytes.len() as u32;
        // SAFETY: `node` was located above; `bytes` and `size` describe the same buffer.
        if unsafe {
            CM_Get_DevNode_PropertyW(
                node,
                &CONTAINER_ID,
                &mut property_type,
                bytes.as_mut_ptr(),
                &mut size,
                0,
            )
        } != 0
            || property_type != DEVPROP_TYPE_GUID
            || size != bytes.len() as u32
            || bytes.iter().all(|byte| *byte == 0)
        {
            return None;
        }
        let hex = bytes
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect::<String>();
        Some(stable_id_hash(&hex))
    }

    #[cfg(test)]
    mod tests {
        use super::{container_hash, hid_instance_id};

        #[test]
        fn hid_interface_path_maps_to_its_pnp_devnode() {
            assert_eq!(
                hid_instance_id(r"\\?\hid#vid_3151&pid_5007&mi_01&col04#8&abc&0&0003#{guid}"),
                Some(r"HID\vid_3151&pid_5007&mi_01&col04\8&abc&0&0003".into())
            );
            assert_eq!(hid_instance_id("not a HID path"), None);
        }

        #[test]
        #[ignore = "requires one connected AJ159 receiver on the test PC"]
        fn aj159_interfaces_share_one_physical_container() {
            let hashes = crate::devices::hid::with_api(|api| {
                api.device_list()
                    .filter(|info| info.vendor_id() == 0x3151 && info.product_id() == 0x5007)
                    .map(|info| container_hash(&info.path().to_string_lossy()))
                    .collect::<Vec<_>>()
            })
            .unwrap();
            assert!(hashes.len() >= 2, "AJ159 receiver was not found");
            assert!(hashes.iter().all(Option::is_some));
            assert!(hashes.iter().all(|hash| hash == &hashes[0]));
        }
    }
}

fn receiver_instance_key(info: &hidapi::DeviceInfo) -> String {
    if let Some(serial) = info
        .serial_number()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        return format!("serial:{serial}");
    }

    // A Windows HID path contains a hardware segment followed by an instance
    // segment. Strip collection/interface suffixes while retaining the unique
    // parent-instance portion, so collections of one dongle merge but two
    // serial-less dongles with the same VID/PID do not.
    let path = info.path().to_string_lossy().to_ascii_lowercase();
    let parts: Vec<&str> = path.split('#').collect();
    if let [_, hardware, instance, ..] = parts.as_slice() {
        let hardware = hardware
            .split('&')
            .filter(|part| !part.starts_with("mi_") && !part.starts_with("col"))
            .collect::<Vec<_>>()
            .join("&");
        let mut instance: Vec<&str> = instance.split('&').collect();
        if instance
            .last()
            .is_some_and(|part| part.len() == 4 && part.chars().all(|c| c.is_ascii_hexdigit()))
        {
            instance.pop();
        }
        return format!("{hardware}#{}", instance.join("&"));
    }
    path
}

fn stable_id_hash(value: &str) -> u64 {
    // FNV-1a is deterministic across launches and sufficient here; this is an
    // opaque UI identity, not a security boundary.
    let mut hash = 0xcbf29ce484222325u64;
    for byte in value.as_bytes() {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

/// Leaves this PC as it is (`public_id`), so it may only hold hashes of the
/// container, the serial number or the path, never one of those itself.
fn usb_device_id(
    vendor_id: u16,
    product_id: u16,
    container: Option<u64>,
    instance: &str,
) -> String {
    if let Some(container) = container {
        format!("receiver:{vendor_id:04x}:{product_id:04x}:container:{container:016x}")
    } else {
        format!(
            "receiver:{vendor_id:04x}:{product_id:04x}:{}",
            stable_id_hash(instance)
        )
    }
}

pub(super) fn bluetooth_id_in_path(path: &str) -> Option<String> {
    let lower = path.to_ascii_lowercase();
    for (start, _) in lower.match_indices("dev_") {
        let address = lower[start + 4..]
            .chars()
            .take_while(|c| c.is_ascii_hexdigit())
            .collect::<String>();
        if address.len() == 12 {
            return Some(format!("bluetooth:{address}"));
        }
    }
    None
}

/// The same opaque USB identity is used by presence-only receiver inventory
/// and generic HID battery readings. Bluetooth HID only gets an identity when
/// its Windows path contains the actual address; otherwise name matching can
/// still merge it with the Bluetooth association endpoint.
pub(super) fn hid_device_id(info: &hidapi::DeviceInfo) -> String {
    if matches!(info.bus_type(), BusType::Bluetooth) {
        return bluetooth_id_in_path(&info.path().to_string_lossy()).unwrap_or_default();
    }
    let instance = receiver_instance_key(info);
    #[cfg(windows)]
    let container = pnp::container_hash(&info.path().to_string_lossy());
    #[cfg(not(windows))]
    let container = None;
    usb_device_id(info.vendor_id(), info.product_id(), container, &instance)
}

/// USB radio receivers and devices that explicitly advertise wireless support
/// are not Bluetooth endpoints. Unlabelled USB HIDs are excluded because the
/// bus alone cannot distinguish a receiver from a wired device.
pub(super) fn read_usb_receivers() -> Vec<DeviceReading> {
    super::hid::with_api(|api| {
        let mut devices: HashMap<String, DeviceReading> = HashMap::new();
        for info in api.device_list() {
            let transport = super::hid::transport_label(info);
            if !matches!(transport, "2.4 GHz" | "Wireless USB") {
                continue;
            }
            let manufacturer = info.manufacturer_string().unwrap_or("").trim();
            let product = info.product_string().unwrap_or("").trim();
            let model = if product.is_empty() {
                "Wireless Receiver".to_string()
            } else {
                product.to_string()
            };
            let key = hid_device_id(info);
            // A composite receiver can advertise both mouse and keyboard HID
            // usages. An explicit product type beats whichever collection
            // happened to be enumerated first (e.g. "Gaming Keyboard").
            let name_kind = DeviceKind::from_name(&model);
            let kind = if name_kind != DeviceKind::Device {
                name_kind
            } else {
                DeviceKind::infer(info.usage_page(), info.usage(), &model)
            };

            if let Some(existing) = devices.get_mut(&key) {
                if name_kind != DeviceKind::Device {
                    existing.kind = name_kind;
                } else if existing.kind == DeviceKind::Device && kind != DeviceKind::Device {
                    existing.kind = kind;
                }
                continue;
            }

            let brand = Brand::identify(info.vendor_id(), manufacturer, &model);
            let manufacturer = if manufacturer.is_empty() {
                brand.label()
            } else {
                manufacturer.to_string()
            };
            let device_id = key.clone();
            devices.insert(
                key,
                DeviceReading::failed(
                    brand,
                    model.clone(),
                    transport,
                    "Wireless USB device detected; battery level is unavailable",
                    true,
                )
                .identified_as(device_id, manufacturer, model)
                .measured_on(info.vendor_id(), info.product_id())
                .with_receiver_presence()
                .of_kind(kind),
            );
        }
        devices.into_values().collect()
    })
    .unwrap_or_default()
}

/// Bluetooth enumeration can wait on Windows metadata. Keep it off the battery
/// refresh path; the next poll merges its most recent completed result.
pub(super) fn read_bluetooth() -> Vec<DeviceReading> {
    #[cfg(windows)]
    let out = win::read_bluetooth_cached();
    #[cfg(not(windows))]
    let out = Vec::new();
    out
}

pub(super) fn set_bluetooth_update_notifier(notifier: std::sync::Arc<dyn Fn() + Send + Sync>) {
    #[cfg(windows)]
    win::set_bluetooth_update_notifier(notifier);
    #[cfg(not(windows))]
    let _ = notifier;
}

#[cfg(test)]
mod tests {
    use super::{bluetooth_id_in_path, stable_id_hash, usb_device_id};

    #[test]
    fn receiver_identity_hash_is_stable_and_distinguishes_instances() {
        assert_eq!(stable_id_hash("receiver-a"), stable_id_hash("receiver-a"));
        assert_ne!(stable_id_hash("receiver-a"), stable_id_hash("receiver-b"));
        assert_eq!(
            usb_device_id(0x3151, 0x5007, Some(7), "mi_00"),
            usb_device_id(0x3151, 0x5007, Some(7), "mi_02")
        );
        assert_ne!(
            usb_device_id(0x3151, 0x5007, Some(7), "mi_00"),
            usb_device_id(0x3151, 0x5007, Some(8), "mi_00")
        );
    }

    #[test]
    fn a_receiver_goes_out_under_its_own_id_and_holds_only_hashes() {
        let instance = "serial:001122334455";
        let by_container = usb_device_id(0x046d, 0xc54d, Some(0x0011_2233_4455_66aa), instance);
        let by_instance = usb_device_id(0x046d, 0xc54d, None, instance);
        assert_eq!(by_container, "receiver:046d:c54d:container:00112233445566aa");
        assert_eq!(by_instance, format!("receiver:046d:c54d:{}", stable_id_hash(instance)));
        for id in [by_container, by_instance] {
            let key = format!("id:{id}:Mouse");
            assert_eq!(crate::public_id::public_key_of(&key), key);
        }
    }

    #[test]
    fn bluetooth_hid_path_only_yields_identity_with_a_full_address() {
        assert_eq!(
            bluetooth_id_in_path(r"\\?\hid#bthenum&dev_F49D8A47D51E&col01#abc"),
            Some("bluetooth:f49d8a47d51e".into())
        );
        assert_eq!(bluetooth_id_in_path(r"\\?\hid#bthenum&dev_bad#abc"), None);
        assert_eq!(
            bluetooth_id_in_path(r"\\?\hid#bthenum&dev_0011223344556#abc"),
            None
        );
    }
}
