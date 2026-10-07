// Copyright (c) 2026 AxthrowA. All rights reserved.
#[cfg(windows)]
mod device_watch;
mod devices;
mod image_db;
mod images;
mod tray_battery;
mod updater;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use devices::discover::DeviceCandidate;
use devices::learned::LearnedDevice;
use devices::{BatteryReading, DeviceReading, DeviceSnapshot, MouseChange, MouseConfig};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{
    AppHandle, Emitter, Manager, PhysicalPosition, RunEvent, State, WebviewUrl, WebviewWindowBuilder,
    Window, WindowEvent,
};
use tauri_plugin_notification::{NotificationExt, PermissionState};
use tauri_plugin_store::StoreExt;

/// Window creation itself emits resize events; only resizes while ready count as minimize.
static WINDOW_READY: AtomicBool = AtomicBool::new(false);

const TRAY_ID: &str = "battery-hub-tray";
const EVENT_BATTERY: &str = "battery://update";
const EVENT_DEVICES: &str = "devices://update";
const EVENT_OPEN_SETTINGS: &str = "ui://open-settings";
const DEFAULT_POLL_SECONDS: u64 = 60;
const MIN_POLL_SECONDS: u64 = 5;
const WATCH_POLL_SECONDS: u64 = 10;
/// A visible dashboard should notice a cable/radio handoff without a click.
/// Logitech HID++ reuses known endpoints; other readers retain their own
/// protocol-safe retry and cache behavior on foreground polls.
const FOREGROUND_POLL_SECONDS: u64 = 5;
/// A charge is the one time the number is expected to move, so it is watched
/// more closely than a device sitting on its own battery.
const CHARGING_POLL_SECONDS: u64 = 8;
const DISCONNECT_STRIKES: u32 = 2;
const ARG_REQUIRE_DONGLE: &str = "--require-dongle";
const ARG_MINIMIZED: &str = "--minimized";
const ARG_SCAN_DEVICES: &str = "--scan-devices";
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
enum SoundKind {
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
const SOUND_FILE_MAX: usize = 5 * 1024 * 1024;

/// Windows' own notification chime. The name is the bare one the toast builder
/// parses — an `ms-winsoundevent:` URI does not match and is silently dropped.
/// Naming no sound at all is not the same thing: a toast built without one is
/// emitted with `<audio silent="true" />`, which is how the sound switch in
/// settings turns toasts quiet without hiding them.
const NOTIFICATION_SOUND: &str = "Default";
/// Close enough to full that a device dropping its charging flag means it has
/// finished rather than been unplugged early.
const FULL_ENOUGH: u8 = 95;
/// A completion that Windows temporarily blocks may be delivered shortly
/// after notifications are enabled, but must not appear hours later.
const FULL_NOTIFICATION_PENDING_MS: u64 = 10 * 60 * 1000;
/// How long a charge has to sit still before it counts as done. Gauges on these
/// devices are read off the voltage, so a keyboard can stop at 99 and never
/// claim the last point — it charges to full and simply says 99 until the cable
/// comes out, at which point it settles back to what the cell really holds.
const FULL_STALL_MS: u64 = 15 * 60 * 1000;
/// How long a charging claim that has not yet been seen to gain a single point
/// may stand on nothing but its own word. A charge that is really happening
/// moves the gauge inside this: a mouse filling from empty gains a point every
/// minute or two. A receiver repeating a frame it heard an hour ago does not.
const CHARGE_GRACE_MS: u64 = 3 * 60 * 1000;
/// How long a charge that HAS been seen to climb may then sit still, short of
/// full, before it is treated as over rather than ongoing.
const CHARGE_STALL_MS: u64 = 10 * 60 * 1000;
/// How far the level may fall below the peak before the fall counts as real
/// rather than as gauge jitter. One point of wobble is ordinary on a gauge read
/// off the cell voltage; two in a row is the battery going down.
const CHARGE_DROP_TOLERANCE: u8 = 2;

/// What has been seen of one device's charge.
struct ChargeWatch {
    /// Highest level reached since the claim began, and when it got there.
    peak: u8,
    since_ms: u64,
    /// The level has been seen to rise while the claim stood — the one piece of
    /// evidence that separates a charge from a flag with nothing behind it.
    climbed: bool,
    /// The claim stopped being believed — see `judge_charge`.
    stale: bool,
    /// The device is claiming the cable right now. A watch is kept after the
    /// claim goes out, so the next one can be told apart from the first.
    active: bool,
    /// A sustained 100% reading is one event, not one event per poll.
    completion_seen: bool,
}

#[derive(Default)]
struct LowBatteryAlert {
    consecutive: u8,
    notified: bool,
}

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
struct ChargeHistoryEntry {
    full_at_ms: Option<u64>,
    /// Level recorded when the charge completed. Older history has none and
    /// is treated as a full gauge.
    full_percent: Option<u8>,
    last_runtime_ms: Option<u64>,
    previous_runtime_ms: Option<u64>,
    consumed_percent: Option<u8>,
    previous_consumed_percent: Option<u8>,
    cycle_complete: bool,
    /// Last level actually read. Kept while the dongle is out, so a return at
    /// 100% can be told apart from a device that was already full.
    last_percent: Option<u8>,
    /// Time in use since the full charge (see `ACTIVE_GAP_MS`), and that of
    /// the last completed cycle.
    active_ms: Option<u64>,
    previous_active_ms: Option<u64>,
    /// Points used and time in use over the device's recent life, whatever
    /// the charge it started from: the learned drain rate. Halved together
    /// once the time passes `DRAIN_WINDOW_MS`, so newer use counts more.
    drain_points: Option<u32>,
    drain_ms: Option<u64>,
    /// When the device was last read, to tell use from a gap.
    last_read_ms: Option<u64>,
}

/// Two reads at most this far apart mean the device was on in between; a
/// longer gap is sleep, power off or the app not running.
const ACTIVE_GAP_MS: u64 = 5 * 60 * 1000;
/// How much use the learned drain rate remembers before older use fades.
const DRAIN_WINDOW_MS: u64 = 48 * 3_600_000;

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

/// Follow a physical endpoint when Windows exposes one. Legacy vendor readers
/// without one fall back to their hardware and product identity.
fn device_state_key(device: &DeviceReading) -> String {
    if !device.device_id.trim().is_empty() {
        return format!(
            "id:{}:{:?}",
            device.device_id.to_ascii_lowercase(),
            device.kind
        );
    }
    format!(
        "hardware:{:04x}:{:04x}:{:?}:{}",
        device.vendor_id,
        device.product_id,
        device.kind,
        device.product.to_ascii_lowercase()
    )
}

fn generic_product_name(name: &str) -> bool {
    let name = name.trim().to_ascii_lowercase();
    name.is_empty()
        || name == "device"
        || name == "bluetooth device"
        || name == "wireless device"
        || name.contains("receiver")
        || name.contains("dongle")
}

fn model_history_key(device: &DeviceReading) -> Option<String> {
    let raw = if device.model.trim().is_empty() {
        device.product.as_str()
    } else {
        device.model.as_str()
    };
    if generic_product_name(raw) {
        return None;
    }
    let name: String = raw
        .to_ascii_lowercase()
        .chars()
        .filter(|c| c.is_ascii_alphanumeric())
        .collect();
    if name.len() < 2 {
        return None;
    }
    let brand = device.brand_label.trim().to_ascii_lowercase();
    Some(format!("model:{brand}:{name}"))
}

/// Model name shared by the cable and the dongle. Two live devices with that
/// same name keep separate endpoint keys so a pair of identical mice does not
/// collapse into one history.
fn charge_history_key(device: &DeviceReading, snapshot: &[DeviceReading]) -> String {
    let Some(model_key) = model_history_key(device) else {
        return device_state_key(device);
    };
    let twins = snapshot
        .iter()
        .filter(|other| other.ok && !other.receiver_only)
        .filter(|other| model_history_key(other).as_deref() == Some(model_key.as_str()))
        .count();
    if twins <= 1 {
        model_key
    } else {
        device_state_key(device)
    }
}

/// Prefer this endpoint's own record. A brief second reading of the same model
/// must not hide the charge already stored under the shared name.
fn displayed_history<'a>(
    history: &'a HashMap<String, ChargeHistoryEntry>,
    key: &str,
    model_key: Option<&str>,
) -> Option<&'a ChargeHistoryEntry> {
    let direct = history.get(key);
    if direct.and_then(|entry| entry.full_at_ms).is_some() {
        return direct;
    }
    if let Some(model_key) = model_key {
        if model_key != key {
            if let Some(shared) = history.get(model_key) {
                if shared.full_at_ms.is_some() {
                    return Some(shared);
                }
            }
        }
    }
    direct
}

/// Fold a transport-specific record into the model record. A newer full-charge
/// time wins, and an older lower reading must not rewind a gauge already at
/// 100% — that rewind is what made plugging the dongle back look like a new
/// completion.
fn merge_history(keep: &mut ChargeHistoryEntry, old: ChargeHistoryEntry) {
    let old_full = old.full_at_ms.unwrap_or(0);
    let keep_full = keep.full_at_ms.unwrap_or(0);
    if keep.full_at_ms.is_none() && old.full_at_ms.is_some() {
        *keep = old;
        return;
    }
    if old_full > keep_full {
        let keep_last = keep.last_percent;
        *keep = old;
        if keep_last.is_some_and(|level| level >= FULL_ENOUGH) {
            keep.last_percent = keep_last;
        }
        return;
    }
    if keep.last_percent.is_none() {
        keep.last_percent = old.last_percent;
    }
}

fn adopt_endpoint_history(
    history: &mut HashMap<String, ChargeHistoryEntry>,
    key: &str,
    endpoint: &str,
) {
    if key == endpoint {
        return;
    }
    let Some(old) = history.remove(endpoint) else {
        return;
    };
    let entry = history.entry(key.to_string()).or_default();
    merge_history(entry, old);
}

/// Receivers have no battery of their own; generic receiver labels are also
/// the source of phantom 1% HID readings.
fn can_alert_for(device: &DeviceReading) -> bool {
    if !device.ok || device.unverified || device.receiver_only {
        return false;
    }
    let product = device.product.to_ascii_lowercase();
    !product.contains("receiver") && !product.contains("dongle")
}

/// What a device claiming the cable is actually doing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Charge {
    /// On the cable and still taking a charge.
    Filling,
    /// On the cable with nothing left to take.
    Full,
    /// Says it is on the cable, but the level has not moved in long enough that
    /// the flag is no longer evidence of anything.
    Disbelieved,
}

/// Judge one device's charging claim against what has been seen of its level.
///
/// Split out from `apply_charge_state` because this is the whole of the
/// decision and none of the plumbing: no app handle, no toasts, no snapshot —
/// just the watch, the level and the clock, so it can be tested directly.
///
/// The claim by itself is worth very little. An Ajazz receiver serves the last
/// frame it heard, so it went on reporting "92%, charging" for a quarter of an
/// hour with the mouse on the desk — and over the hours before that the level
/// it reported walked *down*, 95 to 94 to 93 to 92, the whole time still
/// claiming the cable. So the level is the evidence and the flag is only the
/// question: a charge that is happening gains points, and one that is losing
/// them is not happening at all.
#[cfg(test)]
fn judge_charge(watch: &mut ChargeWatch, percent: u8, now: u64) -> Charge {
    judge_charge_on(watch, percent, now, false)
}

/// A reading taken over the cable itself is not a receiver repeating an old
/// frame, so the level standing still is no reason to doubt it: a headset put
/// on USB at 99% has nothing to climb, and the three-minute grace turned its
/// bolt off and on with every poll. Losing charge still counts against it.
fn judge_charge_on(watch: &mut ChargeWatch, percent: u8, now: u64, wired: bool) -> Charge {
    if percent > watch.peak {
        // It gained: the flag belongs to a charge that is really under way.
        watch.peak = percent;
        watch.since_ms = now;
        watch.climbed = true;
        if watch.stale {
            watch.completion_seen = false;
        }
        watch.stale = false;
    } else if watch.peak - percent >= CHARGE_DROP_TOLERANCE {
        // It lost charge while claiming the cable, which nothing on a charger
        // does. There is no waiting period for this one because there is
        // nothing left to wait for. The peak follows the level down so that a
        // charge starting later reads as a gain on the very next poll.
        watch.peak = percent;
        watch.since_ms = now;
        watch.stale = true;
    }

    let waited = now.saturating_sub(watch.since_ms);
    // A level that has stopped moving means one of two things, and which one
    // depends on whether it was ever seen to move at all: at the top of a gauge
    // that did climb, the charge is finished; anywhere else, the flag never had
    // anything behind it.
    let near_done = watch.climbed && percent >= FULL_ENOUGH;
    let patience = if watch.climbed {
        CHARGE_STALL_MS
    } else {
        CHARGE_GRACE_MS
    };
    if !near_done && !wired && waited >= patience {
        watch.stale = true;
    }

    if percent >= 100 {
        Charge::Full
    } else if watch.stale {
        Charge::Disbelieved
    } else if near_done && waited >= FULL_STALL_MS {
        Charge::Full
    } else {
        Charge::Filling
    }
}

/// Bring a kept watch back for a claim that has just come round again.
///
/// A device that really went on a charger in between says so in its level, and
/// `judge_charge` reads that as a gain on the next poll. One whose receiver is
/// repeating an old frame says nothing new, and must not buy another grace
/// period every time the flag flickers — that is the false bolt coming back a
/// few minutes at a time, which is exactly what it looks like from the panel.
fn reactivate(watch: &mut ChargeWatch, now: u64) {
    watch.active = true;
    if !watch.stale {
        watch.since_ms = now;
    }
}

/// Whether the flag going out means a charge just completed. A watch that was
/// never believed, or never saw the level rise, announces nothing: there is no
/// evidence a charge was happening, so there is none that one finished.
fn completed_on_unplug(watch: &ChargeWatch) -> bool {
    watch.climbed && !watch.stale && watch.peak >= FULL_ENOUGH
}

/// A device put on the cable already full has nothing to climb, so it never
/// announces a finish — but taking it off full is still the moment the
/// statistics count the next discharge from.
fn left_the_cable_full(watch: &ChargeWatch) -> bool {
    !watch.stale && watch.peak >= FULL_ENOUGH
}

fn full_level_transition(previous: Option<u8>, current: u8) -> bool {
    current == 100 && previous.is_some_and(|old| old < 100)
}

/// Remember a live reading and say whether it is the moment the gauge first
/// shows 100% after a lower one. Levels stay put while a device is absent, so
/// unplugging the dongle to charge on a cable does not erase the comparison.
fn note_level(seen: &mut HashMap<String, u8>, key: &str, percent: u8) -> bool {
    let due = full_level_transition(seen.get(key).copied(), percent);
    seen.insert(key.to_string(), percent);
    due
}

fn full_charge_due(watch: &ChargeWatch, decision: Charge) -> bool {
    decision == Charge::Full && watch.climbed && !watch.stale
}

fn claim_full_completion(watch: &mut ChargeWatch, decision: Charge) -> bool {
    if full_charge_due(watch, decision) && !watch.completion_seen {
        watch.completion_seen = true;
        true
    } else {
        false
    }
}

fn full_can_rearm(percent: Option<u8>, charging: bool, completed_now: bool) -> bool {
    percent.is_some_and(|level| level < FULL_ENOUGH) && !charging && !completed_now
}

fn full_pending_is_recent(since: u64, now: u64) -> bool {
    now.saturating_sub(since) <= FULL_NOTIFICATION_PENDING_MS
}

const SETTINGS_STORE_FILE: &str = "settings.json";
const SETTINGS_KEY: &str = "settings";
const SESSION_STORE_FILE: &str = "session.json";
const SESSION_KEY: &str = "lastSession";
const CHARGE_HISTORY_STORE_FILE: &str = "charge-history.json";
const CHARGE_HISTORY_KEY: &str = "devices";
/// Only these three user-facing stores may cross the WebView/Rust boundary.
/// Session state is written by Rust alone.
const LOGOS_STORE_FILE: &str = "logos.json";
const CARD_IMAGES_STORE_FILE: &str = "card-images.json";
const APP_STORE_MAX_BYTES: usize = 16 * 1024 * 1024;

fn allowed_app_store(file: &str, key: &str) -> bool {
    matches!(
        (file, key),
        (SETTINGS_STORE_FILE, SETTINGS_KEY)
            | (LOGOS_STORE_FILE, "logos")
            | (CARD_IMAGES_STORE_FILE, "cardImages")
    )
}

struct Shared {
    poll_seconds: AtomicU64,
    scanning: AtomicBool,
    refresh_requested: Mutex<bool>,
    wake: Condvar,
    locale: Mutex<String>,
    last: Mutex<Option<BatteryReading>>,
    last_snapshot: Mutex<Option<DeviceSnapshot>>,
    last_tooltip: Mutex<String>,
    last_tray_fingerprint: Mutex<String>,
    connected: AtomicBool,
    /// Receivers and paired endpoints still need retries even when no reader
    /// can currently report a percentage (for example, just after unplug).
    radio_present: AtomicBool,
    /// Something is on a charger right now.
    charging: AtomicBool,
    misses: AtomicU32,
    dongle_seen: AtomicBool,
    dongle_misses: AtomicU32,
    /// Cleared as soon as the user opens the app by hand — see `launched_for_dongle`.
    exit_with_radio: AtomicBool,
    shutting_down: AtomicBool,
    /// Whether toasts are allowed to make a sound. Off leaves them visible but
    /// silent — Windows plays nothing at all when a toast names no sound.
    notify_sound: AtomicBool,
    /// Per-endpoint low-battery confirmation and toast state.
    low_battery_alerts: Mutex<HashMap<String, LowBatteryAlert>>,
    /// When each device last gave a reading, by model; decides whether its
    /// return is a new connection or only a wake from sleep.
    last_seen_ms: Mutex<HashMap<String, u64>>,
    /// Endpoint keys that already fired a charge-complete toast.
    full_charge_notified: Mutex<HashSet<String>>,
    /// Completions waiting briefly for Windows notifications to be enabled.
    full_charge_pending: Mutex<HashMap<String, u64>>,
    /// Highest level each endpoint reached on the cable, and when it got there.
    charge_watch: Mutex<HashMap<String, ChargeWatch>>,
    /// Last valid level in the immediately preceding completed snapshot. This
    /// catches 99 -> 100 even when firmware omits the charging flag.
    last_valid_percent: Mutex<HashMap<String, u8>>,
    /// Full-charge timestamps and measured battery runtimes, persisted across
    /// tray restarts and application upgrades.
    charge_history: Mutex<HashMap<String, ChargeHistoryEntry>>,
}

impl Shared {
    fn new() -> Self {
        Self {
            poll_seconds: AtomicU64::new(DEFAULT_POLL_SECONDS),
            scanning: AtomicBool::new(false),
            refresh_requested: Mutex::new(false),
            wake: Condvar::new(),
            locale: Mutex::new("tr".to_string()),
            last: Mutex::new(None),
            last_snapshot: Mutex::new(None),
            last_tooltip: Mutex::new(String::new()),
            last_tray_fingerprint: Mutex::new(String::new()),
            connected: AtomicBool::new(false),
            radio_present: AtomicBool::new(false),
            charging: AtomicBool::new(false),
            misses: AtomicU32::new(0),
            dongle_seen: AtomicBool::new(false),
            dongle_misses: AtomicU32::new(0),
            exit_with_radio: AtomicBool::new(launched_for_dongle()),
            shutting_down: AtomicBool::new(false),
            notify_sound: AtomicBool::new(true),
            low_battery_alerts: Mutex::new(HashMap::new()),
            last_seen_ms: Mutex::new(HashMap::new()),
            full_charge_notified: Mutex::new(HashSet::new()),
            full_charge_pending: Mutex::new(HashMap::new()),
            charge_watch: Mutex::new(HashMap::new()),
            last_valid_percent: Mutex::new(HashMap::new()),
            charge_history: Mutex::new(HashMap::new()),
        }
    }

    fn poll_interval(&self) -> Duration {
        let configured = self
            .poll_seconds
            .load(Ordering::Relaxed)
            .max(MIN_POLL_SECONDS);
        Duration::from_secs(effective_poll_seconds(
            configured,
            WINDOW_READY.load(Ordering::Acquire),
            self.charging.load(Ordering::Acquire),
            self.connected.load(Ordering::Acquire),
            self.radio_present.load(Ordering::Acquire),
        ))
    }

    fn nudge(&self, refresh: bool) {
        if refresh {
            *self.refresh_requested.lock().unwrap() = true;
        }
        self.wake.notify_all();
    }
}

fn effective_poll_seconds(
    configured: u64,
    visible: bool,
    charging: bool,
    connected: bool,
    radio_present: bool,
) -> u64 {
    if visible {
        configured.min(FOREGROUND_POLL_SECONDS)
    } else if charging {
        configured.min(CHARGING_POLL_SECONDS)
    } else if connected || radio_present {
        configured.min(WATCH_POLL_SECONDS)
    } else {
        configured
    }
}

fn tooltip_for(snapshot: Option<&DeviceSnapshot>, locale: &str) -> String {
    let Some(snap) = snapshot else {
        return "Battery Hub".to_string();
    };
    if snap.online.is_empty() {
        return "Battery Hub: offline".to_string();
    }
    let lines = snap
        .online
        .iter()
        .map(DeviceReading::tray_line)
        .collect::<Vec<_>>()
        .join(" | ");
    let tip = match tray_battery::lowest_percent(snap) {
        Some(lowest) if locale.starts_with("tr") => format!("En düşük pil %{lowest} | {lines}"),
        Some(lowest) => format!("Lowest battery {lowest}% | {lines}"),
        None => lines,
    };
    // Windows notification-area tooltips are short. Keep the update valid even
    // with many long product names; the tray menu keeps per-device entries.
    if tip.chars().count() > 110 {
        format!("{}…", tip.chars().take(109).collect::<String>())
    } else {
        tip
    }
}

fn tray_fingerprint(snapshot: &DeviceSnapshot) -> String {
    snapshot
        .devices
        .iter()
        .map(|d| format!("{}:{}:{:?}:{}", d.product, d.ok, d.percent, d.charging))
        .collect::<Vec<_>>()
        .join(";")
}

const TRAY_CARD_LABEL: &str = "tray-card";
/// Logical pixels; the click that opens the card arrives in physical ones.
const TRAY_CARD_WIDTH: f64 = 330.0;
const TRAY_CARD_HEIGHT: f64 = 380.0;
static TRAY_CARD_ARMED: AtomicBool = AtomicBool::new(false);
/// How long a hidden card is kept so a second right-click opens instantly.
const TRAY_CARD_LINGER: Duration = Duration::from_secs(15);

/// Hide the card, then destroy it once it has stayed hidden a while. A hidden
/// webview keeps the whole WebView2 process tree (a few hundred MB) resident,
/// which is exactly what closing the main window avoids.
fn hide_tray_card(app: &AppHandle) {
    TRAY_CARD_ARMED.store(false, Ordering::Release);
    let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) else {
        return;
    };
    let _ = window.hide();
    // Showing the card again bumps the generation and cancels this release.
    let generation = TRAY_CARD_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(TRAY_CARD_LINGER);
        if TRAY_CARD_GENERATION.load(Ordering::Acquire) != generation {
            return;
        }
        if let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) {
            if !window.is_visible().unwrap_or(true) {
                let _ = window.destroy();
            }
        }
    });
}

static TRAY_CARD_GENERATION: AtomicU64 = AtomicU64::new(0);

/// A window raised from the tray is not always given the foreground, and one
/// that never had it is never told it lost it: the card sat on the desktop
/// through every click elsewhere. So while it is up, the card watches for
/// itself — a press outside it, or another window coming forward, puts it away.
#[cfg(windows)]
fn watch_tray_card(app: &AppHandle) {
    use windows::Win32::Foundation::POINT;
    use windows::Win32::UI::Input::KeyboardAndMouse::{
        GetAsyncKeyState, VK_LBUTTON, VK_MBUTTON, VK_RBUTTON,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetCursorPos, GetForegroundWindow};

    let generation = TRAY_CARD_GENERATION.fetch_add(1, Ordering::AcqRel) + 1;
    let app = app.clone();
    std::thread::spawn(move || {
        let opened_over = unsafe { GetForegroundWindow() }.0 as isize;
        let started = Instant::now();
        loop {
            std::thread::sleep(Duration::from_millis(100));
            if TRAY_CARD_GENERATION.load(Ordering::Acquire) != generation {
                return;
            }
            let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) else {
                return;
            };
            if !window.is_visible().unwrap_or(false) {
                return;
            }
            // The press that opened the card must not be what closes it.
            if started.elapsed() < Duration::from_millis(250) {
                continue;
            }
            let card = window.hwnd().map(|hwnd| hwnd.0 as isize).unwrap_or(0);
            let foreground = unsafe { GetForegroundWindow() }.0 as isize;
            let pressed = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON]
                .iter()
                .any(|key| unsafe { GetAsyncKeyState(key.0 as i32) } as u16 & 0x8000 != 0);
            let outside = pressed && {
                let mut point = POINT::default();
                let frame = window.outer_position().ok().zip(window.outer_size().ok());
                unsafe { GetCursorPos(&mut point) }.is_ok()
                    && frame.is_some_and(|(at, size)| {
                        point.x < at.x
                            || point.y < at.y
                            || point.x >= at.x + size.width as i32
                            || point.y >= at.y + size.height as i32
                    })
            };
            let moved_on = foreground != 0 && foreground != card && foreground != opened_over;
            if outside || moved_on {
                hide_tray_card(&app);
                return;
            }
        }
    });
}

#[cfg(not(windows))]
fn watch_tray_card(_app: &AppHandle) {}

fn show_tray_card(app: &AppHandle, position: PhysicalPosition<f64>) {
    TRAY_CARD_ARMED.store(false, Ordering::Release);
    let monitor = app.monitor_from_point(position.x, position.y).ok().flatten();
    let scale = monitor.as_ref().map(|monitor| monitor.scale_factor()).unwrap_or(1.0);
    // Centred on the icon, but kept on the icon's own screen: an icon near the
    // right edge put half the card past it.
    let (left, top, right, bottom) = monitor
        .as_ref()
        .map(|monitor| {
            let at = monitor.position();
            let size = monitor.size();
            (
                at.x as f64,
                at.y as f64,
                at.x as f64 + size.width as f64,
                at.y as f64 + size.height as f64,
            )
        })
        .unwrap_or((f64::MIN, f64::MIN, f64::MAX, f64::MAX));
    let margin = 8.0 * scale;
    let width = (TRAY_CARD_WIDTH + 16.0) * scale;
    let height = (TRAY_CARD_HEIGHT + 16.0) * scale;
    let x = (position.x - width / 2.0)
        .min(right - width - margin)
        .max(left + margin) as i32;
    let y = (position.y - height)
        .min(bottom - height - margin)
        .max(top + margin) as i32;
    let place = PhysicalPosition::new(x, y);
    if let Some(window) = app.get_webview_window(TRAY_CARD_LABEL) {
        let _ = window.set_position(place);
        let _ = window.show();
        let _ = window.set_focus();
        watch_tray_card(app);
        return;
    }
    let built = WebviewWindowBuilder::new(
        app,
        TRAY_CARD_LABEL,
        WebviewUrl::App("index.html#tray".into()),
    )
    .title("Battery Hub")
    .inner_size(TRAY_CARD_WIDTH, TRAY_CARD_HEIGHT)
    .position(x as f64 / scale, y as f64 / scale)
    .decorations(false)
    .always_on_top(true)
    .skip_taskbar(true)
    .resizable(false)
    .visible(true)
    .focused(true)
    .build();
    if built.is_ok() {
        watch_tray_card(app);
    }
}

fn apply_tray(app: &AppHandle, shared: &Shared) {
    let snapshot = shared.last_snapshot.lock().unwrap().clone();
    let locale = shared.locale.lock().unwrap().clone();
    let tip = tooltip_for(snapshot.as_ref(), &locale);
    let fingerprint = snapshot.as_ref().map(tray_fingerprint).unwrap_or_default();

    {
        let mut cached_tip = shared.last_tooltip.lock().unwrap();
        let mut cached_fp = shared.last_tray_fingerprint.lock().unwrap();
        if *cached_tip == tip && *cached_fp == fingerprint {
            return;
        }
        cached_tip.clone_from(&tip);
        cached_fp.clone_from(&fingerprint);
    }

    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        let _ = tray.set_tooltip(Some(&tip));
        let charging = snapshot.as_ref().is_some_and(tray_battery::any_charging);
        if let Some(percent) = snapshot.as_ref().and_then(tray_battery::lowest_percent) {
            let _ = tray.set_icon(Some(tray_battery::icon(percent, charging)));
        } else if charging {
            let _ = tray.set_icon(Some(tray_battery::charging_icon()));
        } else if let Ok(icon) =
            tauri::image::Image::from_bytes(include_bytes!("../icons/tray.png"))
        {
            let _ = tray.set_icon(Some(icon));
        }
    }
}

/// Whether any webview is around to hear a device update. The tray card
/// outlives the main window, which is destroyed on close; gating on the main
/// window alone left the card showing a sleeping device until the app opened.
fn listener_alive(app: &AppHandle) -> bool {
    app.get_webview_window("main").is_some() || app.get_webview_window(TRAY_CARD_LABEL).is_some()
}

/// Close & Recreate: focus existing webview, otherwise rebuild from tauri.conf.json.
fn show_main_window(app: &AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        let _ = window.unminimize();
        let _ = window.show();
        let _ = window.set_focus();
        WINDOW_READY.store(true, Ordering::Release);
        return;
    }

    let Some(config) = app.config().app.windows.first().cloned() else {
        return;
    };
    let built = WebviewWindowBuilder::from_config(app, &config)
        .and_then(|builder| builder.visible(true).focused(true).build());
    match built {
        Ok(window) => {
            let _ = window.set_focus();
            WINDOW_READY.store(true, Ordering::Release);
        }
        Err(err) => eprintln!("failed to recreate main window: {err}"),
    }
}

/// Destroys WebView2 via `close()` — never `hide()`. Host + poll stay in tray.
fn close_window_to_tray(window: &Window) {
    WINDOW_READY.store(false, Ordering::Release);
    let _ = window.close();
}

/// Tell Windows who `com.axthrowa.battery-hub` is.
///
/// Toasts are addressed by AppUserModelID, and an unpackaged app has to say
/// what its own ID stands for or the shell drops every notification without a
/// word — no error reaches the caller, the toast simply never appears. The
/// display name and icon here are what shows in Settings → Notifications, so
/// the user can find the app and turn it on.
#[cfg(windows)]
fn register_toast_identity(app: &AppHandle) {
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

fn sound_file_path(kind: SoundKind) -> Option<std::path::PathBuf> {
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
fn with_sound<R: tauri::Runtime>(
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

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How long a device has to have been gone for its return to be announced.
/// Mice and keyboards drop off the radio whenever they sleep and come back on
/// the next touch, even after a long lunch; that is not a connection. A
/// headset switched on in the morning, or a device away for hours, is.
const RECONNECT_QUIET_MS: u64 = 2 * 60 * 60 * 1000;

/// Devices in `online` that were not seen within the quiet window, recording
/// every reading as seen. A device moving between its cable and its dongle
/// keeps one key, so plugging it in to charge is not a new connection either.
fn newly_connected<'a>(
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

fn notify_connected(app: &AppHandle, shared: &Shared, devices: &[&DeviceReading]) {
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
fn notify_low_battery(app: &AppHandle, shared: &Shared, snapshot: &DeviceSnapshot) {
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
fn notification_status(app: AppHandle) -> String {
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

/// Decide what "charging" means for each device this poll, and say so once it
/// is over.
///
/// Readers only report the flag the hardware sets, and hardware is unhelpful
/// here in three different ways. Some devices sit at 100% still calling
/// themselves charging. Others read their level off the cell voltage, top out
/// at 99 and never move again — the charge is done, the number just cannot say
/// so until the cable comes out and the reading settles back. And a 2.4 GHz
/// receiver keeps serving the last frame it heard from a device that has since
/// gone off the air, so a charging bit set during some earlier moment on the
/// dock is repeated for hours after the device is back on the desk.
///
/// All three are recognised the same way: by watching whether the level moves.
/// A charge that is really happening gains points. One that claims the cable
/// and has not gained a point in ten minutes, while nowhere near full, is not
/// describing this moment and is not shown as charging.
fn load_charge_history(app: &AppHandle, shared: &Shared) {
    let Ok(store) = app.store(CHARGE_HISTORY_STORE_FILE) else {
        return;
    };
    let Some(value) = store.get(CHARGE_HISTORY_KEY) else {
        return;
    };
    match serde_json::from_value::<HashMap<String, ChargeHistoryEntry>>(value) {
        Ok(history) => {
            let mut seen = shared.last_valid_percent.lock().unwrap();
            for (key, entry) in &history {
                if let Some(level) = entry.last_percent {
                    seen.insert(key.clone(), level);
                }
            }
            drop(seen);
            *shared.charge_history.lock().unwrap() = history;
        }
        Err(err) => eprintln!("charge history could not be read: {err}"),
    }
}

fn save_charge_history(app: &AppHandle, history: &HashMap<String, ChargeHistoryEntry>) {
    let Ok(value) = serde_json::to_value(history) else {
        return;
    };
    let Ok(store) = app.store(CHARGE_HISTORY_STORE_FILE) else {
        return;
    };
    store.set(CHARGE_HISTORY_KEY, value);
    if let Err(err) = store.save() {
        eprintln!("charge history could not be saved: {err}");
    }
}

/// Points left on the gauge since the charge we recorded as full.
fn points_used(full_percent: u8, current: u8) -> u8 {
    full_percent.saturating_sub(current.min(100))
}

/// A finish below `FULL_ENOUGH` is the voltage sag some gauges show the
/// instant the cable comes out. The charge itself had already reached the top.
fn recorded_full_percent(percent: Option<u8>) -> u8 {
    match percent {
        Some(level) if level >= FULL_ENOUGH => level.min(100),
        _ => 100,
    }
}

fn update_charge_history_entry(
    entry: &mut ChargeHistoryEntry,
    charging: bool,
    full: bool,
    percent: Option<u8>,
    finished: bool,
    unplugged: bool,
    now: u64,
) -> bool {
    let prior = entry.last_percent;
    if let Some(level) = percent {
        entry.last_percent = Some(level);
        // Time in use: awake, off the cable, read again within a few minutes.
        let gap = entry.last_read_ms.map(|last| now.saturating_sub(last));
        if let Some(gap) = gap.filter(|gap| *gap <= ACTIVE_GAP_MS) {
            if !charging && entry.full_at_ms.is_some() && !entry.cycle_complete {
                entry.active_ms = Some(entry.active_ms.unwrap_or(0) + gap);
            }
            if !charging {
                // Any drop in use teaches the rate, full charge or not.
                let used = prior.map_or(0, |before| before.saturating_sub(level));
                let mut points = entry.drain_points.unwrap_or(0) + u32::from(used);
                let mut time = entry.drain_ms.unwrap_or(0) + gap;
                if time > DRAIN_WINDOW_MS {
                    points /= 2;
                    time /= 2;
                }
                entry.drain_points = Some(points);
                entry.drain_ms = Some(time);
            }
        }
        entry.last_read_ms = Some(now);
    }
    if finished {
        // Sitting at 100% on the cable is one completion: a flickering flag or
        // the dongle coming back while the gauge is still full must not move
        // the time. The cable coming out is what the charge is dated by, so
        // that finish always writes the moment down.
        let already_full = !unplugged
            && prior.is_some_and(|level| level >= FULL_ENOUGH)
            && percent.is_some_and(|level| level >= FULL_ENOUGH)
            && entry.full_at_ms.is_some()
            && !entry.cycle_complete;
        if !already_full {
            entry.full_at_ms = Some(now);
            entry.full_percent = Some(recorded_full_percent(percent));
            entry.last_runtime_ms = Some(0);
            entry.consumed_percent = Some(0);
            entry.active_ms = Some(0);
            entry.cycle_complete = false;
            return true;
        }
    }
    let Some(full_at) = entry.full_at_ms else {
        return false;
    };
    let full_level = entry.full_percent.unwrap_or(100);
    if !entry.cycle_complete
        && charging
        && !full
        && percent.is_some_and(|level| level < FULL_ENOUGH)
    {
        let runtime = now.saturating_sub(full_at);
        entry.last_runtime_ms = Some(runtime);
        entry.previous_runtime_ms = Some(runtime);
        if let Some(level) = percent {
            let used = points_used(full_level, level);
            entry.consumed_percent = Some(used);
            entry.previous_consumed_percent = Some(used);
        }
        entry.previous_active_ms = entry.active_ms;
        entry.cycle_complete = true;
        return true;
    }
    if !entry.cycle_complete && !charging {
        entry.last_runtime_ms = Some(now.saturating_sub(full_at));
        if let Some(level) = percent {
            entry.consumed_percent = Some(points_used(full_level, level));
        }
    }
    false
}

fn apply_charge_history(
    app: &AppHandle,
    shared: &Shared,
    snapshot: &mut DeviceSnapshot,
    finished: &[String],
    unplugged: &[String],
    now: u64,
) {
    let mut history = shared.charge_history.lock().unwrap();
    let mut changed = false;
    let keys: Vec<(String, String)> = snapshot
        .devices
        .iter()
        .map(|device| {
            (
                charge_history_key(device, &snapshot.devices),
                device_state_key(device),
            )
        })
        .collect();

    for (device, (key, endpoint)) in snapshot.devices.iter_mut().zip(keys) {
        adopt_endpoint_history(&mut history, &key, &endpoint);
        let eligible = can_alert_for(device);
        if eligible {
            let entry = history.entry(key.clone()).or_default();
            changed |= update_charge_history_entry(
                entry,
                device.charging,
                device.full,
                device.percent,
                finished.contains(&key) || unplugged.contains(&key),
                unplugged.contains(&key),
                now,
            );
        }
        if let Some(entry) = displayed_history(&history, &key, model_history_key(device).as_deref())
        {
            // Keep the last recorded charge on screen when a poll misses, so
            // the statistics do not vanish and reappear with the radio.
            device.full_charged_at_ms = entry.full_at_ms;
            device.battery_runtime_ms = entry.last_runtime_ms;
            device.previous_battery_runtime_ms = entry.previous_runtime_ms;
            device.consumed_percent = entry.consumed_percent;
            device.previous_consumed_percent = entry.previous_consumed_percent;
            device.battery_active_ms = entry.active_ms;
            device.previous_battery_active_ms = entry.previous_active_ms;
            device.drain_points = entry.drain_points;
            device.drain_ms = entry.drain_ms;
            device.battery_runtime_complete = entry.cycle_complete;
        }
    }

    if changed {
        save_charge_history(app, &history);
    }
}

fn apply_charge_state(app: &AppHandle, shared: &Shared, snapshot: &mut DeviceSnapshot) {
    let now = now_ms();
    let mut watch = shared.charge_watch.lock().unwrap();
    let mut previous = shared.last_valid_percent.lock().unwrap();
    let mut finished: Vec<String> = Vec::new();
    let mut unplugged: Vec<String> = Vec::new();
    let keys: Vec<(String, String)> = snapshot
        .devices
        .iter()
        .map(|device| {
            (
                charge_history_key(device, &snapshot.devices),
                device_state_key(device),
            )
        })
        .collect();

    for (device, (key, endpoint)) in snapshot.devices.iter_mut().zip(keys) {
        {
            let mut history = shared.charge_history.lock().unwrap();
            adopt_endpoint_history(&mut history, &key, &endpoint);
            if let Some(level) = history.get(&key).and_then(|entry| entry.last_percent) {
                previous.entry(key.clone()).or_insert(level);
            }
        }
        let Some(percent) = device.percent.filter(|_| device.ok) else {
            continue;
        };
        let eligible = can_alert_for(device);
        if eligible && note_level(&mut previous, &key, percent) {
            // Some devices report no charging flag at all. Reaching 100%
            // after a lower reading is still a finish — including when the
            // dongle was unplugged for the whole charge and only the full
            // gauge comes back.
            finished.push(key.clone());
        }

        let wired = device.transport.eq_ignore_ascii_case("usb");
        // A headset on its own USB cable drops the charging flag the moment it
        // tops out, but the cable is still in: that is a finished charge, not
        // an unplug, and the card should say so until the link changes.
        let topped_out_on_cable = wired && percent >= 100;
        if device.charging {
            let entry = watch.entry(key.clone()).or_insert(ChargeWatch {
                peak: percent,
                since_ms: now,
                climbed: false,
                stale: false,
                active: true,
                completion_seen: false,
            });
            if !entry.active {
                reactivate(entry, now);
            }
            let decision = judge_charge_on(entry, percent, now, wired);
            match decision {
                Charge::Full => {
                    device.full = true;
                    // Startup at 100% is a display state, not a newly
                    // completed charge. Only an observed climb may announce it.
                    if eligible && claim_full_completion(entry, decision) {
                        finished.push(key);
                    }
                }
                Charge::Filling => device.full = false,
                Charge::Disbelieved => {
                    device.charging = false;
                    device.full = false;
                }
            }
        } else if let Some(entry) = watch.get_mut(&key) {
            device.full = topped_out_on_cable;
            if entry.active {
                entry.active = false;
                // Off the cable: it finished if it had got near full while on
                // it. The level itself is no use at this moment — a voltage
                // gauge drops the instant the charger stops holding it up.
                if completed_on_unplug(entry) && eligible {
                    finished.push(key.clone());
                }
                if left_the_cable_full(entry) && eligible {
                    unplugged.push(key.clone());
                }
            }
            // A watch that was believed is finished business. A disbelieved one
            // is remembered, so the same echo cannot present itself as a fresh
            // claim; only the level rising clears it.
            if !entry.stale {
                watch.remove(&key);
            }
        } else {
            device.full = topped_out_on_cable;
        }
    }
    drop(watch);
    drop(previous);

    apply_charge_history(app, shared, snapshot, &finished, &unplugged, now);

    // `online` is a compatibility/tray view of the same records. Keep heavy
    // Windows thumbnails only in `devices`, otherwise every IPC snapshot
    // serializes the artwork twice.
    snapshot.online = snapshot
        .devices
        .iter()
        .filter(|d| d.ok)
        .cloned()
        .map(|mut device| {
            device.image = None;
            device
        })
        .collect();
    // Devices that have finished stay on the fast cadence rather than dropping
    // to the idle one: a finished charge is precisely the state someone is
    // waiting to see end, and the cable coming out is what ends it.
    shared.charging.store(
        snapshot.devices.iter().any(|d| d.charging),
        Ordering::Release,
    );
    notify_full_charge(app, shared, snapshot, &finished);
}

/// Fires once per endpoint when its charge completes, and again only after it
/// has been used enough to need another one. Audible on purpose: the point is
/// to say the cable can come out without anyone watching the panel for it.
fn notify_full_charge(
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

#[tauri::command]
fn app_store_get(
    app: AppHandle,
    file: String,
    key: String,
) -> Result<Option<serde_json::Value>, String> {
    if !allowed_app_store(&file, &key) {
        return Err("Store access denied".into());
    }
    let store = app.store(file).map_err(|err| err.to_string())?;
    Ok(store.get(&key))
}

#[tauri::command]
fn app_store_set(
    app: AppHandle,
    file: String,
    key: String,
    value: serde_json::Value,
) -> Result<(), String> {
    if !allowed_app_store(&file, &key) {
        return Err("Store access denied".into());
    }
    if serde_json::to_vec(&value)
        .map_err(|err| err.to_string())?
        .len()
        > APP_STORE_MAX_BYTES
    {
        return Err("Store value exceeds the 16 MB limit".into());
    }
    let store = app.store(file).map_err(|err| err.to_string())?;
    store.set(&key, value);
    store.save().map_err(|err| err.to_string())
}

fn store_write(app: &AppHandle, key: &str, value: serde_json::Value) {
    match app.store(SESSION_STORE_FILE) {
        Ok(store) => {
            store.set(key, value);
            if let Err(err) = store.save() {
                eprintln!("session store save failed: {err}");
            }
        }
        Err(err) => eprintln!("session store unavailable: {err}"),
    }
}

fn load_settings_from_store(app: &AppHandle, shared: &Shared) {
    let Ok(store) = app.store(SETTINGS_STORE_FILE) else {
        return;
    };
    let Some(value) = store.get(SETTINGS_KEY) else {
        return;
    };
    if let Some(locale) = value.get("locale").and_then(|v| v.as_str()) {
        *shared.locale.lock().unwrap() = locale.to_string();
    }
    if let Some(seconds) = value.get("pollSeconds").and_then(|v| v.as_u64()) {
        shared
            .poll_seconds
            .store(seconds.clamp(MIN_POLL_SECONDS, 3600), Ordering::Relaxed);
    }
    if let Some(on) = value.get("notificationSound").and_then(|v| v.as_bool()) {
        shared.notify_sound.store(on, Ordering::Relaxed);
    }
    devices::set_experimental(
        value
            .get("experimentalDevices")
            .and_then(|v| v.as_bool())
            .unwrap_or(false),
    );
    if let Some(updates) = app.try_state::<Arc<updater::UpdateState>>() {
        updates.set_auto_check(
            value
                .get("autoUpdateCheck")
                .and_then(|v| v.as_bool())
                .unwrap_or(true),
        );
    }
}

/// Windows keeps the login entry as a full path to the executable, and it is
/// written once — when the switch is flipped. Anything that moves the binary
/// (an install over a portable copy, a version that lands in a new folder, a
/// build that was toggled on from `target\debug`) leaves the entry pointing at
/// a path that no longer exists, and Windows then skips it without a word: the
/// switch still reads "on" while nothing starts. Re-asserting the stored
/// preference on every launch keeps the entry pointing at the running binary.
#[cfg(desktop)]
fn reconcile_autostart(app: &AppHandle) {
    use tauri_plugin_autostart::ManagerExt;

    let Some(wanted) = app
        .store(SETTINGS_STORE_FILE)
        .ok()
        .and_then(|store| store.get(SETTINGS_KEY))
        .and_then(|value| value.get("autostart").and_then(|flag| flag.as_bool()))
    else {
        return;
    };

    let manager = app.autolaunch();
    let outcome = if wanted {
        manager.enable()
    } else if manager.is_enabled().unwrap_or(false) {
        manager.disable()
    } else {
        Ok(())
    };
    if let Err(err) = outcome {
        eprintln!("autostart reconcile failed: {err}");
    }
}

fn flush_state(app: &AppHandle, reason: &str) -> bool {
    let Some(shared) = app.try_state::<Arc<Shared>>().map(|s| s.inner().clone()) else {
        return false;
    };
    if shared.shutting_down.swap(true, Ordering::AcqRel) {
        return false;
    }

    // Device thumbnails are recoverable Windows metadata, not session state.
    // Keeping base64 images here would make every graceful shutdown rewrite a
    // potentially multi-megabyte JSON store.
    let mut last_snapshot = shared.last_snapshot.lock().unwrap().clone();
    if let Some(snapshot) = &mut last_snapshot {
        for device in snapshot
            .devices
            .iter_mut()
            .chain(snapshot.online.iter_mut())
        {
            device.image = None;
        }
    }
    let payload = serde_json::json!({
        "reason": reason,
        "exitedAtMs": now_ms(),
        "lastReading": shared.last.lock().unwrap().clone(),
        "lastSnapshot": last_snapshot,
    });

    store_write(app, SESSION_KEY, payload);
    true
}

fn graceful_shutdown(app: &AppHandle, reason: &str) {
    flush_state(app, reason);
    app.exit(0);
}

/// True only for the launch the device-arrival task makes (see
/// `scripts/device-trigger`). That instance exists to watch one receiver and is
/// meant to exit with it, because a scheduled task starts it again on the next
/// plug-in. A normal or autostart launch has no such task behind it: quitting
/// there means the tray icon disappears minutes after login — as soon as the
/// mouse sleeps or the headset is switched off — and never comes back.
fn launched_for_dongle() -> bool {
    std::env::args().any(|arg| arg == ARG_REQUIRE_DONGLE)
}

fn poll_loop(app: AppHandle, shared: Arc<Shared>) {
    loop {
        let poll_started = Instant::now();
        shared.scanning.store(true, Ordering::Release);
        let previous = shared.last_snapshot.lock().unwrap().clone();
        // Publish each live reader batch immediately, retaining cards that
        // have not answered yet. The complete result below can remove them.
        let mut snapshot = devices::read_all_with_partial(true, |partial| {
            if !partial
                .devices
                .iter()
                .any(|device| device.ok || device.present)
            {
                return;
            }
            let mut displayed = devices::overlay_previous(partial, previous.as_ref());
            devices::keep_known_names(&mut displayed);
            *shared.last_snapshot.lock().unwrap() = Some(displayed.clone());
            *shared.last.lock().unwrap() = Some(displayed.primary.clone());
            apply_tray(&app, &shared);
            if listener_alive(&app) {
                let _ = app.emit(EVENT_BATTERY, &displayed.primary);
                let _ = app.emit(EVENT_DEVICES, &displayed);
            }
        });
        shared.scanning.store(false, Ordering::Release);
        devices::keep_known_names(&mut snapshot);
        apply_charge_state(&app, &shared, &mut snapshot);
        for d in &snapshot.devices {
            let line = match (d.ok, d.percent) {
                (true, Some(p)) => format!(
                    "[poll] {} OK {}%{}{} ({}) {}",
                    d.brand.label(),
                    p,
                    if d.full {
                        " FULL"
                    } else if d.charging {
                        " CHARGING"
                    } else {
                        ""
                    },
                    if d.unverified { " UNVERIFIED" } else { "" },
                    d.transport,
                    d.product
                ),
                _ => format!(
                    "[poll] {} FAIL present={} err={}",
                    d.brand.label(),
                    d.present,
                    d.error.as_deref().unwrap_or("-")
                ),
            };
            devices::diagnostics::emit_line(&line);
        }
        *shared.last.lock().unwrap() = Some(snapshot.primary.clone());
        *shared.last_snapshot.lock().unwrap() = Some(snapshot.clone());
        apply_tray(&app, &shared);
        notify_low_battery(&app, &shared, &snapshot);

        if listener_alive(&app) {
            let _ = app.emit(EVENT_BATTERY, &snapshot.primary);
            let _ = app.emit(EVENT_DEVICES, &snapshot);
        }

        let fresh = newly_connected(&mut shared.last_seen_ms.lock().unwrap(), &snapshot.online, now_ms());
        if !fresh.is_empty() {
            notify_connected(&app, &shared, &fresh);
        }
        if !snapshot.online.is_empty() {
            shared.misses.store(0, Ordering::Relaxed);
            shared.connected.store(true, Ordering::Release);
        } else if shared.connected.load(Ordering::Acquire)
            && shared.misses.fetch_add(1, Ordering::AcqRel) + 1 >= DISCONNECT_STRIKES
        {
            shared.connected.store(false, Ordering::Release);
            shared.misses.store(0, Ordering::Relaxed);
        }

        let radio = snapshot.devices.iter().any(|d| d.present);
        shared.radio_present.store(radio, Ordering::Release);
        if radio {
            shared.dongle_misses.store(0, Ordering::Relaxed);
            shared.dongle_seen.store(true, Ordering::Release);
        } else if shared.exit_with_radio.load(Ordering::Acquire)
            && shared.dongle_seen.load(Ordering::Acquire)
            && shared.dongle_misses.fetch_add(1, Ordering::AcqRel) + 1 >= DISCONNECT_STRIKES
        {
            graceful_shutdown(&app, "radio-removed");
            return;
        }

        // Full hardware dumps are debug-only; routine diagnostics are cheap.
        devices::diagnostics::run_poll_diagnostics();

        wait_for_next_poll(&shared, poll_started);
    }
}

fn wait_for_next_poll(shared: &Shared, poll_started: Instant) {
    // Count scan time toward the configured cadence. A fast reader should not
    // need to wait a whole extra interval just because another reader was slow.
    // Give the hardware at least one second of rest after a long scan.
    let rest_started = Instant::now();
    let mut requested = shared.refresh_requested.lock().unwrap();
    while !*requested {
        let until_cadence = shared
            .poll_interval()
            .checked_sub(poll_started.elapsed())
            .unwrap_or_default();
        let until_rest = Duration::from_secs(1)
            .checked_sub(rest_started.elapsed())
            .unwrap_or_default();
        let remaining = until_cadence.max(until_rest);
        if remaining.is_zero() {
            break;
        }
        let (guard, _) = shared
            .wake
            .wait_timeout(requested, remaining)
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        requested = guard;
    }
    *requested = false;
}

/// Deep scan for hardware whose battery byte the user can confirm by sight.
#[tauri::command(async)]
fn scan_devices(state: State<'_, Arc<Shared>>) -> Vec<DeviceCandidate> {
    let answered = state
        .last_snapshot
        .lock()
        .unwrap()
        .as_ref()
        .map(|snapshot| {
            snapshot
                .devices
                .iter()
                .filter(|device| device.ok && device.vendor_id != 0)
                .map(|device| (device.vendor_id, device.product_id))
                .collect()
        })
        .unwrap_or_default();
    devices::discover::scan_except(&answered)
}

#[tauri::command]
fn learned_devices() -> Vec<LearnedDevice> {
    devices::learned::all()
}

#[tauri::command]
fn add_learned_device(
    state: State<'_, Arc<Shared>>,
    device: LearnedDevice,
) -> Result<Vec<LearnedDevice>, String> {
    let list = devices::learned::add(device)?;
    state.nudge(true);
    Ok(list)
}

#[tauri::command]
fn remove_learned_device(
    state: State<'_, Arc<Shared>>,
    id: String,
) -> Result<Vec<LearnedDevice>, String> {
    let list = devices::learned::remove(&id)?;
    state.nudge(true);
    Ok(list)
}

#[tauri::command]
fn last_reading(state: State<'_, Arc<Shared>>) -> Option<BatteryReading> {
    state.last.lock().unwrap().clone()
}

#[tauri::command]
fn last_devices(state: State<'_, Arc<Shared>>) -> Option<DeviceSnapshot> {
    state.last_snapshot.lock().unwrap().clone()
}

/// Change a mouse's DPI, stage or report rate. The reply is what the mouse
/// holds afterwards, read back from it; the published snapshot is patched at
/// once so every window shows it without waiting for the next poll.
#[tauri::command(async)]
fn set_mouse_setting(
    app: AppHandle,
    state: State<'_, Arc<Shared>>,
    target: String,
    change: MouseChange,
) -> Result<MouseConfig, String> {
    let config = devices::apply_mouse_change(&target, &change)?;
    devices::diagnostics::emit_line(&format!(
        "[mouse] {target} set {change:?} -> dpi {:?} stage {:?} rate {:?}",
        config.dpi, config.stage, config.polling_hz
    ));
    let patched = {
        let mut guard = state.last_snapshot.lock().unwrap();
        guard.as_mut().map(|snapshot| {
            for device in snapshot.devices.iter_mut() {
                if device.mouse_config.as_ref().is_some_and(|c| c.target == config.target) {
                    device.mouse_config = Some(config.clone());
                }
            }
            snapshot.clone()
        })
    };
    if let Some(snapshot) = patched {
        if listener_alive(&app) {
            let _ = app.emit(EVENT_DEVICES, &snapshot);
        }
    }
    Ok(config)
}

#[tauri::command]
fn refresh_now(state: State<'_, Arc<Shared>>) {
    // A scan that started before a cable was unplugged may contain the old
    // endpoint. Queue one more pass in that case; the user should not need to
    // click Refresh twice to observe the new wireless connection.
    state.nudge(true);
}

#[tauri::command]
fn set_poll_seconds(state: State<'_, Arc<Shared>>, seconds: u64) {
    state
        .poll_seconds
        .store(seconds.clamp(MIN_POLL_SECONDS, 3600), Ordering::Relaxed);
    state.nudge(false);
}

#[tauri::command]
fn set_notification_sound(state: State<'_, Arc<Shared>>, enabled: bool) {
    state.notify_sound.store(enabled, Ordering::Relaxed);
}

/// Turn experimental (unverified) device settings on or off, then poll again
/// so cards gain or lose their settings at once.
#[tauri::command]
fn set_experimental_devices(state: State<'_, Arc<Shared>>, enabled: bool) {
    devices::set_experimental(enabled);
    state.nudge(true);
}

/// Write a device report to the desktop and show it in Explorer. It holds
/// what is needed to add support for a device and nothing that identifies the
/// person: IDs, HID layouts and what Battery Hub saw, without serial numbers
/// or device paths.
#[tauri::command(async)]
fn create_device_report(app: AppHandle, state: State<'_, Arc<Shared>>) -> Result<String, String> {
    let snapshot = state.last_snapshot.lock().unwrap().clone();
    let report = devices::report::build(snapshot.as_ref(), env!("CARGO_PKG_VERSION"));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let path = dir.join(format!("battery-hub-device-report-{}.json", now_ms() / 1000));
    std::fs::write(&path, text).map_err(|e| e.to_string())?;
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .arg(format!("/select,{}", path.display()))
            .spawn();
    }
    Ok(path.display().to_string())
}

/// What became of a report: where its copy was saved, and whether it reached
/// the developer.
#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct ReportOutcome {
    path: String,
    sent: bool,
    error: Option<String>,
}

/// The report relay (`scripts/report-relay`), built in from
/// `report-relay.url` or `BATTERY_HUB_REPORT_RELAY`. It holds the developer's
/// Discord webhook; this binary never does.
const REPORT_RELAY: Option<&str> = option_env!("BATTERY_HUB_REPORT_RELAY");
/// One report every few minutes at most, so a stuck button cannot flood it.
const REPORT_COOLDOWN_MS: u64 = 5 * 60 * 1000;
/// The relay refuses anything larger; saying so here saves the upload.
const REPORT_MAX_BYTES: usize = 1024 * 1024;
static LAST_REPORT_SENT_MS: AtomicU64 = AtomicU64::new(0);

/// Only an https relay is used, and never a Discord webhook itself: a build
/// configured with one would publish it to everyone who has the exe.
fn usable_relay(url: Option<&str>) -> Option<&str> {
    url.map(str::trim).filter(|url| {
        let lower = url.to_ascii_lowercase();
        lower.starts_with("https://") && !lower.contains("/api/webhooks/")
    })
}

fn report_relay() -> Option<&'static str> {
    usable_relay(REPORT_RELAY)
}

/// Whether reports can be sent to the developer from this build.
#[tauri::command]
fn device_report_can_send() -> bool {
    report_relay().is_some()
}

/// What the relay's answer means to the person who pressed the button.
fn relay_error(status: u16) -> String {
    match status {
        413 => "The report is larger than the relay accepts.".into(),
        429 => "Too many reports were sent just now; try again in a few minutes.".into(),
        400..=499 => format!("The relay refused the report ({status})."),
        _ => format!("The relay is unavailable ({status})."),
    }
}

/// Save the device report to the desktop and send it to the developer through
/// the report relay. The report holds device names, USB ids and HID layouts —
/// no serial numbers, device paths or personal data.
#[tauri::command]
async fn send_device_report(app: AppHandle, state: State<'_, Arc<Shared>>) -> Result<ReportOutcome, String> {
    let snapshot = state.last_snapshot.lock().unwrap().clone();
    let report = devices::report::build(snapshot.as_ref(), env!("CARGO_PKG_VERSION"));
    let text = serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?;
    let dir = app
        .path()
        .desktop_dir()
        .or_else(|_| app.path().document_dir())
        .map_err(|e| e.to_string())?;
    let path = dir.join(format!("battery-hub-device-report-{}.json", now_ms() / 1000));
    std::fs::write(&path, &text).map_err(|e| e.to_string())?;
    let path_text = path.display().to_string();
    let Some(relay) = report_relay() else {
        return Ok(ReportOutcome { path: path_text, sent: false, error: None });
    };
    let now = now_ms();
    let last = LAST_REPORT_SENT_MS.load(Ordering::Relaxed);
    if last != 0 && now.saturating_sub(last) < REPORT_COOLDOWN_MS {
        return Ok(ReportOutcome {
            path: path_text,
            sent: false,
            error: Some("A report was just sent; try again in a few minutes.".into()),
        });
    }
    let body = serde_json::to_vec(&report).map_err(|e| e.to_string())?;
    if body.len() > REPORT_MAX_BYTES {
        return Ok(ReportOutcome {
            path: path_text,
            sent: false,
            error: Some(relay_error(413)),
        });
    }
    let sent = tauri::async_runtime::spawn_blocking(move || -> Result<(), String> {
        let version = env!("CARGO_PKG_VERSION");
        let response = reqwest::blocking::Client::builder()
            .timeout(Duration::from_secs(20))
            .user_agent(format!("BatteryHub/{version}"))
            .build()
            .map_err(|e| e.to_string())?
            .post(relay)
            .header("content-type", "application/json")
            .header("x-battery-hub-version", version)
            .body(body)
            .send()
            .map_err(|e| e.to_string())?;
        if response.status().is_success() {
            Ok(())
        } else {
            Err(relay_error(response.status().as_u16()))
        }
    })
    .await
    .map_err(|e| e.to_string())?;
    match sent {
        Ok(()) => {
            LAST_REPORT_SENT_MS.store(now, Ordering::Relaxed);
            Ok(ReportOutcome { path: path_text, sent: true, error: None })
        }
        Err(error) => Ok(ReportOutcome { path: path_text, sent: false, error: Some(error) }),
    }
}

/// Store a sound the user picked, or clear it when given nothing.
#[tauri::command]
fn set_notification_sound_file(kind: SoundKind, data: Option<Vec<u8>>) -> Result<bool, String> {
    let path = sound_file_path(kind).ok_or("No writable app data directory.")?;
    match data {
        Some(bytes) => {
            if bytes.is_empty() {
                return Err("The file is empty.".into());
            }
            if bytes.len() > SOUND_FILE_MAX {
                return Err("The file is larger than 5 MB.".into());
            }
            // RIFF/WAVE is what PlaySound plays; anything else would be stored
            // and then quietly do nothing, which is worse than saying so.
            if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
                return Err("Only WAV files can be played.".into());
            }
            std::fs::write(&path, bytes).map_err(|err| err.to_string())?;
            Ok(true)
        }
        None => {
            let _ = std::fs::remove_file(&path);
            Ok(false)
        }
    }
}

/// Play what a notification would play, so the choice can be heard before one
/// arrives — which is otherwise a matter of waiting for a battery to run down.
#[tauri::command]
fn test_notification_sound(app: AppHandle, state: State<'_, Arc<Shared>>, kind: SoundKind) {
    let tr = state.locale.lock().unwrap().starts_with("tr");
    let (title, body) = match (tr, kind) {
        (true, SoundKind::Full) => ("Battery Hub", "Şarj tamamlandı — ses denemesi"),
        (true, SoundKind::Low) => ("Battery Hub", "Düşük pil — ses denemesi"),
        (false, SoundKind::Full) => ("Battery Hub", "Charging complete — sound test"),
        (false, SoundKind::Low) => ("Battery Hub", "Low battery — sound test"),
    };
    let toast = with_sound(
        &state,
        app.notification().builder().title(title).body(body),
        kind,
    );
    match toast.show() {
        Ok(()) => devices::diagnostics::emit_line("[notify] test sent"),
        Err(err) => devices::diagnostics::emit_line(&format!("[notify] test FAILED — {err}")),
    }
}

#[tauri::command]
fn update_status(updates: State<'_, Arc<updater::UpdateState>>) -> updater::UpdateStatus {
    updates.status()
}

#[tauri::command]
fn set_auto_update_check(updates: State<'_, Arc<updater::UpdateState>>, enabled: bool) {
    updates.set_auto_check(enabled);
}

/// The "Check now" button: asks GitHub straight away, whatever the schedule.
#[tauri::command]
async fn check_for_update(
    app: AppHandle,
    updates: State<'_, Arc<updater::UpdateState>>,
) -> Result<updater::UpdateStatus, String> {
    let updates = updates.inner().clone();
    updater::check(&app, &updates, now_ms()).await?;
    Ok(updates.status())
}

/// Download, verify and run the new setup program. It replaces this process,
/// so on success nothing returns; the state is saved first.
#[tauri::command]
async fn install_update(
    app: AppHandle,
    updates: State<'_, Arc<updater::UpdateState>>,
) -> Result<(), String> {
    let updates = updates.inner().clone();
    let flush_app = app.clone();
    updater::install(&app, &updates, move || {
        flush_state(&flush_app, "update-install");
    })
    .await
}

/// For a copy that cannot update itself: the release page, in the browser.
#[tauri::command]
fn open_releases_page() {
    #[cfg(windows)]
    {
        let _ = std::process::Command::new("explorer")
            .arg(updater::RELEASES_URL)
            .spawn();
    }
}

fn announce_update(app: &AppHandle, update: &updater::UpdateInfo) {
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

#[tauri::command]
fn apply_localization(
    app: AppHandle,
    state: State<'_, Arc<Shared>>,
    locale: String,
    show: String,
    settings: String,
    quit: String,
    empty: String,
) {
    let _ = (show, settings, quit, empty);
    *state.locale.lock().unwrap() = locale;
    *state.last_tooltip.lock().unwrap() = String::new();
    *state.last_tray_fingerprint.lock().unwrap() = String::new();
    apply_tray(&app, &state);
}

#[tauri::command]
async fn lookup_device_image(app: AppHandle, brand: String, model: String) -> Result<Option<String>, String> {
    // The product database bundled with the app answers first, offline.
    if let Some(path) = image_db::bundled_path(&brand, &model) {
        // A missing asset resolves to index.html; only real PNG bytes count.
        if let Some(asset) = app
            .asset_resolver()
            .get(path)
            .filter(|asset| asset.bytes.starts_with(&[0x89, b'P', b'N', b'G']))
        {
            use base64::Engine as _;
            let encoded = base64::engine::general_purpose::STANDARD.encode(&asset.bytes);
            return Ok(Some(format!("data:image/png;base64,{encoded}")));
        }
    }
    tauri::async_runtime::spawn_blocking(move || image_db::product(&brand, &model))
        .await
        .map_err(|err| err.to_string())
}

/// One colour of a model in the bundled product database.
#[derive(serde::Serialize)]
struct DeviceColour {
    name: String,
    image: String,
}

/// The colours a model comes in, each with its picture, so a card can show
/// the user's own one. Empty when the database knows a single colour.
#[tauri::command]
fn device_colours(app: AppHandle, brand: String, model: String) -> Vec<DeviceColour> {
    use base64::Engine as _;
    image_db::bundled_colours(&brand, &model)
        .into_iter()
        .filter_map(|(name, path)| {
            let asset = app.asset_resolver().get(path)?;
            asset.bytes.starts_with(&[0x89, b'P', b'N', b'G']).then(|| DeviceColour {
                name,
                image: format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(&asset.bytes)),
            })
        })
        .collect()
}

#[tauri::command]
async fn lookup_brand_logo(brand: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || image_db::logo(&brand))
        .await
        .map_err(|err| err.to_string())
}

// Async on purpose: these can rebuild the main window, and building a webview
// from a synchronous command deadlocks on Windows — the window came up black
// and would not close.
#[tauri::command]
async fn show_dashboard(app: AppHandle) {
    hide_tray_card(&app);
    show_main_window(&app);
}

#[tauri::command]
async fn open_dashboard_settings(app: AppHandle) {
    hide_tray_card(&app);
    show_main_window(&app);
    let _ = app.emit(EVENT_OPEN_SETTINGS, ());
}

#[tauri::command]
fn quit_app(app: AppHandle) {
    graceful_shutdown(&app, "user-quit");
}

#[tauri::command]
fn close_to_tray(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        close_window_to_tray(&window.as_ref().window_ref());
    }
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    // Support path: run the add-device scan, write the result to
    // diagnostics.log and exit without starting the UI.
    if std::env::args().any(|arg| arg == ARG_SCAN_DEVICES) {
        let started = Instant::now();
        let found = devices::discover::scan();
        devices::diagnostics::emit_line(&format!(
            "[scan] {} candidate(s) in {:.1}s",
            found.len(),
            started.elapsed().as_secs_f32()
        ));
        for candidate in &found {
            devices::diagnostics::emit_line(&format!(
                "[scan] {}",
                serde_json::to_string(candidate).unwrap_or_default()
            ));
        }
        return;
    }

    let shared = Arc::new(Shared::new());

    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            if argv
                .iter()
                .any(|arg| arg == ARG_REQUIRE_DONGLE || arg == ARG_MINIMIZED)
            {
                return;
            }
            // Opened by hand: this is no longer a watcher the device-arrival
            // task may throw away when the receiver goes.
            if let Some(shared) = app.try_state::<Arc<Shared>>() {
                shared.exit_with_radio.store(false, Ordering::Release);
            }
            show_main_window(app);
        }))
        .plugin(tauri_plugin_store::Builder::new().build())
        .plugin(tauri_plugin_notification::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .manage(shared)
        .manage(Arc::new(updater::UpdateState::default()))
        .invoke_handler(tauri::generate_handler![
            scan_devices,
            learned_devices,
            add_learned_device,
            remove_learned_device,
            last_reading,
            last_devices,
            refresh_now,
            set_mouse_setting,
            set_poll_seconds,
            set_notification_sound,
            set_experimental_devices,
            create_device_report,
            send_device_report,
            device_report_can_send,
            set_notification_sound_file,
            test_notification_sound,
            notification_status,
            app_store_get,
            app_store_set,
            apply_localization,
            lookup_device_image,
            device_colours,
            lookup_brand_logo,
            show_dashboard,
            open_dashboard_settings,
            quit_app,
            close_to_tray,
            update_status,
            set_auto_update_check,
            check_for_update,
            install_update,
            open_releases_page
        ])
        .on_window_event(|window, event| {
            if window.label() == TRAY_CARD_LABEL {
                match event {
                    WindowEvent::Focused(true) => {
                        TRAY_CARD_ARMED.store(true, Ordering::Release);
                    }
                    WindowEvent::Focused(false)
                        if TRAY_CARD_ARMED.swap(false, Ordering::AcqRel) =>
                    {
                        hide_tray_card(window.app_handle());
                    }
                    _ => {}
                }
                return;
            }
            match event {
            // Let close proceed so WebView2 is destroyed. Process stays via prevent_exit.
            WindowEvent::CloseRequested { .. } => {
                WINDOW_READY.store(false, Ordering::Release);
            }
            WindowEvent::Destroyed => {
                WINDOW_READY.store(false, Ordering::Release);
            }
            // Minimize → destroy webview (never hide).
            WindowEvent::Resized(_)
                if WINDOW_READY.load(Ordering::Acquire)
                    && window.is_minimized().unwrap_or(false)
                    && window.is_visible().unwrap_or(false) =>
            {
                let _ = window.unminimize();
                close_window_to_tray(window);
            }
            _ => {}
            }
        })
        .setup(move |app| {
            if std::env::args().any(|arg| arg == ARG_REQUIRE_DONGLE)
                && !devices::any_radio_present()
            {
                std::process::exit(0);
            }

            #[cfg(desktop)]
            {
                use tauri_plugin_autostart::MacosLauncher;
                app.handle().plugin(tauri_plugin_autostart::init(
                    MacosLauncher::LaunchAgent,
                    Some(vec!["--minimized"]),
                ))?;
                reconcile_autostart(app.handle());
                #[cfg(windows)]
                register_toast_identity(app.handle());
            }

            devices::diagnostics::emit_line(&format!(
                "[notify] Windows notification status: {}",
                notification_status(app.handle().clone())
            ));

            // Bildirim izni yoksa iste; aksi halde `.show()` sessizce başarısız olur
            // ve düşük pil uyarısı hiç görünmez.
            {
                let notifier = app.notification();
                match notifier.permission_state() {
                    Ok(PermissionState::Granted) => {}
                    Ok(_) => {
                        if let Err(err) = notifier.request_permission() {
                            devices::diagnostics::emit_line(&format!(
                                "[notify] permission request failed: {err}"
                            ));
                        }
                    }
                    Err(err) => devices::diagnostics::emit_line(&format!(
                        "[notify] permission state unavailable: {err}"
                    )),
                }
            }

            let state = app.state::<Arc<Shared>>().inner().clone();
            load_settings_from_store(app.handle(), &state);
            load_charge_history(app.handle(), &state);
            let mut tray = TrayIconBuilder::with_id(TRAY_ID)
                .show_menu_on_left_click(false)
                .tooltip("Battery Hub")
                .on_tray_icon_event(|tray, event| {
                    match event {
                    TrayIconEvent::Click {
                        button: MouseButton::Right,
                        button_state: MouseButtonState::Up,
                        position,
                        ..
                    } => {
                        show_tray_card(tray.app_handle(), position);
                    }
                    TrayIconEvent::DoubleClick {
                        button: MouseButton::Left,
                        ..
                    }
                    | TrayIconEvent::Click {
                        button: MouseButton::Left,
                        button_state: MouseButtonState::Up,
                        ..
                    } => {
                        hide_tray_card(tray.app_handle());
                        show_main_window(tray.app_handle());
                    }
                    _ => {}
                }});

            // The battery artwork is tall, and the tray renders it at 16 px:
            // use the square-cropped variant so it does not shrink to a sliver.
            const TRAY_ICON: &[u8] = include_bytes!("../icons/tray.png");
            match tauri::image::Image::from_bytes(TRAY_ICON) {
                Ok(icon) => tray = tray.icon(icon),
                Err(err) => {
                    eprintln!("tray icon unavailable, falling back: {err}");
                    if let Some(icon) = app.default_window_icon().cloned() {
                        tray = tray.icon(icon);
                    }
                }
            }
            tray.build(app)?;

            let silent_launch =
                std::env::args().any(|arg| arg == ARG_REQUIRE_DONGLE || arg == ARG_MINIMIZED);
            if silent_launch {
                // Autostart/device watcher stays in the tray without keeping
                // WebView2 resident.
                if let Some(window) = app.get_webview_window("main") {
                    let _ = window.close();
                }
            } else {
                // An explicit user launch should actually open the dashboard;
                // its cards will fill as the first readings arrive.
                show_main_window(app.handle());
            }

            // A cable going in (to charge) or a headset switching on is seen at
            // once instead of at the next timed poll.
            #[cfg(windows)]
            {
                let device_wake = Arc::downgrade(&state);
                let _ = device_watch::start(move || {
                    if let Some(shared) = device_wake.upgrade() {
                        shared.nudge(true);
                    }
                });
            }
            let inventory_wake = Arc::downgrade(&state);
            devices::on_bluetooth_inventory_update(move || {
                if let Some(shared) = inventory_wake.upgrade() {
                    shared.nudge(true);
                }
            });
            state.scanning.store(true, Ordering::Release);
            let handle = app.handle().clone();
            std::thread::spawn(move || poll_loop(handle, state));
            updater::spawn_loop(
                app.handle().clone(),
                app.state::<Arc<updater::UpdateState>>().inner().clone(),
                now_ms,
                announce_update,
                devices::diagnostics::emit_line,
            );

            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            RunEvent::Exit => {
                flush_state(app, "process-exit");
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    const MINUTE: u64 = 60 * 1000;

    #[test]
    fn open_dashboard_polls_for_cable_handoffs_without_changing_tray_cadence() {
        assert_eq!(effective_poll_seconds(60, true, false, true, true), 5);
        assert_eq!(effective_poll_seconds(60, false, false, true, true), 10);
        assert_eq!(effective_poll_seconds(60, false, true, true, true), 8);
        assert_eq!(effective_poll_seconds(10, true, false, true, true), 5);
        assert_eq!(effective_poll_seconds(60, false, false, false, true), 10);
        assert_eq!(effective_poll_seconds(60, false, false, false, false), 60);
    }

    fn watch_at(percent: u8, now: u64) -> ChargeWatch {
        ChargeWatch {
            peak: percent,
            since_ms: now,
            climbed: false,
            stale: false,
            active: true,
            completion_seen: false,
        }
    }

    #[test]
    fn a_charge_that_climbs_keeps_its_flag() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(60, start);
        for (minute, percent) in [(2u64, 61u8), (4, 62), (7, 63), (30, 70)] {
            let now = start + minute * MINUTE;
            assert_eq!(judge_charge(&mut watch, percent, now), Charge::Filling);
        }
        assert!(watch.climbed);
    }

    /// The Ajazz case, from its own log: the receiver repeated "92%, charging"
    /// for a quarter of an hour with the mouse on the desk.
    #[test]
    fn a_claim_that_never_gains_a_point_stops_being_believed() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        assert_eq!(
            judge_charge(&mut watch, 92, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
        // And stays disbelieved rather than flapping back a window later.
        assert_eq!(
            judge_charge(&mut watch, 92, start + 5 * CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
    }

    /// Also from the log: 95 → 94 → 93 → 92, claiming the cable throughout.
    /// Nothing on a charger loses charge, so this needs no waiting period.
    #[test]
    fn a_level_falling_under_the_claim_ends_it_at_once() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 95, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 93, start + 2 * MINUTE),
            Charge::Disbelieved
        );
    }

    /// One point of wobble is ordinary on a gauge read off the cell voltage.
    #[test]
    fn a_single_point_of_wobble_is_not_a_fall() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(60, start);
        assert_eq!(
            judge_charge(&mut watch, 61, start + MINUTE),
            Charge::Filling
        );
        assert_eq!(
            judge_charge(&mut watch, 60, start + 2 * MINUTE),
            Charge::Filling
        );
    }

    #[test]
    fn a_disbelieved_claim_is_taken_back_once_the_level_gains() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(80, start);
        assert_eq!(
            judge_charge(&mut watch, 80, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );
        let moved = start + CHARGE_GRACE_MS + MINUTE;
        assert_eq!(judge_charge(&mut watch, 81, moved), Charge::Filling);
    }

    /// A device that drained while the flag was stuck on must not need to climb
    /// all the way back to the old peak before a real charge is believed.
    #[test]
    fn a_charge_after_a_drain_is_believed_from_the_new_level() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 88, start + MINUTE),
            Charge::Disbelieved
        );
        assert_eq!(watch.peak, 88, "the peak follows the level down");
        assert_eq!(
            judge_charge(&mut watch, 89, start + 2 * MINUTE),
            Charge::Filling
        );
    }

    /// A gauge that tops out below 99 still needs the stall. 99 itself is the
    /// ceiling and is full as soon as it is reported.
    #[test]
    fn a_stall_near_full_after_a_real_climb_is_a_finished_charge() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(96, start);
        assert_eq!(
            judge_charge(&mut watch, 97, start + MINUTE),
            Charge::Filling
        );
        let settled = start + MINUTE + FULL_STALL_MS;
        assert_eq!(judge_charge(&mut watch, 97, settled), Charge::Full);
    }

    /// 99 is a real gauge reading. Promoting it to 100 made every device near
    /// the top flicker between the hardware's 99 and a number we invented.
    #[test]
    fn ninety_nine_stays_the_reported_level() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(90, start);
        assert_eq!(
            judge_charge(&mut watch, 99, start + MINUTE),
            Charge::Filling
        );
        assert!(watch.climbed);
        assert!(!claim_full_completion(&mut watch, Charge::Filling));
    }

    /// The phantom the log shows: 95% sat there claiming the cable, never
    /// climbed, and the old rule announced a charge that never happened.
    #[test]
    fn a_stall_near_full_that_never_climbed_announces_nothing() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(95, start);
        assert_eq!(
            judge_charge(&mut watch, 95, start + FULL_STALL_MS),
            Charge::Disbelieved
        );
        assert!(!completed_on_unplug(&watch));
    }

    /// The Ajazz flag does not sit still: it goes out for a poll or two and
    /// comes back. Handing each return a fresh grace period puts the bolt back
    /// on the card for three minutes at a time, forever.
    #[test]
    fn a_flickering_claim_does_not_buy_another_grace_period() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        assert_eq!(
            judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS),
            Charge::Disbelieved
        );

        // The flag drops, then comes back an hour later on the same level.
        watch.active = false;
        let again = start + 60 * MINUTE;
        reactivate(&mut watch, again);
        assert_eq!(
            judge_charge(&mut watch, 92, again),
            Charge::Disbelieved,
            "the same echo must not read as a fresh claim"
        );
    }

    /// But a charge that really starts later still gets believed: the level is
    /// what clears it, and the level is what a real charge moves.
    #[test]
    fn a_real_charge_after_a_flicker_is_still_believed() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(92, start);
        judge_charge(&mut watch, 92, start + CHARGE_GRACE_MS);
        watch.active = false;
        let again = start + 60 * MINUTE;
        reactivate(&mut watch, again);
        assert_eq!(judge_charge(&mut watch, 93, again), Charge::Filling);
    }

    #[test]
    fn a_hundred_percent_is_full_however_it_got_there() {
        let start = 10 * MINUTE;
        let mut watch = watch_at(96, start);
        assert_eq!(judge_charge(&mut watch, 100, start + MINUTE), Charge::Full);
        assert!(full_charge_due(&watch, Charge::Full));
    }

    #[test]
    fn startup_at_full_is_not_a_new_completion() {
        let mut watch = watch_at(100, 0);
        let decision = judge_charge(&mut watch, 100, MINUTE);
        assert_eq!(decision, Charge::Full);
        assert!(!full_charge_due(&watch, decision));
        assert!(!claim_full_completion(&mut watch, decision));
        assert!(!full_level_transition(None, 100));
        assert!(!full_level_transition(Some(100), 100));
    }

    #[test]
    fn a_full_gauge_after_the_dongle_was_unplugged_is_recorded() {
        let mut seen = HashMap::new();
        assert!(!note_level(&mut seen, "mouse", 41));
        // The dongle is out: nothing removes the last level.
        assert_eq!(seen.get("mouse"), Some(&41));
        assert!(note_level(&mut seen, "mouse", 100));
        assert!(!note_level(&mut seen, "mouse", 100));
    }

    #[test]
    fn sustained_full_claim_produces_one_completion_event() {
        let mut watch = watch_at(99, 0);
        let decision = judge_charge(&mut watch, 100, MINUTE);
        assert!(claim_full_completion(&mut watch, decision));
        let next = judge_charge(&mut watch, 100, 2 * MINUTE);
        assert!(!claim_full_completion(&mut watch, next));
    }

    #[test]
    fn full_transition_works_without_charging_flag() {
        assert!(full_level_transition(Some(99), 100));
        assert!(full_level_transition(Some(96), 100));
        assert!(!full_level_transition(Some(99), 99));
    }

    #[test]
    fn unplug_does_not_rearm_the_same_full_notification() {
        assert!(!full_can_rearm(Some(94), false, true));
        assert!(full_can_rearm(Some(94), false, false));
        assert!(!full_can_rearm(Some(97), false, false));
        assert!(full_pending_is_recent(0, FULL_NOTIFICATION_PENDING_MS));
        assert!(!full_pending_is_recent(0, FULL_NOTIFICATION_PENDING_MS + 1));
    }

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

    #[test]
    fn one_model_keeps_one_history_across_cable_and_dongle() {
        let brand = devices::Brand::new("Razer");
        let wireless = DeviceReading::ok(brand.clone(), "Viper V3", "2.4 GHz", 40, false)
            .identified_as("receiver:dongle", "Razer", "Viper V3");
        let wired = DeviceReading::ok(brand.clone(), "Viper V3", "USB", 100, true)
            .identified_as("usb:cable", "Razer", "Viper V3");
        assert_eq!(
            charge_history_key(&wireless, std::slice::from_ref(&wireless)),
            charge_history_key(&wired, std::slice::from_ref(&wired))
        );
        assert_ne!(
            charge_history_key(&wireless, &[wireless.clone(), wired.clone()]),
            charge_history_key(&wired, &[wireless.clone(), wired.clone()])
        );
        let mut kept = ChargeHistoryEntry {
            full_at_ms: Some(5_000),
            full_percent: Some(100),
            last_percent: Some(100),
            ..Default::default()
        };
        merge_history(
            &mut kept,
            ChargeHistoryEntry {
                full_at_ms: Some(1_000),
                last_percent: Some(40),
                ..Default::default()
            },
        );
        assert_eq!(kept.full_at_ms, Some(5_000));
        assert_eq!(kept.last_percent, Some(100));
    }

    #[test]
    fn a_second_full_report_does_not_move_the_recorded_time() {
        let mut history = ChargeHistoryEntry::default();
        assert!(update_charge_history_entry(
            &mut history, false, true, Some(100), true, false, 1_000,
        ));
        assert!(!update_charge_history_entry(
            &mut history, false, true, Some(100), true, false, 9_000,
        ));
        assert_eq!(history.full_at_ms, Some(1_000));
        assert_eq!(history.consumed_percent, Some(0));
    }

    #[test]
    fn a_top_up_is_dated_by_the_cable_coming_out() {
        let mut history = ChargeHistoryEntry {
            full_at_ms: Some(1_000),
            full_percent: Some(100),
            last_percent: Some(99),
            ..Default::default()
        };
        assert!(!update_charge_history_entry(
            &mut history, true, true, Some(100), true, false, 50_000,
        ));
        assert_eq!(history.full_at_ms, Some(1_000));
        assert!(update_charge_history_entry(
            &mut history, false, false, Some(100), true, true, 90_000,
        ));
        assert_eq!(history.full_at_ms, Some(90_000));
        assert_eq!(history.consumed_percent, Some(0));
    }

    #[test]
    fn endpoint_key_distinguishes_identical_models() {
        let brand = devices::Brand::new("Aula");
        let first = DeviceReading::ok(brand.clone(), "F75", "Bluetooth", 30, false).identified_as(
            "endpoint-a",
            "Aula",
            "F75",
        );
        let second = DeviceReading::ok(brand, "F75", "Bluetooth", 10, false).identified_as(
            "endpoint-b",
            "Aula",
            "F75",
        );
        assert_ne!(device_state_key(&first), device_state_key(&second));
    }

    #[test]
    fn reports_go_to_an_https_relay_and_never_to_a_webhook() {
        assert_eq!(
            usable_relay(Some(" https://relay.example.workers.dev/report ")),
            Some("https://relay.example.workers.dev/report")
        );
        assert_eq!(usable_relay(Some("http://relay.example/report")), None);
        assert_eq!(usable_relay(Some("https://discord.com/api/webhooks/1/x")), None);
        assert_eq!(usable_relay(Some("https://DISCORDAPP.com/API/WEBHOOKS/1/x")), None);
        assert_eq!(usable_relay(None), None);
        // Whatever this build was given, it is not a webhook.
        assert!(REPORT_RELAY.is_none_or(|url| !url.to_ascii_lowercase().contains("/api/webhooks/")));
    }

    #[test]
    fn relay_refusals_read_as_reasons() {
        assert!(relay_error(429).contains("try again"));
        assert!(relay_error(413).contains("larger"));
        assert!(relay_error(400).contains("400"));
        assert!(relay_error(502).contains("unavailable"));
    }

    #[test]
    fn webview_store_access_is_limited_to_known_file_key_pairs() {
        assert!(allowed_app_store("settings.json", "settings"));
        assert!(allowed_app_store("logos.json", "logos"));
        assert!(allowed_app_store("card-images.json", "cardImages"));
        assert!(!allowed_app_store("session.json", "lastSession"));
        assert!(!allowed_app_store("../../other.json", "settings"));
        assert!(!allowed_app_store("settings.json", "other"));
    }

    #[test]
    fn unplugging_after_a_real_charge_announces_it() {
        let mut watch = watch_at(97, 0);
        watch.climbed = true;
        assert!(completed_on_unplug(&watch));
        watch.peak = 60;
        assert!(!completed_on_unplug(&watch));
    }

    #[test]
    fn a_cable_reading_that_stands_still_near_full_keeps_its_bolt() {
        let mut radio = watch_at(99, 0);
        assert_eq!(judge_charge_on(&mut radio, 99, CHARGE_GRACE_MS, false), Charge::Disbelieved);
        let mut cable = watch_at(99, 0);
        assert_eq!(judge_charge_on(&mut cable, 99, CHARGE_GRACE_MS, true), Charge::Filling);
        assert_eq!(judge_charge_on(&mut cable, 96, CHARGE_GRACE_MS + 1, true), Charge::Disbelieved);
    }

    #[test]
    fn a_device_plugged_in_full_is_dated_when_it_comes_off_but_not_announced() {
        let mut watch = watch_at(100, 0);
        assert!(!completed_on_unplug(&watch));
        assert!(left_the_cable_full(&watch));
        watch.stale = true;
        assert!(!left_the_cable_full(&watch));
        let low = watch_at(60, 0);
        assert!(!left_the_cable_full(&low));
    }

    #[test]
    fn unplugging_after_a_disbelieved_claim_announces_nothing() {
        let mut watch = watch_at(97, 0);
        watch.climbed = true;
        watch.stale = true;
        assert!(!completed_on_unplug(&watch));
    }

    #[test]
    fn charge_history_tracks_full_time_and_live_runtime() {
        let mut history = ChargeHistoryEntry::default();
        assert!(update_charge_history_entry(
            &mut history,
            true,
            true,
            Some(100),
            true,
            false,
            1_000,
        ));
        assert_eq!(history.full_at_ms, Some(1_000));
        assert!(!history.cycle_complete);
        assert!(!update_charge_history_entry(
            &mut history,
            false,
            false,
            Some(80),
            false,
            false,
            3_601_000,
        ));
        assert_eq!(history.last_runtime_ms, Some(3_600_000));
        assert_eq!(history.full_percent, Some(100));
        assert_eq!(history.consumed_percent, Some(20));
    }

    #[test]
    fn the_drain_rate_is_learned_without_a_full_charge() {
        let mut history = ChargeHistoryEntry::default();
        let minute = 60_000;
        // Never seen full: 80 % down to 76 % over forty minutes of use.
        update_charge_history_entry(&mut history, false, false, Some(80), false, false, 0);
        for i in 1..=40u64 {
            let level = 80 - (i / 10) as u8;
            update_charge_history_entry(&mut history, false, false, Some(level), false, false, i * minute);
        }
        assert_eq!(history.drain_points, Some(4));
        assert_eq!(history.drain_ms, Some(40 * minute));
        // Charging teaches nothing; a long gap is not use.
        update_charge_history_entry(&mut history, true, false, Some(90), false, false, 41 * minute);
        update_charge_history_entry(&mut history, false, false, Some(90), false, false, 41 * minute + 3_600_000);
        assert_eq!(history.drain_ms, Some(40 * minute));
    }

    #[test]
    fn only_time_in_use_counts_toward_the_estimate() {
        let mut history = ChargeHistoryEntry::default();
        let minute = 60_000;
        update_charge_history_entry(&mut history, true, true, Some(100), true, false, 0);
        // Read every minute for ten minutes: ten minutes of use.
        for i in 1..=10 {
            update_charge_history_entry(&mut history, false, false, Some(99), false, false, i * minute);
        }
        assert_eq!(history.active_ms, Some(10 * minute));
        // A night asleep (no reads), then awake again: the gap is not use.
        update_charge_history_entry(&mut history, false, false, Some(98), false, false, 10 * minute + 8 * 3_600_000);
        assert_eq!(history.active_ms, Some(10 * minute));
        update_charge_history_entry(&mut history, false, false, Some(98), false, false, 11 * minute + 8 * 3_600_000);
        assert_eq!(history.active_ms, Some(11 * minute));
        // On the cable it is charging, not use; the cycle closes with its time.
        update_charge_history_entry(&mut history, true, false, Some(60), false, false, 12 * minute + 8 * 3_600_000);
        assert_eq!(history.previous_active_ms, Some(11 * minute));
        // A new full charge starts the count again.
        update_charge_history_entry(&mut history, true, true, Some(100), true, false, 9 * 3_600_000);
        assert_eq!(history.active_ms, Some(0));
    }

    #[test]
    fn next_charge_freezes_the_previous_battery_runtime() {
        let mut history = ChargeHistoryEntry {
            full_at_ms: Some(1_000),
            ..Default::default()
        };
        assert!(update_charge_history_entry(
            &mut history,
            true,
            false,
            Some(25),
            false,
            false,
            172_801_000,
        ));
        assert_eq!(history.last_runtime_ms, Some(172_800_000));
        assert_eq!(history.previous_runtime_ms, Some(172_800_000));
        assert_eq!(history.consumed_percent, Some(75));
        assert_eq!(history.previous_consumed_percent, Some(75));
        assert!(history.cycle_complete);
    }

    #[test]
    fn unplug_sag_does_not_lower_the_recorded_full_level() {
        let mut history = ChargeHistoryEntry::default();
        assert!(update_charge_history_entry(
            &mut history,
            false,
            false,
            Some(88),
            true,
            true,
            5_000,
        ));
        assert_eq!(history.full_percent, Some(100));
        assert_eq!(history.consumed_percent, Some(0));
        assert!(!update_charge_history_entry(
            &mut history,
            false,
            false,
            Some(70),
            false,
            false,
            9_000_000,
        ));
        assert_eq!(history.consumed_percent, Some(30));
    }
}
