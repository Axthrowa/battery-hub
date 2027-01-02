// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Toasts and their sounds: low battery, charge complete, a device connecting
//! and a new version being available.

use std::collections::{HashMap, HashSet};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tauri::{AppHandle, Manager};
use tauri_plugin_notification::NotificationExt;

use crate::charge::{full_can_rearm, full_pending_is_recent};
use crate::devices::{DeviceKind, DeviceReading, DeviceSnapshot};
use crate::history::{charge_history_key, device_state_key, CardKeys};
use crate::{devices, now_ms, updater, LockExt, Shared};

/// Confirm a low level on a second completed poll before alerting.
const LOW_BATTERY_CONFIRMATIONS: u8 = 2;

/// Where "low" starts for a kind of device, unless the user set its own level
/// (exclusive: a warning comes below it). A mouse dies mid-game and is
/// recharged in minutes, so it warns early; a headset's last tenth is still
/// an evening of use.
pub(crate) fn default_low_threshold(kind: DeviceKind) -> u8 {
    match kind {
        DeviceKind::Mouse | DeviceKind::Device => 20,
        DeviceKind::Keyboard | DeviceKind::Gamepad => 15,
        DeviceKind::Headset | DeviceKind::Speaker => 10,
    }
}

/// The level this device warns below: the user's own for it, or its kind's.
pub(crate) fn low_threshold(shared: &Shared, device: &DeviceReading, history_key: &str) -> u8 {
    shared
        .alerts
        .locked()
        .device_thresholds
        .get(history_key)
        .copied()
        .filter(|level| (1..=90).contains(level))
        .unwrap_or_else(|| default_low_threshold(device.kind))
}

/// The alert choices in Settings, mirrored here because the tray raises the
/// toasts with the window closed. Missing fields keep their defaults, so a
/// settings file from an older version reads as it did.
#[derive(Debug, Clone, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct AlertSettings {
    pub(crate) notify_full: bool,
    pub(crate) notify_eighty: bool,
    pub(crate) charge_reminder: bool,
    /// By history key; see `charge_history_key`.
    pub(crate) device_thresholds: HashMap<String, u8>,
    /// A Windows sound by name (see `SYSTEM_SOUNDS`), for each event.
    pub(crate) sound_system_full: Option<String>,
    pub(crate) sound_system_low: Option<String>,
    /// Hold back toasts while a full-screen game or presentation runs.
    pub(crate) game_mode: bool,
    /// "off", "ntfy" or "pushover"; the secrets live in Credential Manager.
    pub(crate) push_channel: String,
    pub(crate) ntfy_server: String,
    /// Which alerts also go to the phone.
    pub(crate) push_low: bool,
    pub(crate) push_full: bool,
    pub(crate) push_reminder: bool,
    /// Devices hidden in the panel: card identity to history key. A hidden
    /// device is left out of the tray icon, the tooltip and every alert.
    pub(crate) hidden_devices: HashMap<String, String>,
    /// Nothing leaves this PC (see `net`).
    pub(crate) offline: bool,
    /// Webhook events: "eighty", "full", "low", "connected", "disconnected".
    /// Empty in an older settings file, which has only `webhook_trigger`.
    pub(crate) webhook_events: Vec<String>,
    /// "single", "pinned" or "all" (see `tray::device_icons`).
    pub(crate) tray_icons: String,
    /// Card identities (`hud::identity`) of the pinned devices.
    pub(crate) pinned_devices: Vec<String>,
    /// Keep a device's icon while it is disconnected.
    pub(crate) tray_keep_offline: bool,
    /// A sound per device, by history key: a Windows sound name (see
    /// `SYSTEM_SOUNDS`) or "silent". Wins over the per-event choice.
    pub(crate) device_sounds: HashMap<String, String>,
    /// Devices whose toasts and phone alerts the user switched off, by history
    /// key. They stay in the tray, the API, MQTT and webhooks.
    pub(crate) muted_devices: Vec<String>,
    /// Quiet hours, as minutes after local midnight; toasts still show but
    /// make no sound. `from > to` runs over midnight.
    pub(crate) quiet_from: Option<u16>,
    pub(crate) quiet_to: Option<u16>,
    /// MQTT broker for Home Assistant discovery (`mqtt`); "" is off.
    pub(crate) mqtt_host: String,
    /// 0 means 1883, or 8883 with TLS.
    pub(crate) mqtt_port: u16,
    pub(crate) mqtt_tls: bool,
    pub(crate) mqtt_user: String,
    /// A smart-plug or home-automation address told about charge events,
    /// and which event: "off", "eighty" or "full". See `webhook`.
    pub(crate) webhook_trigger: String,
}

impl AlertSettings {
    pub(crate) fn hides(&self, history_key: &str) -> bool {
        !history_key.is_empty() && self.hidden_devices.values().any(|key| key == history_key)
    }
    pub(crate) fn mutes(&self, history_key: &str) -> bool {
        !history_key.is_empty() && self.muted_devices.iter().any(|key| key == history_key)
    }

    /// Carry a device's own choices over to its new keys. The dashboard does the
    /// same to the stored ones (`src/lib/cardKeys.ts`), but it may not be open.
    pub(crate) fn rename(&mut self, from: &CardKeys, to: &CardKeys) {
        if let Some(level) = self.device_thresholds.remove(&from.history_key) {
            self.device_thresholds.entry(to.history_key.clone()).or_insert(level);
        }
        if let Some(sound) = self.device_sounds.remove(&from.history_key) {
            self.device_sounds.entry(to.history_key.clone()).or_insert(sound);
        }
        for key in self.muted_devices.iter_mut().chain(self.hidden_devices.values_mut()) {
            if *key == from.history_key {
                key.clone_from(&to.history_key);
            }
        }
        for card in self.pinned_devices.iter_mut().filter(|card| **card == from.identity) {
            card.clone_from(&to.identity);
        }
    }
}

/// Whether the user hid this device. Uses the key the history pass gave it,
/// so a pair of twins can be told apart.
pub(crate) fn is_hidden(shared: &Shared, device: &DeviceReading, snapshot: &[DeviceReading]) -> bool {
    let alerts = shared.alerts.locked();
    if alerts.hidden_devices.is_empty() {
        return false;
    }
    match &device.history_key {
        Some(key) => alerts.hides(key),
        None => alerts.hides(&charge_history_key(device, snapshot)),
    }
}

/// Whether the user switched this device's alerts off.
pub(crate) fn is_muted(shared: &Shared, device: &DeviceReading, snapshot: &[DeviceReading]) -> bool {
    let alerts = shared.alerts.locked();
    if alerts.muted_devices.is_empty() {
        return false;
    }
    match &device.history_key {
        Some(key) => alerts.mutes(key),
        None => alerts.mutes(&charge_history_key(device, snapshot)),
    }
}

/// The snapshot as the tray shows it: without the devices the user hid.
pub(crate) fn shown(shared: &Shared, snapshot: &DeviceSnapshot) -> DeviceSnapshot {
    let mut shown = snapshot.clone();
    shown.devices.retain(|device| !is_hidden(shared, device, &snapshot.devices));
    shown.online.retain(|device| !is_hidden(shared, device, &snapshot.devices));
    shown
}

impl Default for AlertSettings {
    fn default() -> Self {
        Self {
            notify_full: true,
            notify_eighty: false,
            charge_reminder: true,
            device_thresholds: HashMap::new(),
            sound_system_full: None,
            sound_system_low: None,
            game_mode: true,
            push_channel: "off".into(),
            ntfy_server: crate::push::DEFAULT_NTFY_SERVER.into(),
            push_low: true,
            push_full: false,
            push_reminder: true,
            hidden_devices: HashMap::new(),
            offline: false,
            webhook_events: Vec::new(),
            tray_icons: "single".into(),
            pinned_devices: Vec::new(),
            tray_keep_offline: false,
            webhook_trigger: "off".into(),
            device_sounds: HashMap::new(),
            muted_devices: Vec::new(),
            mqtt_host: String::new(),
            mqtt_port: 0,
            mqtt_tls: false,
            mqtt_user: String::new(),
            quiet_from: None,
            quiet_to: None,
        }
    }
}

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
    /// The quiet in-game warning at `CRITICAL_LEVEL` was given.
    critical: bool,
    /// This discharge's low warning went to the phone. Kept apart from the
    /// toast, which is retried while Windows hides it; the phone is not.
    pushed: bool,
    /// This discharge's webhook was sent. Apart from the rest, since a mute, a
    /// game or a snooze holds back the toast and the phone, not the webhook.
    hooked: bool,
}

/// What one reading of a device sets off.
#[derive(Debug, Default, PartialEq, Eq)]
struct LowSteps {
    webhook: bool,
    /// The small silent warning a game or a snooze still lets through.
    critical: bool,
    /// The ordinary warning, on this PC and on the phone.
    warn: bool,
}

/// A "fully charged" that has not been shown yet.
pub(crate) struct FullWait {
    since_ms: u64,
    /// The phone was told; only the toast is still to come.
    pushed: bool,
}

/// The one level that interrupts a game: a device this low is about to stop.
pub(crate) const CRITICAL_LEVEL: u8 = 5;

/// Windows' own answer to "may I interrupt?": a full-screen Direct3D app, any
/// other full-screen app, or presentation mode. It is the same signal the
/// shell uses to hold its own toasts, so a borderless game that Windows does
/// not count as full screen is not counted here either.
#[cfg(windows)]
fn full_screen_busy() -> bool {
    #[link(name = "shell32")]
    unsafe extern "system" {
        fn SHQueryUserNotificationState(state: *mut i32) -> i32;
    }
    const QUNS_BUSY: i32 = 2;
    const QUNS_RUNNING_D3D_FULL_SCREEN: i32 = 3;
    const QUNS_PRESENTATION_MODE: i32 = 4;
    let mut state = 0;
    // SAFETY: `state` is a valid out-pointer.
    let answered = unsafe { SHQueryUserNotificationState(&mut state) } == 0;
    answered && matches!(state, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE)
}

#[cfg(not(windows))]
fn full_screen_busy() -> bool {
    false
}

/// Game mode is on and something is running full screen right now.
pub(crate) fn gaming(shared: &Shared) -> bool {
    shared.alerts.locked().game_mode && full_screen_busy()
}

/// Whether a low reading during a game earns the quiet critical warning, and
/// whether the ordinary warning must wait until the game ends.
fn in_game_low(alert: &mut LowBatteryAlert, percent: u8) -> bool {
    if percent <= CRITICAL_LEVEL && !alert.critical {
        alert.critical = true;
        true
    } else {
        false
    }
}

/// Points above the threshold that prove a battery recovered. A gauge that
/// hovers at the threshold would otherwise warn again at every swing.
const REARM_ABOVE: u8 = 5;

/// Notes a reading; true while enough of them in a row were low. A failed read
/// must not re-arm an already delivered warning, nor one just at the threshold.
fn confirm_low(alert: &mut LowBatteryAlert, reading: Option<u8>, threshold: u8) -> bool {
    match reading {
        Some(percent) if percent >= threshold.saturating_add(REARM_ABOVE).min(100) => {
            *alert = LowBatteryAlert::default();
            false
        }
        Some(percent) if percent >= threshold => {
            alert.consecutive = 0;
            false
        }
        Some(_) => {
            alert.consecutive = alert.consecutive.saturating_add(1);
            alert.consecutive >= LOW_BATTERY_CONFIRMATIONS
        }
        None => {
            alert.consecutive = 0;
            false
        }
    }
}

/// `held` is a game or a snooze: the ordinary warning waits for its end, and
/// only a device about to stop gets a word in.
fn low_steps(alert: &mut LowBatteryAlert, reading: Option<u8>, threshold: u8, muted: bool, held: bool) -> LowSteps {
    let confirmed = confirm_low(alert, reading, threshold);
    let mut steps = LowSteps { webhook: confirmed && !std::mem::replace(&mut alert.hooked, true), ..Default::default() };
    if muted {
        return steps;
    }
    if held {
        steps.critical = reading.is_some_and(|level| level < threshold && in_game_low(alert, level));
    } else {
        steps.warn = confirmed && !std::mem::replace(&mut alert.notified, true);
    }
    steps
}

/// What a finished charge that is still to be announced does now: `None` when
/// this charge already was, otherwise whether the phone is told. That happens
/// once, whatever Windows does with the toast.
fn full_push(key: &str, wait: &mut FullWait, notified: &mut HashSet<String>) -> Option<bool> {
    if wait.pushed {
        return Some(false);
    }
    if !notified.insert(key.to_string()) {
        return None;
    }
    wait.pushed = true;
    Some(true)
}

/// Receivers have no battery of their own; generic receiver labels are also
/// the source of phantom 1% HID readings.
pub(crate) fn can_alert_for(device: &DeviceReading) -> bool {
    if !device.ok || device.unverified || device.unasked || device.receiver_only {
        return false;
    }
    let product = device.product.to_ascii_lowercase();
    !product.contains("receiver") && !product.contains("dongle")
}

/// The level a low-battery warning may judge: none while the device charges,
/// since the cable is already in. Treated like a failed read, so a warning
/// already given is not repeated when it is unplugged still low.
fn alert_level(device: &DeviceReading) -> Option<u8> {
    device.percent.filter(|_| can_alert_for(device) && !device.charging)
}

/// On the cable and out of the low range: the next low is a new one, however
/// little was charged.
fn recharged(device: &DeviceReading, threshold: u8) -> bool {
    device.charging && can_alert_for(device) && device.percent.is_some_and(|level| level >= threshold)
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
        // SAFETY: `sub_key` and `name` are NUL-terminated wide strings; `data` is passed with its length in bytes.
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
    Some(crate::store::data_folder()?.join(kind.file_name()))
}

/// Play a chosen sound file, if there is one, and say whether it was played.
///
/// Windows' toast XML can only name sounds the shell already knows, and a file
/// on disk is not one of them for an app that is not packaged: pointing a toast
/// at a path leaves it silent, without an error. So the toast is raised silent
/// on purpose and the file is played beside it, which from the other side of
/// the speakers is the same notification either way.
/// Windows sounds offered for alerts: the ones that say "something needs
/// you" rather than "you logged on". Only those present on this machine are
/// listed, and only these names can be played, so a setting cannot point the
/// player anywhere else on disk.
const SYSTEM_SOUNDS: &[&str] = &[
    "Windows Battery Low",
    "Windows Battery Critical",
    "Windows Notify System Generic",
    "Windows Notify Messaging",
    "Windows Notify Calendar",
    "Windows Notify Email",
    "Windows Proximity Notification",
    "Windows Ding",
    "Windows Exclamation",
    "Windows Hardware Insert",
    "Alarm01",
    "Alarm02",
    "Alarm03",
    "Ring01",
    "chimes",
    "chord",
    "tada",
];

fn system_sound_path(name: &str) -> Option<std::path::PathBuf> {
    if !SYSTEM_SOUNDS.contains(&name) {
        return None;
    }
    let windows = std::env::var_os("SystemRoot").or_else(|| std::env::var_os("WINDIR"))?;
    let path = std::path::PathBuf::from(windows).join("Media").join(format!("{name}.wav"));
    path.is_file().then_some(path)
}

/// The Windows sounds this machine has, for the picker in Settings → Alerts.
pub(crate) fn system_sounds() -> Vec<String> {
    SYSTEM_SOUNDS
        .iter()
        .filter(|name| system_sound_path(name).is_some())
        .map(|name| name.to_string())
        .collect()
}

#[cfg(windows)]
fn play_wav(path: &std::path::Path) -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "winmm")]
    unsafe extern "system" {
        fn PlaySoundW(sound: *const u16, module: isize, flags: u32) -> i32;
    }
    const SND_ASYNC: u32 = 0x0001;
    const SND_NODEFAULT: u32 = 0x0002;
    const SND_FILENAME: u32 = 0x0002_0000;

    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // Asynchronous on purpose: a poll thread must not wait on a speaker.
    // SAFETY: `wide` is a NUL-terminated path that outlives the call.
    unsafe { PlaySoundW(wide.as_ptr(), 0, SND_FILENAME | SND_ASYNC | SND_NODEFAULT) != 0 }
}

#[cfg(not(windows))]
fn play_wav(_path: &std::path::Path) -> bool {
    false
}

/// The user's own file first, then the Windows sound chosen for this event.
fn play_sound_file(shared: &Shared, kind: SoundKind) -> bool {
    if let Some(path) = sound_file_path(kind).filter(|p| p.is_file()) {
        return play_wav(&path);
    }
    let chosen = {
        let alerts = shared.alerts.locked();
        match kind {
            SoundKind::Full => alerts.sound_system_full.clone(),
            SoundKind::Low => alerts.sound_system_low.clone(),
        }
    };
    chosen
        .and_then(|name| system_sound_path(&name))
        .is_some_and(|path| play_wav(&path))
}

/// Whether `now` (minutes after local midnight) is inside quiet hours.
fn in_quiet_hours(from: Option<u16>, to: Option<u16>, now: u16) -> bool {
    match (from, to) {
        (Some(from), Some(to)) if from != to => {
            if from < to {
                (from..to).contains(&now)
            } else {
                now >= from || now < to
            }
        }
        _ => false,
    }
}

fn quiet_now(shared: &Shared) -> bool {
    use chrono::Timelike;
    let now = chrono::Local::now();
    let minutes = (now.hour() * 60 + now.minute()) as u16;
    let alerts = shared.alerts.locked();
    in_quiet_hours(alerts.quiet_from, alerts.quiet_to, minutes)
}

/// What is left of a snooze. Not by the wall clock: setting that back would
/// keep the alerts away for longer than was asked.
fn snooze_left(until: Option<Instant>, now: Instant) -> Option<Duration> {
    until?.checked_duration_since(now).filter(|left| !left.is_zero())
}

/// Snooze: alert toasts wait; a device about to stop still gets the small
/// silent warning games get.
pub(crate) fn snoozed(shared: &Shared) -> bool {
    snooze_left(*shared.snooze_until.locked(), Instant::now()).is_some()
}

/// Alerts wait: a full-screen game, or a snooze.
pub(crate) fn held(shared: &Shared) -> bool {
    snoozed(shared) || gaming(shared)
}

/// `minutes` from now, at most a day; 0 ends the snooze. Returns the end.
#[tauri::command]
pub(crate) fn snooze_alerts(state: tauri::State<'_, std::sync::Arc<Shared>>, minutes: u32) -> u64 {
    let length = Duration::from_secs(u64::from(minutes.min(24 * 60)) * 60);
    *state.snooze_until.locked() = (minutes > 0).then(|| Instant::now() + length);
    snoozed_until(state)
}

/// When the snooze ends by the clock as it is now (ms since the epoch), or 0.
#[tauri::command]
pub(crate) fn snoozed_until(state: tauri::State<'_, std::sync::Arc<Shared>>) -> u64 {
    let left = snooze_left(*state.snooze_until.locked(), Instant::now());
    left.map_or(0, |left| now_ms() + left.as_millis() as u64)
}

/// Give a toast its sound, whichever kind is in force.
///
/// A chosen file or Windows sound is played here and the toast is left
/// silent; otherwise the toast carries Windows' own chime. Either way the caller just builds and
/// shows it.
pub(crate) fn with_sound<R: tauri::Runtime>(
    shared: &Shared,
    builder: tauri_plugin_notification::NotificationBuilder<R>,
    kind: SoundKind,
    device: Option<&str>,
) -> tauri_plugin_notification::NotificationBuilder<R> {
    if !shared.notify_sound.load(Ordering::Relaxed) || quiet_now(shared) {
        return builder;
    }
    let own = device.and_then(|key| shared.alerts.locked().device_sounds.get(key).cloned());
    match own.as_deref() {
        Some("silent") => return builder,
        Some(name) if system_sound_path(name).is_some_and(|path| play_wav(&path)) => return builder,
        _ => {}
    }
    if play_sound_file(shared, kind) {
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
    if held(shared) {
        return;
    }
    let lang = crate::i18n::Lang::of(&shared.locale.locked());
    let body = devices
        .iter()
        .map(|device| device.tray_line())
        .collect::<Vec<_>>()
        .join(", ");
    let title = lang.connected_title();
    if let Err(err) = app.notification().builder().title(title).body(body).show() {
        eprintln!("notification failed: {err}");
    }
}

/// Warn once after two consecutive low readings, and again only after a valid
/// reading proves recovery. A missing/faulty poll cannot re-arm the warning.
pub(crate) fn notify_low_battery(app: &AppHandle, shared: &Shared, snapshot: &DeviceSnapshot) {
    let lang = crate::i18n::Lang::of(&shared.locale.locked());
    let thresholds: Vec<u8> = snapshot
        .devices
        .iter()
        .map(|device| low_threshold(shared, device, &charge_history_key(device, &snapshot.devices)))
        .collect();
    let held = held(shared);
    let mut alerts = shared.low_battery_alerts.locked();
    let mut seen = HashSet::new();
    for (device, threshold) in snapshot.devices.iter().zip(thresholds) {
        let key = device_state_key(device);
        seen.insert(key.clone());
        let percent = alert_level(device);
        let alert = alerts.entry(key.clone()).or_default();
        if recharged(device, threshold) {
            *alert = LowBatteryAlert::default();
        }
        let steps = low_steps(alert, percent, threshold, is_muted(shared, device, &snapshot.devices), held);
        let Some(percent) = percent else {
            continue;
        };
        if steps.webhook {
            crate::webhook::fire(shared, crate::webhook::ChargeEvent::Low, device);
        }
        if steps.critical {
            show_critical(app, shared, device, percent);
        }
        if !steps.warn {
            continue;
        }
        let approximate = device.level_text().is_some_and(|text| text.starts_with('~'));
        let product = device.display_name();
        let (title, body) = lang.low(&product, &lang.level(percent, approximate));
        if !alert.pushed {
            alert.pushed = true;
            crate::push::send(shared, crate::push::PushEvent::Low, title, &body);
        }
        if notification_status(app.clone()) == "disabled" {
            // Windows accepted-but-hidden toasts must not consume the one
            // warning this low battery is entitled to. Retry when enabled.
            if let Some(alert) = alerts.get_mut(&key) {
                alert.notified = false;
            }
            continue;
        }
        let history_key = charge_history_key(device, &snapshot.devices);
        let toast = with_sound(
            shared,
            app.notification().builder().title(title).body(&body),
            SoundKind::Low,
            Some(&history_key),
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
            confirm_low(alert, None, 0);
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
    let lang = crate::i18n::Lang::of(&shared.locale.locked());
    let held = held(shared);
    let mut notified = shared.full_charge_notified.locked();
    let mut pending = shared.full_charge_pending.locked();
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
        if held && device.percent.is_some_and(|level| level >= crate::charge::FULL_ENOUGH) {
            if let Some(wait) = pending.get_mut(&key) {
                wait.since_ms = now;
            }
        }
    }

    for key in finished {
        pending.entry(key.clone()).or_insert(FullWait { since_ms: now, pushed: false });
    }
    pending.retain(|_, wait| full_pending_is_recent(wait.since_ms, now));
    if !shared.alerts.locked().notify_full {
        // Switched off: this charge is handled, not merely postponed until
        // the switch comes back on.
        for key in pending.drain().map(|(key, _)| key) {
            notified.insert(key);
        }
        return;
    }
    // A game holds the news back; the pending entry keeps it for a while.
    if pending.is_empty() || held {
        return;
    }

    let toasts = notification_status(app.clone()) != "disabled";
    for key in pending.keys().cloned().collect::<Vec<_>>() {
        let Some(device) = snapshot
            .devices
            .iter()
            .find(|d| charge_history_key(d, &snapshot.devices) == key && can_alert_for(d))
        else {
            continue;
        };
        let Some(push) = pending.get_mut(&key).and_then(|wait| full_push(&key, wait, &mut notified)) else {
            pending.remove(&key);
            continue;
        };
        let product = device.display_name();
        let (title, body) = lang.full(&product);
        if push {
            crate::push::send(shared, crate::push::PushEvent::Full, title, &body);
        }
        if !toasts {
            continue;
        }
        let toast = with_sound(
            shared,
            app.notification().builder().title(title).body(&body),
            SoundKind::Full,
            Some(&key),
        );
        match toast.show() {
            Ok(()) => {
                pending.remove(&key);
                devices::diagnostics::emit_line(&format!("[notify] sent: {body}"));
            }
            // Still pending, so the next poll tries the toast again.
            Err(err) => devices::diagnostics::emit_line(&format!("[notify] FAILED: {body} — {err}")),
        }
    }
}

/// Show one alert toast, with its sound, and log what happened to it.
fn show_alert(app: &AppHandle, shared: &Shared, device: &DeviceReading, title: &str, body: &str, kind: SoundKind) -> bool {
    if held(shared) || notification_status(app.clone()) == "disabled" {
        return false;
    }
    let toast = with_sound(
        shared,
        app.notification().builder().title(title).body(body),
        kind,
        device.history_key.as_deref(),
    );
    match toast.show() {
        Ok(()) => {
            devices::diagnostics::emit_line(&format!("[notify] sent: {body}"));
            true
        }
        Err(err) => {
            devices::diagnostics::emit_line(&format!("[notify] FAILED: {body} — {err}"));
            false
        }
    }
}

/// The in-game warning: no sound, a few words. A toast shown during a
/// full-screen game appears over it only as Windows allows, so it is kept to
/// what someone mid-match needs to read.
fn show_critical(app: &AppHandle, shared: &Shared, device: &DeviceReading, level: u8) {
    let product = device.display_name();
    let (title, body) = crate::i18n::Lang::of(&shared.locale.locked()).critical(&product, level);
    match app.notification().builder().title(title).body(&body).show() {
        Ok(()) => devices::diagnostics::emit_line(&format!("[notify] in-game: {body}")),
        Err(err) => devices::diagnostics::emit_line(&format!("[notify] in-game FAILED: {body} — {err}")),
    }
}

/// A charge that has climbed to 80%: past here a lithium cell ages faster,
/// so someone who wants it to last can take the cable out now.
pub(crate) fn notify_eighty(app: &AppHandle, shared: &Shared, device: &DeviceReading) {
    let product = device.display_name();
    let (title, body) = crate::i18n::Lang::of(&shared.locale.locked()).eighty(&product);
    show_alert(app, shared, device, &title, &body, SoundKind::Full);
}

/// The evening reminder: at this level the device will not get through
/// tomorrow's usual use with charge to spare. `expected` is that use, in
/// points, and is an estimate — the toast says so.
pub(crate) fn notify_charge_reminder(app: &AppHandle, shared: &Shared, device: &DeviceReading, expected: f32) {
    let product = device.display_name();
    let level = device.percent.unwrap_or(0);
    let expected = expected.round() as u32;
    let (title, body) = crate::i18n::Lang::of(&shared.locale.locked()).reminder(&product, level, expected);
    crate::push::send(shared, crate::push::PushEvent::Reminder, title, &body);
    show_alert(app, shared, device, title, &body, SoundKind::Low);
}

/// Says whether the toast went out; a game holds it back for the next check.
pub(crate) fn announce_update(app: &AppHandle, update: &updater::UpdateInfo) -> bool {
    if app.try_state::<Arc<Shared>>().is_some_and(|shared| gaming(&shared)) {
        return false;
    }
    // The card shows the notes and installs; the toast is only its fallback.
    if crate::update_card::show(app) {
        return true;
    }
    let lang = app
        .try_state::<Arc<Shared>>()
        .map(|shared| crate::i18n::Lang::of(&shared.locale.locked()))
        .unwrap_or(crate::i18n::Lang::Tr);
    let (title, body) = lang.update(&update.version);
    match app.notification().builder().title(title).body(body).show() {
        Ok(()) => true,
        Err(err) => {
            devices::diagnostics::emit_line(&format!("[update] notification failed: {err}"));
            false
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn a_snooze_ends_by_itself() {
        use std::time::{Duration, Instant};
        let now = Instant::now();
        let until = Some(now + Duration::from_secs(60));
        assert_eq!(super::snooze_left(until, now + Duration::from_secs(20)), Some(Duration::from_secs(40)));
        assert_eq!(super::snooze_left(until, now + Duration::from_secs(60)), None);
        assert_eq!(super::snooze_left(None, now), None);
    }

    #[test]
    fn quiet_hours_run_over_midnight() {
        use super::in_quiet_hours as q;
        assert!(!q(None, Some(60), 30));
        assert!(!q(Some(60), Some(60), 60));
        assert!(q(Some(60), Some(120), 60) && !q(Some(60), Some(120), 120));
        assert!(q(Some(22 * 60), Some(7 * 60), 23 * 60));
        assert!(q(Some(22 * 60), Some(7 * 60), 0));
        assert!(!q(Some(22 * 60), Some(7 * 60), 12 * 60));
    }

    use super::*;

    fn low_battery_due(alert: &mut LowBatteryAlert, reading: Option<u8>, threshold: u8) -> bool {
        low_steps(alert, reading, threshold, false, false).warn
    }

    #[test]
    fn a_mute_or_a_game_does_not_hold_back_the_low_webhook() {
        let webhook = LowSteps { webhook: true, ..Default::default() };
        for (muted, held) in [(true, false), (false, true), (true, true)] {
            let mut alert = LowBatteryAlert::default();
            assert_eq!(low_steps(&mut alert, Some(15), 20, muted, held), LowSteps::default(), "one reading proves nothing");
            assert_eq!(low_steps(&mut alert, Some(15), 20, muted, held), webhook);
            assert_eq!(low_steps(&mut alert, Some(14), 20, muted, held), LowSteps::default(), "once per discharge");
            // Unmuted, or the game is over: the warning that waited, no second webhook.
            assert_eq!(low_steps(&mut alert, Some(14), 20, false, false), LowSteps { warn: true, ..Default::default() });
            // Charged and low again.
            low_steps(&mut alert, Some(90), 20, muted, held);
            low_steps(&mut alert, Some(15), 20, muted, held);
            assert_eq!(low_steps(&mut alert, Some(15), 20, muted, held), webhook);
        }
        let mut alert = LowBatteryAlert::default();
        assert!(!low_steps(&mut alert, Some(3), 20, true, true).critical, "a muted device says nothing in a game either");
    }

    #[test]
    fn the_phone_hears_of_a_full_charge_once_whatever_windows_does() {
        let mut notified = HashSet::new();
        let mut wait = FullWait { since_ms: 0, pushed: false };
        assert_eq!(full_push("mouse", &mut wait, &mut notified), Some(true));
        assert_eq!(full_push("mouse", &mut wait, &mut notified), Some(false), "Windows hid the toast: only that is retried");
        let mut again = FullWait { since_ms: 1, pushed: false };
        assert_eq!(full_push("mouse", &mut again, &mut notified), None, "the same charge finished twice");
    }

    #[test]
    fn low_battery_requires_two_consecutive_readings_and_real_recovery() {
        let mut alert = LowBatteryAlert::default();
        assert!(!low_battery_due(&mut alert, Some(1), 20));
        assert!(!low_battery_due(&mut alert, None, 20)); // one-poll ghost
        assert!(!low_battery_due(&mut alert, Some(19), 20));
        assert!(low_battery_due(&mut alert, Some(18), 20));
        assert!(!low_battery_due(&mut alert, None, 20)); // missing does not re-arm
        assert!(!low_battery_due(&mut alert, Some(18), 20));
        assert!(!low_battery_due(&mut alert, Some(18), 20));
        assert!(!low_battery_due(&mut alert, Some(25), 20));
        assert!(!low_battery_due(&mut alert, Some(19), 20));
        assert!(low_battery_due(&mut alert, Some(19), 20));
    }

    #[test]
    fn a_level_hovering_at_the_threshold_warns_once() {
        let mut alert = LowBatteryAlert::default();
        let given: Vec<LowSteps> = [19, 19, 20, 19, 19, 24, 19, 19]
            .map(|level| low_steps(&mut alert, Some(level), 20, false, false))
            .into_iter()
            .filter(|steps| *steps != LowSteps::default())
            .collect();
        assert_eq!(given, [LowSteps { warn: true, webhook: true, ..Default::default() }]);
        // Two in a row are still needed after a reading at the threshold.
        let mut alert = LowBatteryAlert::default();
        for level in [19, 20, 19] {
            assert!(!low_battery_due(&mut alert, Some(level), 20));
        }
        // A threshold near the top can still be recovered from.
        let mut alert = LowBatteryAlert::default();
        assert!([97, 97, 100, 97, 97].map(|level| low_battery_due(&mut alert, Some(level), 98))[4]);
    }

    #[test]
    fn a_charging_device_is_not_warned_about() {
        let mut mouse = DeviceReading::ok(devices::Brand::new("Logitech"), "PRO X2", "2.4 GHz", 12, true);
        assert_eq!(alert_level(&mouse), None);
        let mut alert = LowBatteryAlert::default();
        assert!(!low_battery_due(&mut alert, alert_level(&mouse), 20));
        assert!(!low_battery_due(&mut alert, alert_level(&mouse), 20));
        assert!(!recharged(&mouse, 20), "still low on the cable: not told again when unplugged");
        mouse.percent = Some(22);
        assert!(recharged(&mouse, 20));
        mouse.charging = false;
        assert!(!recharged(&mouse, 20));
        mouse.percent = Some(12);
        assert_eq!(alert_level(&mouse), Some(12));
    }

    #[test]
    fn a_game_gets_one_quiet_warning_at_the_critical_level() {
        let mut alert = LowBatteryAlert::default();
        assert!(!in_game_low(&mut alert, 12), "low but not critical: it waits");
        assert!(in_game_low(&mut alert, 5));
        assert!(!in_game_low(&mut alert, 4), "once");
        // A charge above the warning level re-arms it for the next game.
        assert!(!low_battery_due(&mut alert, Some(40), 20));
        assert!(in_game_low(&mut alert, 3));
    }

    #[test]
    fn game_mode_is_on_unless_switched_off() {
        assert!(AlertSettings::default().game_mode);
        let off: AlertSettings = serde_json::from_str(r#"{"gameMode":false}"#).unwrap();
        assert!(!off.game_mode);
    }

    #[test]
    fn each_kind_warns_at_its_own_level_unless_the_user_chose_one() {
        assert_eq!(default_low_threshold(DeviceKind::Mouse), 20);
        assert_eq!(default_low_threshold(DeviceKind::Keyboard), 15);
        assert_eq!(default_low_threshold(DeviceKind::Headset), 10);
        let shared = Shared::new();
        let mut headset = DeviceReading::ok(devices::Brand::new("Razer"), "BlackShark", "2.4 GHz", 12, false);
        headset.kind = DeviceKind::Headset;
        assert_eq!(low_threshold(&shared, &headset, "model:razer:blackshark"), 10);
        shared.alerts.locked().device_thresholds.insert("model:razer:blackshark".into(), 30);
        assert_eq!(low_threshold(&shared, &headset, "model:razer:blackshark"), 30);
        // A nonsense level falls back rather than silencing or spamming.
        shared.alerts.locked().device_thresholds.insert("model:razer:blackshark".into(), 0);
        assert_eq!(low_threshold(&shared, &headset, "model:razer:blackshark"), 10);
        // A headset at 12% is low only once its own threshold says so.
        let mut alert = LowBatteryAlert::default();
        assert!(!low_battery_due(&mut alert, Some(12), 10));
        assert!(!low_battery_due(&mut alert, Some(12), 10));
    }

    #[test]
    fn alert_settings_from_an_older_file_keep_their_defaults() {
        let old: AlertSettings = serde_json::from_str(r#"{"locale":"tr","pollSeconds":60}"#).unwrap();
        assert_eq!(old, AlertSettings::default());
        assert!(old.notify_full && old.charge_reminder && !old.notify_eighty);
        let set: AlertSettings =
            serde_json::from_str(r#"{"notifyEighty":true,"deviceThresholds":{"model:a:b":25}}"#).unwrap();
        assert!(set.notify_eighty);
        assert_eq!(set.device_thresholds.get("model:a:b"), Some(&25));
    }

    #[test]
    fn hidden_devices_are_matched_by_history_key() {
        let set: AlertSettings =
            serde_json::from_str(r#"{"hiddenDevices":{"Logitech G305":"model:logitech:g305","Old pad":""}}"#).unwrap();
        assert!(set.hides("model:logitech:g305"));
        assert!(!set.hides("model:logitech:g502"));
        assert!(!set.hides(""), "a card hidden before it had a key hides nothing else");
        assert!(!AlertSettings::default().hides("model:logitech:g305"));
    }

    #[test]
    fn muted_devices_are_matched_by_history_key() {
        // The tray draws these at login, before any window has opened.
        let pins: AlertSettings = serde_json::from_str(r#"{"pinnedDevices":["Razer BlackShark"]}"#).unwrap();
        assert_eq!(pins.pinned_devices, ["Razer BlackShark"]);
        let set: AlertSettings = serde_json::from_str(r#"{"mutedDevices":["model:yxt:mouse"]}"#).unwrap();
        assert!(set.mutes("model:yxt:mouse"));
        assert!(!set.mutes("model:yxt:other"));
        assert!(!set.mutes(""));
        assert!(!set.hides("model:yxt:mouse"), "a muted device stays in the tray");
    }

    #[test]
    fn only_listed_windows_sounds_can_be_played() {
        assert_eq!(system_sound_path("..\\..\\secret"), None);
        assert_eq!(system_sound_path("notepad"), None);
        for name in system_sounds() {
            assert!(SYSTEM_SOUNDS.contains(&name.as_str()));
        }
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
