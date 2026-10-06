// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Toasts and their sounds: low battery, charge complete, a device connecting
//! and a new version being available.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;

use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::charge::{full_can_rearm, full_pending_is_recent};
use crate::devices::{DeviceReading, DeviceSnapshot};
use crate::history::{charge_history_key, device_state_key};
use crate::{devices, now_ms, updater, Shared};

/// Per-device low-battery threshold (exclusive: notify when percent < this).
const LOW_BATTERY_THRESHOLD: u8 = 20;
/// Confirm a low level on a second completed poll before alerting.
const LOW_BATTERY_CONFIRMATIONS: u8 = 2;

/// Sounds the user supplied, kept beside the settings so they survive an
/// upgrade, and named plainly because a person may well go looking for them.
///
/// The two events are worth telling apart by ear: one says a cable can come
/// out, the other says a device is about to stop working.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum SoundKind {
    Full,
    Low,
}

impl SoundKind {
    fn file_name(self) -> &'static str {
        match self {
            SoundKind::Full => "notification-full.wav",
            SoundKind::Low => "notification-low.wav",
        }
    }
}

/// Enough for any notification chime, and small enough that a wrong file
/// cannot fill the disk: a WAV this size is over a minute of CD audio.
pub(crate) const SOUND_FILE_MAX: usize = 5 * 1024 * 1024;

/// Windows' own notification chime. The name is the bare one the toast builder
/// parses — an `ms-winsoundevent:` URI does not match and is silently dropped.
/// Naming no sound at all is not the same thing: a toast built without one is
/// emitted with `<audio silent="true" />`, which is how the sound switch in
/// settings turns toasts quiet without hiding them.
const NOTIFICATION_SOUND: &str = "Default";

#[derive(Default)]
pub(crate) struct LowBatteryAlert {
    consecutive: u8,
    notified: bool,
}

/// A failed read must not re-arm an already delivered warning. Only a valid
/// reading above the threshold proves that the battery recovered.
fn low_battery_due(alert: &mut LowBatteryAlert, reading: Option<u8>) -> bool {
    match reading {
        Some(percent) if percent >= LOW_BATTERY_THRESHOLD => {
            alert.consecutive = 0;
            alert.notified = false;
            false
        }
        Some(_) => {
            alert.consecutive = alert.consecutive.saturating_add(1);
            if alert.consecutive >= LOW_BATTERY_CONFIRMATIONS && !alert.notified {
                alert.notified = true;
                true
            } else {
                false
            }
        }
        None => {
            alert.consecutive = 0;
            false
        }
    }
}

/// Receivers have no battery of their own; generic receiver labels are also
/// the source of phantom 1% HID readings.
pub(crate) fn can_alert_for(device: &DeviceReading) -> bool {
    if !device.ok || device.unverified || device.receiver_only {
        return false;
    }
    let product = device.product.to_ascii_lowercase();
    !product.contains("receiver") && !product.contains("dongle")
}

/// Tell Windows who `com.axthrowa.battery-hub` is.
///
/// Toasts are addressed by AppUserModelID, and an unpackaged app has to say
/// what its own ID stands for or the shell drops every notification without a
/// word — no error reaches the caller, the toast simply never appears. The
/// display name and icon here are what shows in Settings → Notifications, so
/// the user can find the app and turn it on.
#[cfg(windows)]
pub(crate) fn register_toast_identity(app: &AppHandle) {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "advapi32")]
    unsafe extern "system" {
        fn RegSetKeyValueW(
            key: isize,
            sub_key: *const u16,
            value: *const u16,
            kind: u32,
            data: *const core::ffi::c_void,
            bytes: u32,
        ) -> i32;
    }
    const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
    const REG_SZ: u32 = 1;

    fn wide(text: &str) -> Vec<u16> {
        std::ffi::OsStr::new(text)
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }

    let identifier = app.config().identifier.clone();
    let sub_key = wide(&format!("Software\\Classes\\AppUserModelId\\{identifier}"));
    let icon = std::env::current_exe()
        .map(|exe| format!("{},0", exe.display()))
        .unwrap_or_default();

    for (name, value) in [("DisplayName", "Battery Hub"), ("IconUri", icon.as_str())] {
        if value.is_empty() {
            continue;
        }
        let name = wide(name);
        let data = wide(value);
        let status = unsafe {
            RegSetKeyValueW(
                HKEY_CURRENT_USER,
                sub_key.as_ptr(),
                name.as_ptr(),
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        };
        if status != 0 {
            eprintln!("toast identity: writing {status} failed");
        }
    }
}

pub(crate) fn sound_file_path(kind: SoundKind) -> Option<std::path::PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(std::path::PathBuf::from)?;
    let dir = base.join("Battery Hub");
    let _ = std::fs::create_dir_all(&dir);
    Some(dir.join(kind.file_name()))
}

/// Play a chosen sound file, if there is one, and say whether it was played.
///
/// Windows' toast XML can only name sounds the shell already knows, and a file
/// on disk is not one of them for an app that is not packaged: pointing a toast
/// at a path leaves it silent, without an error. So the toast is raised silent
/// on purpose and the file is played beside it, which from the other side of
/// the speakers is the same notification either way.
#[cfg(windows)]
fn play_sound_file(kind: SoundKind) -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
    }
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;

    let Some(path) = sound_file_path(kind).filter(|p| p.is_file()) else {
        return false;
    };
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // Asynchronous on purpose: a poll thread must not wait on a speaker.
    unsafe { PlaySoundW(wide.as_ptr(), 0, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) != 0 }
}

#[cfg(not(windows))]
fn play_sound_file(_kind: SoundKind) -> bool {
    false
}

/// Give a toast its sound, whichever kind is in force.
///
/// A chosen file is played here and the toast is left silent; otherwise the
/// toast carries Windows' own chime. Either way the caller just builds and
/// shows it.
pub(crate) fn with_sound<R: tauri::Runtime>(
    shared: &Shared,
    builder: tauri_plugin_notification::NotificationBuilder<R>,
    kind: SoundKind,
) -> tauri_plugin_notification::NotificationBuilder<R> {
    if !shared.notify_sound.load(Ordering::Relaxed) {
        return builder;
    }
    if play_sound_file(kind) {
        return builder;
    }
    builder.sound(NOTIFICATION_SOUND)
}

/// How long a device has to have been gone for its return to be announced.
/// Mice and keyboards drop off the radio whenever they sleep and come back on
/// the next touch, even after a long lunch; that is not a connection. A
/// headset switched on in the morning, or a device away for hours, is.
const RECONNECT_QUIET_MS: u64 = 2 * 60 * 60 * 1000;

/// Devices in `online` that were not seen within the quiet window, recording
/// every reading as seen. A device moving between its cable and its dongle
/// keeps one key, so plugging it in to charge is not a new connection either.
pub(crate) fn newly_connected<'a>(
    last_seen: &mut HashMap<String, u64>,
    online: &'a [DeviceReading],
    now: u64,
) -> Vec<&'a DeviceReading> {
    let mut fresh = Vec::new();
    for device in online {
        let key = charge_history_key(device, online);
        let returning = last_seen
            .get(&key)
            .is_some_and(|seen| now.saturating_sub(*seen) < RECONNECT_QUIET_MS);
        if !returning && !fresh.iter().any(|d: &&DeviceReading| charge_history_key(d, online) == key) {
            fresh.push(device);
        }
        last_seen.insert(key, now);
    }
    fresh
}

pub(crate) fn notify_connected(app: &AppHandle, shared: &Shared, devices: &[&DeviceReading]) {
    let tr = shared.locale.lock().unwrap().starts_with("tr");
    let summary = devices
        .iter()
        .map(|device| device.tray_line())
        .collect::<Vec<_>>()
        .join(", ");
    let (title, body) = if tr {
        ("Cihaz bağlandı".to_string(), summary)
    } else {
        ("Device connected".to_string(), summary)
    };
    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        eprintln!("notification failed: {err}");
    }
}

/// Warn once after two consecutive low readings, and again only after a valid
/// reading proves recovery. A missing/faulty poll cannot re-arm the warning.
pub(crate) fn notify_low_battery(app: &AppHandle, shared: &Shared, snapshot: &DeviceSnapshot) {
    let tr = shared.locale.lock().unwrap().starts_with("tr");
    let mut alerts = shared.low_battery_alerts.lock().unwrap();
    let mut seen = HashSet::new();
    for device in &snapshot.devices {
        let key = device_state_key(device);
        seen.insert(key.clone());
        let percent = device.percent.filter(|_| can_alert_for(device));
        if !low_battery_due(alerts.entry(key.clone()).or_default(), percent) {
            continue;
        }
        if notification_status(app.clone()) == "disabled" {
            // Windows accepted-but-hidden toasts must not consume the one
            // warning this low battery is entitled to. Retry when enabled.
            if let Some(alert) = alerts.get_mut(&key) {
                alert.notified = false;
            }
            continue;
        }
        let Some(percent) = percent else {
            continue;
        };
        let level = device.level_text().unwrap_or_else(|| format!("%{percent}"));
        let product = device.display_name();
        let (title, body) = if tr {
            (
                "Düşük pil",
                format!("{product} pil seviyesi {level} seviyesinde"),
            )
        } else {
            ("Low battery", format!("{product} battery is at {}%", level.trim_start_matches('%')))
        };
        let toast = with_sound(
            shared,
            app.notification().builder().title(title).body(&body),
            SoundKind::Low,
        );
        match toast.show() {
            Ok(()) => devices::diagnostics::emit_line(&format!("[notify] sent: {body}")),
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[notify] FAILED: {body} — {err}"));
                if let Some(alert) = alerts.get_mut(&key) {
                    alert.notified = false;
                }
            }
        }
    }
    for (key, alert) in alerts.iter_mut() {
        if !seen.contains(key) {
            low_battery_due(alert, None);
        }
    }
}

/// Query the shell's effective setting for this app. `show()` succeeding only
/// means Windows accepted a toast; it does not mean banners are enabled.
#[tauri::command]
pub(crate) fn notification_status(app: AppHandle) -> String {
    #[cfg(windows)]
    {
        use windows::core::HSTRING;
        use windows::UI::Notifications::{NotificationSetting, ToastNotificationManager};

        let id = HSTRING::from(app.config().identifier.as_str());
        match ToastNotificationManager::CreateToastNotifierWithId(&id)
            .and_then(|notifier| notifier.Setting())
        {
            Ok(NotificationSetting::Enabled) => "enabled".to_string(),
            Ok(_) => "disabled".to_string(),
            Err(err) => {
                devices::diagnostics::emit_line(&format!(
                    "[notify] Windows notification setting unavailable: {err}"
                ));
                "unknown".to_string()
            }
        }
    }
    #[cfg(not(windows))]
    {
        let _ = app;
        "unknown".to_string()
    }
}

/// Fires once per endpoint when its charge completes, and again only after it
/// has been used enough to need another one. Audible on purpose: the point is
/// to say the cable can come out without anyone watching the panel for it.
pub(crate) fn notify_full_charge(
    app: &AppHandle,
    shared: &Shared,
    snapshot: &DeviceSnapshot,
    finished: &[String],
) {
    let tr = shared.locale.lock().unwrap().starts_with("tr");
    let mut notified = shared.full_charge_notified.lock().unwrap();
    let mut pending = shared.full_charge_pending.lock().unwrap();
    let now = now_ms();

    // Anything charging again, or run down since, may announce itself afresh.
    for device in &snapshot.devices {
        let key = charge_history_key(device, &snapshot.devices);
        let draining = full_can_rearm(device.percent, device.charging, finished.contains(&key))
            && can_alert_for(device);
        // An unplug can instantly lower a voltage-based gauge below 95%.
        // That is the same completed charge, not permission to send it twice.
        if draining {
            notified.remove(&key);
        }
    }

    for key in finished {
        pending.entry(key.clone()).or_insert(now);
    }
    pending.retain(|_, since| full_pending_is_recent(*since, now));
    if pending.is_empty() || notification_status(app.clone()) == "disabled" {
        return;
    }

    for key in pending.keys().cloned().collect::<Vec<_>>() {
        let Some(device) = snapshot
            .devices
            .iter()
            .find(|d| charge_history_key(d, &snapshot.devices) == key && can_alert_for(d))
        else {
            continue;
        };
        if !notified.insert(key.clone()) {
            pending.remove(&key);
            continue;
        }
        let product = device.display_name();
        let (title, body) = if tr {
            ("Şarj tamamlandı".to_string(), format!("{product} tam dolu"))
        } else {
            (
                "Charging complete".to_string(),
                format!("{product} is fully charged"),
            )
        };
        let toast = with_sound(
            shared,
            app.notification().builder().title(title).body(&body),
            SoundKind::Full,
        );
        match toast.show() {
            Ok(()) => {
                pending.remove(&key);
                devices::diagnostics::emit_line(&format!("[notify] sent: {body}"));
            }
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[notify] FAILED: {body} — {err}"));
                notified.remove(&key);
            }
        }
    }
}

pub(crate) fn announce_update(app: &AppHandle, update: &updater::UpdateInfo) {
    let tr = app
        .try_state::<Arc<Shared>>()
        .map(|shared| {
            shared
                .locale
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .starts_with("tr")
        })
        .unwrap_or(true);
    let (title, body) = if tr {
        (
            "Güncelleme var".to_string(),
            format!("Battery Hub {} hazır. Ayarlar > Genel'den kurabilirsin.", update.version),
        )
    } else {
        (
            "Update available".to_string(),
            format!("Battery Hub {} is ready. Install it from Settings > General.", update.version),
        )
    };
    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        devices::diagnostics::emit_line(&format!("[update] notification failed: {err}"));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_battery_requires_two_consecutive_readings_and_real_recovery() {
        let mut alert = LowBatteryAlert::default();
        assert!(!low_battery_due(&mut alert, Some(1)));
        assert!(!low_battery_due(&mut alert, None)); // one-poll ghost
        assert!(!low_battery_due(&mut alert, Some(19)));
        assert!(low_battery_due(&mut alert, Some(18)));
        assert!(!low_battery_due(&mut alert, None)); // missing does not re-arm
        assert!(!low_battery_due(&mut alert, Some(18)));
        assert!(!low_battery_due(&mut alert, Some(18)));
        assert!(!low_battery_due(&mut alert, Some(20)));
        assert!(!low_battery_due(&mut alert, Some(19)));
        assert!(low_battery_due(&mut alert, Some(19)));
    }

    #[test]
    fn receiver_and_unverified_readings_do_not_alert() {
        let brand = devices::Brand::new("Logitech");
        let receiver = DeviceReading::ok(brand.clone(), "USB Receiver", "2.4 GHz", 1, false);
        assert!(!can_alert_for(&receiver));
        let mut mouse = DeviceReading::ok(brand, "PRO X2", "2.4 GHz", 1, false);
        assert!(can_alert_for(&mouse));
        mouse.unverified = true;
        assert!(!can_alert_for(&mouse));
    }

    #[test]
    fn waking_from_sleep_is_not_a_new_connection() {
        let brand = devices::Brand::new("Logitech");
        let mouse = DeviceReading::ok(brand.clone(), "PRO X2", "2.4 GHz", 90, false)
            .identified_as("receiver:1", "Logitech", "PRO X2");
        let mut seen = HashMap::new();
        let start = 1_000_000;

        // First sight in a session is announced once.
        assert_eq!(newly_connected(&mut seen, std::slice::from_ref(&mouse), start).len(), 1);
        // Asleep for ten minutes, then back: silent.
        assert!(newly_connected(&mut seen, std::slice::from_ref(&mouse), start + 10 * 60 * 1000).is_empty());
        // Back on the cable to charge: the same model, still silent.
        let wired = DeviceReading::ok(brand, "PRO X2", "USB", 90, true).identified_as("usb:cable", "Logitech", "PRO X2");
        assert!(newly_connected(&mut seen, std::slice::from_ref(&wired), start + 11 * 60 * 1000).is_empty());
        // Gone for longer than the quiet window: announced again.
        let later = start + 11 * 60 * 1000 + RECONNECT_QUIET_MS + 1;
        assert_eq!(newly_connected(&mut seen, std::slice::from_ref(&mouse), later).len(), 1);
    }
}
