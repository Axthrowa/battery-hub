// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What a device is called outside this PC.
//!
//! A key that starts with `id:` is built from what Windows calls the device,
//! which can be its Bluetooth address or an endpoint id with one in it, and a
//! device without a name of its own is named after its address. The local API,
//! MQTT, webhooks, `--json`, the CSV files and the device report get a hash of
//! such a key instead, made with a salt that belongs to this install, so the
//! id stays the same here and says nothing elsewhere. An address inside a name
//! is masked where the name goes out. What is stored on this PC (history,
//! settings) and the dashboard keep the key and the name themselves.

use std::sync::OnceLock;

use crate::push::Secret;

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The salt as `hex` wrote it; `None` for anything else.
fn parse(text: &str) -> Option<[u8; 32]> {
    if text.len() != 64 || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut salt = [0; 32];
    for (i, byte) in salt.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(salt)
}

fn random() -> [u8; 32] {
    let mut bytes = [0u8; 32];
    #[cfg(windows)]
    {
        use windows::Win32::Security::Cryptography::{BCryptGenRandom, BCRYPT_USE_SYSTEM_PREFERRED_RNG};
        // SAFETY: the buffer is a local array, passed with its real length.
        if unsafe { BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG) }.is_ok() {
            return bytes;
        }
    }
    // Never a fixed salt: std seeds its hashers from the system's randomness too.
    for chunk in bytes.chunks_mut(8) {
        use std::hash::{BuildHasher, Hasher};
        chunk.copy_from_slice(&std::hash::RandomState::new().build_hasher().finish().to_ne_bytes());
    }
    bytes
}

/// Run `f` while no other process is in here under the same name: the tray and
/// a `--json` started together must not each store a salt. A `Local\` name
/// reaches one session only: a copy in a second session of the same user can
/// still overwrite the salt after this one read it back, and this one then
/// goes by the stored salt from its next start on.
#[cfg(windows)]
fn alone<T>(name: windows::core::PCWSTR, f: impl FnOnce() -> T) -> T {
    use windows::Win32::Foundation::{CloseHandle, WAIT_ABANDONED, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{CreateMutexW, ReleaseMutex, WaitForSingleObject};
    // SAFETY: `name` is a static NUL-terminated wide string.
    let Ok(mutex) = (unsafe { CreateMutexW(None, false, name) }) else {
        return f();
    };
    // SAFETY: `mutex` is the handle just opened; it is closed once, below.
    let held = unsafe { WaitForSingleObject(mutex, 5_000) };
    let out = f();
    if held == WAIT_OBJECT_0 || held == WAIT_ABANDONED {
        // SAFETY: this thread owns the mutex.
        let _ = unsafe { ReleaseMutex(mutex) };
    }
    // SAFETY: opened above and not used after this.
    let _ = unsafe { CloseHandle(mutex) };
    out
}

/// The stored salt; else `fresh`, stored first. It replaces only an entry that
/// is not there or is damaged. When Credential Manager does not answer or takes
/// nothing, `fresh` serves this process only. Also says whether `fresh` is now
/// the first salt of this install; one that replaced a damaged entry is not.
fn load(
    read: impl Fn() -> Result<Option<String>, String>,
    write: impl Fn(&str) -> Result<(), String>,
    fresh: [u8; 32],
    log: impl Fn(&str),
) -> ([u8; 32], bool) {
    let outcome = (|| {
        let found = read()?;
        if let Some(salt) = found.as_deref().and_then(parse) {
            return Ok((salt, false));
        }
        write(&hex(&fresh))?;
        // Read back, so that two copies that wrote at once agree on the last one.
        let kept = read()?.as_deref().and_then(parse).ok_or_else(|| String::from("it did not keep the value"))?;
        Ok((kept, found.is_none() && kept == fresh))
    })();
    outcome.unwrap_or_else(|err: String| {
        log(&format!("[ids] the salt for device ids is not in Credential Manager, ids change with the next start: {err}"));
        (fresh, false)
    })
}

/// This install's salt, made the first time it is asked for, and whether that
/// was just now.
fn stored() -> ([u8; 32], bool) {
    static SALT: OnceLock<([u8; 32], bool)> = OnceLock::new();
    *SALT.get_or_init(|| {
        // Tests must not touch the user's real Credential Manager.
        if cfg!(test) {
            return ([7; 32], false);
        }
        let load = || {
            load(
                || crate::push::find_secret(Secret::PublicIdSalt),
                |text| crate::push::write_secret(Secret::PublicIdSalt, Some(text)),
                random(),
                crate::devices::diagnostics::emit_line,
            )
        };
        #[cfg(windows)]
        let salt = alone(windows::core::w!("Local\\BatteryHubPublicIdSalt"), load);
        #[cfg(not(windows))]
        let salt = load();
        if salt.1 {
            crate::devices::diagnostics::start_anew();
        }
        salt
    })
}

/// Whether this process stored the first salt of this install: the start after
/// the update to hashed ids, or the first start of a new install.
pub(crate) fn first_salt() -> bool {
    stored().1
}

/// How many bytes at the start of `text` are a device address: 12 or more hex
/// digits in a row (a key squeezes the address together with the word before
/// it), or six pairs separated by `:` or `-`. 0 when there is none.
fn address_len(text: &str) -> usize {
    let bytes = text.as_bytes();
    let run = bytes.iter().take_while(|b| b.is_ascii_hexdigit()).count();
    let pairs = bytes.get(..17).is_some_and(|pairs| {
        pairs.iter().enumerate().all(|(i, b)| if i % 3 == 2 { matches!(b, b':' | b'-') } else { b.is_ascii_hexdigit() })
    });
    if run >= 12 {
        run
    } else if pairs {
        17
    } else {
        0
    }
}

/// Whether `text` starts with a whole GUID. Those name a kind of service or
/// interface, and their last group is as long as an address.
fn starts_with_guid(text: &str) -> bool {
    let bytes = text.as_bytes();
    bytes.get(..36).is_some_and(|guid| {
        guid.iter().enumerate().all(|(i, b)| if matches!(i, 8 | 13 | 18 | 23) { *b == b'-' } else { b.is_ascii_hexdigit() })
    }) && bytes.get(36).is_none_or(|b| !b.is_ascii_alphanumeric())
}

/// Whether a device address is written anywhere in `text`.
pub(crate) fn holds_address(text: &str) -> bool {
    text.char_indices().any(|(at, _)| address_len(&text[at..]) > 0)
}

/// `text` as it may leave this PC, with every address in it replaced.
pub(crate) fn mask_addresses(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(c) = rest.chars().next() {
        let address = address_len(rest);
        let len = if !out.ends_with(|c: char| c.is_ascii_alphanumeric()) && starts_with_guid(rest) {
            36
        } else if address > 0 {
            out.push('…');
            rest = &rest[address..];
            continue;
        } else {
            c.len_utf8()
        };
        out.push_str(&rest[..len]);
        rest = &rest[len..];
    }
    out
}

fn public_key_of_with(salt: &[u8; 32], key: &str) -> String {
    let kind = match key.strip_prefix("id:").map(|rest| rest.rsplit_once(':').unwrap_or((rest, "Device"))) {
        Some((id, _)) if id == crate::devices::SYSTEM_BATTERY_ID || id.starts_with("receiver:") => return key.to_string(),
        Some((_, kind)) => kind,
        None if holds_address(key) => "Device",
        None => return key.to_string(),
    };
    let hash = hex(&crate::webhook::hmac_sha256(salt, key.as_bytes())[..8]);
    format!("id:h{hash}:{kind}")
}

/// `key` as it may leave this PC. The last part of an `id:` key is the kind of
/// device (`Mouse`), never a name, and stays readable. The other keys are
/// spelled from the device's name and stay as they are, unless that name holds
/// an address. This PC's own battery has the same id on every PC and keeps it,
/// and a receiver keeps its own, which holds only hashes
/// (`devices::wireless_inventory`).
pub(crate) fn public_key_of(key: &str) -> String {
    public_key_of_with(&stored().0, key)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use std::cell::RefCell;
    use std::sync::Mutex;

    /// Whether `text` holds a device address: exactly 12 hex digits in a row,
    /// or six pairs separated by `:` or `-`.
    pub(crate) fn has_address(text: &str) -> bool {
        let runs = text.split(|c: char| !c.is_ascii_hexdigit()).any(|run| run.len() == 12);
        let pairs = text.as_bytes().windows(17).any(|w| {
            w.iter().enumerate().all(|(i, b)| if i % 3 == 2 { matches!(b, b':' | b'-') } else { b.is_ascii_hexdigit() })
        });
        runs || pairs
    }

    #[test]
    fn addresses_are_recognised() {
        for text in ["x aabbccddeeff", "Dev_A1B2C3D4E5F6#1", "LE00:11:22:33:44:55", "aa-bb-cc-dd-ee-ff"] {
            assert!(has_address(text), "{text}");
        }
        for text in ["id:h0123456789abcdef:Mouse", "046d:c54d", "00 11 22 33 44 55", "aabbccddeef"] {
            assert!(!has_address(text), "{text}");
        }
    }

    /// `text` without what may separate the digits of an address, to look for
    /// the digits themselves in.
    pub(crate) fn squeezed(text: &str) -> String {
        text.to_ascii_lowercase().replace([':', '-', '_', ' '], "")
    }

    #[test]
    fn an_address_never_leaves_in_an_id() {
        let key = "id:bluetooth:aabbccddeeff:Mouse";
        let public = public_key_of_with(&[7; 32], key);
        assert!(public.starts_with("id:h") && public.ends_with(":Mouse"), "{public}");
        assert_eq!(public.len(), "id:h".len() + 16 + ":Mouse".len());
        assert!(!has_address(&public) && !public.contains("aabbccddeeff"), "{public}");
        assert_eq!(public, public_key_of_with(&[7; 32], key), "stable");
        assert_ne!(public, public_key_of_with(&[8; 32], key), "another install");
        let endpoint = public_key_of_with(&[7; 32], "id:bluetoothle#bluetoothle00:11:22:33:44:55-aa:bb:cc:dd:ee:ff:Headset");
        assert!(endpoint.starts_with("id:h") && endpoint.ends_with(":Headset"), "{endpoint}");
        let digits = squeezed(&endpoint);
        assert!(!digits.contains("001122334455") && !digits.contains("aabbccddeeff"), "{endpoint}");
        for key in ["model:logitech:pro x2", "hardware:046d:c54d:Mouse:receiver"] {
            assert_eq!(public_key_of_with(&[7; 32], key), key);
        }
    }

    #[test]
    fn the_own_battery_keeps_its_id() {
        let key = format!("id:{}:Device", crate::devices::SYSTEM_BATTERY_ID);
        assert_eq!(public_key_of_with(&[7; 32], &key), "id:windows-system-battery:Device");
        assert!(public_key_of_with(&[7; 32], "id:windows-system-battery2:Device").starts_with("id:h"));
    }

    #[test]
    fn a_key_spelled_from_a_name_with_an_address_is_hashed_whole() {
        for key in [
            "model:device:mouse001122334455",
            "model:device:bluetooth001122334455",
            "hardware:0000:0000:Device:bluetooth 00:11:22:33:44:55",
            "hardware:0000:0000:Device:pad 00-11-22-33-44-55",
        ] {
            let public = public_key_of_with(&[7; 32], key);
            assert!(public.starts_with("id:h") && public.ends_with(":Device"), "{public}");
            assert!(!squeezed(&public).contains("001122334455"), "{public}");
        }
    }

    #[test]
    fn an_address_in_a_name_is_masked() {
        for (name, masked) in [
            ("Bluetooth 00:11:22:33:44:55", "Bluetooth …"),
            ("Pad 00-11-22-AA-bb-CC (2)", "Pad … (2)"),
            ("BTHLE\\Dev_a1b2c3d4e5f6", "BTHLE\\Dev_…"),
            ("Pad 2024-aabbccddeeff", "Pad 2024-…"),
            ("LE00:11:22:33:44:55-aa:bb:cc:dd:ee:ff é", "LE…-… é"),
            ("Mouse001122334455", "Mous…"),
            ("x0000110b-0000-1000-8000-00805f9b34fb", "x0000110b-0000-1000-8000-…"),
        ] {
            assert_eq!(mask_addresses(name), masked);
            assert!(holds_address(name), "{name}");
        }
        for text in [
            "BTHENUM\\{0000110b-0000-1000-8000-00805f9b34fb}_VID&0001005d",
            "046d:c54d ff00",
            "VID_046D&PID_C54D&MI_01&Col02",
            "05 01 09 02 A1 01 85 03",
            "Ada's Buds",
            "",
        ] {
            assert_eq!(mask_addresses(text), text);
        }
    }

    #[test]
    fn no_shipped_product_name_is_taken_for_an_address() {
        use crate::devices::{Brand, DeviceReading};
        use serde_json::Value;
        fn names(value: &Value, out: &mut Vec<String>) {
            match value {
                Value::Object(map) => {
                    for (key, value) in map {
                        match value {
                            Value::String(name) if key == "name" || key == "model" => out.push(name.clone()),
                            Value::Array(list) if key == "exactNames" => out.extend(list.iter().filter_map(Value::as_str).map(String::from)),
                            _ => names(value, out),
                        }
                    }
                }
                Value::Array(list) => list.iter().for_each(|value| names(value, out)),
                _ => {}
            }
        }
        let mut all = Vec::new();
        for text in [
            include_str!("../../public/device-catalog.json"),
            include_str!("../../public/product-images.json"),
            include_str!("../../catalog/device-locations.json"),
        ] {
            names(&serde_json::from_str(text).unwrap(), &mut all);
        }
        assert!(all.len() > 100, "{}", all.len());
        for name in all {
            assert_eq!(mask_addresses(&name), name);
            let device = DeviceReading::ok(Brand::classify("", &name), &name, "2.4 GHz", 50, false);
            let key = crate::history::charge_history_key(&device, std::slice::from_ref(&device));
            assert_eq!(public_key_of(&key), key, "{name}");
        }
    }

    const FRESH: [u8; 32] = [1; 32];

    /// `load` on a store that is one cell, and how many lines it logged.
    fn load_from(store: &RefCell<Option<String>>, fresh: [u8; 32]) -> (([u8; 32], bool), usize) {
        let lines = RefCell::new(0);
        let found = load(
            || Ok(store.borrow().clone()),
            |text| {
                *store.borrow_mut() = Some(text.to_string());
                Ok(())
            },
            fresh,
            |_| *lines.borrow_mut() += 1,
        );
        (found, lines.into_inner())
    }

    #[test]
    fn the_salt_is_made_once_and_a_damaged_one_is_replaced() {
        let store = RefCell::new(None);
        assert_eq!(load_from(&store, FRESH), ((FRESH, true), 0));
        assert_eq!(load_from(&store, [2; 32]), ((FRESH, false), 0), "kept");
        for damaged in ["", "zz", &"g".repeat(64), &format!("{}é", &hex(&FRESH)[2..])] {
            let store = RefCell::new(Some(damaged.to_string()));
            assert_eq!(load_from(&store, FRESH), ((FRESH, false), 0), "{damaged}");
            assert_eq!(store.into_inner(), Some(hex(&FRESH)), "{damaged}");
        }
    }

    #[test]
    fn a_store_that_refuses_leaves_a_salt_for_this_process_and_one_line() {
        let lines = RefCell::new(Vec::new());
        let log = |line: &str| lines.borrow_mut().push(line.to_string());
        assert_eq!(load(|| Ok(None), |_| Err("refused".into()), FRESH, log), (FRESH, false));
        let lines = lines.into_inner();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].contains("refused") && !lines[0].contains(&hex(&FRESH)), "{lines:?}");
    }

    #[test]
    fn an_entry_that_cannot_be_read_is_not_written_over() {
        let lines = RefCell::new(0);
        let write = |_: &str| -> Result<(), String> { panic!("written over") };
        assert_eq!(load(|| Err("no logon session".into()), write, FRESH, |_| *lines.borrow_mut() += 1), (FRESH, false));
        assert_eq!(lines.into_inner(), 1);
    }

    #[test]
    fn what_another_copy_stored_wins() {
        let reads = RefCell::new(vec![Some(hex(&[3; 32])), None]);
        assert_eq!(load(|| Ok(reads.borrow_mut().pop().unwrap()), |_| Ok(()), FRESH, |_| ()), ([3; 32], false), "not the first one");
    }

    #[cfg(windows)]
    #[test]
    fn two_copies_started_together_end_up_with_one_salt() {
        let store = Mutex::new(None::<String>);
        let start = |salt: u8| {
            let slow_read = || {
                let found = store.lock().unwrap().clone();
                std::thread::sleep(std::time::Duration::from_millis(30));
                Ok(found)
            };
            let write = |text: &str| {
                // The second copy to write comes well after the first has read back.
                std::thread::sleep(std::time::Duration::from_millis(u64::from(salt) * 60));
                *store.lock().unwrap() = Some(text.to_string());
                Ok(())
            };
            alone(windows::core::w!("Local\\BatteryHubPublicIdSaltTest"), || load(slow_read, write, [salt; 32], |_| ()))
        };
        let (a, b) = std::thread::scope(|scope| {
            let other = scope.spawn(|| start(2));
            (start(1), other.join().unwrap())
        });
        assert_eq!(a.0, b.0);
        assert!(a.1 != b.1, "one of them made it");
    }

    #[test]
    fn a_new_salt_is_random() {
        assert_ne!(random(), random());
        assert_ne!(random(), [0; 32]);
    }
}
