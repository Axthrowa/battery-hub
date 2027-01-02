// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Full-charge times, runtimes and the learned drain rate, kept per device
//! model in `charge-history.json` by the tray process.

use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};

use tauri::AppHandle;
use tauri_plugin_store::StoreExt;

use crate::charge::FULL_ENOUGH;
use crate::devices::{Brand, DeviceReading, DeviceSnapshot};
use crate::notify::{can_alert_for, low_threshold};
use crate::{LockExt, Shared};

#[derive(Debug, Clone, Default, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
#[serde(default)]
pub(crate) struct ChargeHistoryEntry {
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
    pub(crate) last_percent: Option<u8>,
    /// Time in use since the full charge (see `ACTIVE_GAP_MS`), and that of
    /// the last completed cycle.
    active_ms: Option<u64>,
    previous_active_ms: Option<u64>,
    /// Points used and time in use over the device's recent life, whatever
    /// the charge it started from: the learned drain rate. Halved together
    /// once the time passes `DRAIN_WINDOW_MS`, so newer use counts more.
    drain_points: Option<u32>,
    drain_ms: Option<u64>,
    /// The level the next drop is counted from, and when it was noted.
    drain_from: Option<(u8, u64)>,
    /// The same drain split by the report rate the mouse ran at (Hz to
    /// points and time), so a game at 4 kHz is not judged by desktop use.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    drain_by_rate: BTreeMap<u16, (u32, u64)>,
    /// The same drain while a game ran, by its executable, so the warning
    /// before a match uses what that game really costs.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    drain_by_game: BTreeMap<String, (u32, u64)>,
    /// When the device was last read, to tell use from a gap.
    last_read_ms: Option<u64>,
    /// Completed full-to-recharge cycles long enough to measure, oldest
    /// first: what the battery's health is estimated from.
    pub(crate) cycles: Vec<CycleRecord>,
}

/// The charge a device is on now, for the CSV export.
pub(crate) struct CurrentCharge {
    pub(crate) full_at_ms: Option<u64>,
    pub(crate) active_ms: Option<u64>,
    pub(crate) consumed: Option<u8>,
    pub(crate) runtime_ms: Option<u64>,
}

impl ChargeHistoryEntry {
    pub(crate) fn current(&self) -> CurrentCharge {
        CurrentCharge {
            full_at_ms: self.full_at_ms,
            active_ms: self.active_ms,
            consumed: self.consumed_percent,
            runtime_ms: self.last_runtime_ms,
        }
    }
}

/// One measured cycle: when it ended, the time in use and the points it took.
#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CycleRecord {
    pub(crate) ended_ms: u64,
    pub(crate) active_ms: u64,
    pub(crate) consumed: u8,
}

impl CycleRecord {
    /// Hours of use a full 100 points would have given at this cycle's rate.
    pub(crate) fn hours_per_full(self) -> f32 {
        self.active_ms as f32 / 3_600_000.0 * 100.0 / f32::from(self.consumed.max(1))
    }
}

/// A cycle that used less, or ran for less time, says too little about the
/// cell: one reading of jitter is a large share of a small drop.
const MIN_CYCLE_CONSUMED: u8 = 30;
const MIN_CYCLE_ACTIVE_MS: u64 = 3_600_000;
const MAX_CYCLES: usize = 60;
/// How long the record has to span before a change in it means ageing.
const MIN_HEALTH_SPAN_MS: u64 = 30 * 24 * 3_600_000;
const MIN_HEALTH_CYCLES: usize = 4;

/// Hours of use per full charge lately, and the capacity that implies
/// against the earliest cycles on record. Both are estimates, and only
/// offered once there are enough cycles over a long enough time.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Health {
    pub(crate) hours_per_full: f32,
    pub(crate) capacity_percent: Option<u8>,
    /// When the trend reaches 80% of the first cycles' runtime, the usual
    /// end-of-life mark for a lithium cell; `None` without a falling trend.
    pub(crate) fade_at_ms: Option<u64>,
}

/// Further out than this the line says nothing worth showing.
const MAX_FORECAST_MS: u64 = 5 * 365 * 24 * 3_600_000;

/// A least-squares line through hours per full charge over time, and the
/// moment it crosses 80% of the earliest cycles' figure.
pub(crate) fn fade_forecast(cycles: &[CycleRecord]) -> Option<u64> {
    let first = cycles.first()?.ended_ms;
    let last = cycles.last()?.ended_ms;
    if cycles.len() < MIN_HEALTH_CYCLES || last.saturating_sub(first) < MIN_HEALTH_SPAN_MS {
        return None;
    }
    let points: Vec<(f64, f64)> = cycles
        .iter()
        .map(|c| (c.ended_ms.saturating_sub(first) as f64, f64::from(c.hours_per_full())))
        .collect();
    let n = points.len() as f64;
    let mean_x = points.iter().map(|p| p.0).sum::<f64>() / n;
    let mean_y = points.iter().map(|p| p.1).sum::<f64>() / n;
    let spread: f64 = points.iter().map(|p| (p.0 - mean_x).powi(2)).sum();
    if spread <= 0.0 {
        return None;
    }
    let slope = points.iter().map(|p| (p.0 - mean_x) * (p.1 - mean_y)).sum::<f64>() / spread;
    if slope >= 0.0 {
        return None;
    }
    let k = (cycles.len() / 2).clamp(1, 3);
    let baseline = f64::from(median(cycles[..k].iter().map(|c| c.hours_per_full()).collect()));
    let intercept = mean_y - slope * mean_x;
    let crossing = (0.8 * baseline - intercept) / slope;
    // Already past the mark: there is no date ahead to warn about.
    if crossing < (last - first) as f64 {
        return None;
    }
    let at = first as f64 + crossing;
    (at - last as f64 <= MAX_FORECAST_MS as f64).then_some(at as u64)
}

fn median(mut values: Vec<f32>) -> f32 {
    values.sort_by(|a, b| a.total_cmp(b));
    let mid = values.len() / 2;
    if values.len().is_multiple_of(2) {
        (values[mid - 1] + values[mid]) / 2.0
    } else {
        values[mid]
    }
}

pub(crate) fn health(cycles: &[CycleRecord]) -> Option<Health> {
    if cycles.is_empty() {
        return None;
    }
    let hours: Vec<f32> = cycles.iter().map(|c| c.hours_per_full()).collect();
    let recent_n = hours.len().min(3);
    let hours_per_full = median(hours[hours.len() - recent_n..].to_vec());
    let span = cycles[cycles.len() - 1].ended_ms.saturating_sub(cycles[0].ended_ms);
    let capacity_percent = (cycles.len() >= MIN_HEALTH_CYCLES && span >= MIN_HEALTH_SPAN_MS).then(|| {
        // Disjoint ends of the record: at least two cycles each, three at most.
        let k = (hours.len() / 2).min(3);
        let baseline = median(hours[..k].to_vec());
        let recent = median(hours[hours.len() - k..].to_vec());
        ((recent / baseline).min(1.0) * 100.0).round() as u8
    });
    Some(Health {
        hours_per_full,
        capacity_percent,
        fade_at_ms: fade_forecast(cycles),
    })
}

/// Two reads at most this far apart mean the device was on in between; a
/// longer gap is sleep, power off or the app not running.
const ACTIVE_GAP_MS: u64 = 5 * 60 * 1000;
/// How much use the learned drain rate remembers before older use fades.
const DRAIN_WINDOW_MS: u64 = 48 * 3_600_000;
/// A drop faster than this is an unplug sag or a reconnect, not use.
const MAX_POINTS_PER_HOUR: u64 = 60;
/// A gauge may swing this far up without having been charged.
const FLICKER_POINTS: u8 = 2;

/// Follow a physical endpoint when Windows exposes one. Legacy vendor readers
/// without one fall back to their hardware and product identity.
pub(crate) fn device_state_key(device: &DeviceReading) -> String {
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
        || name.contains("receiver")
        || name.contains("dongle")
        || crate::devices::generic_model(&name)
}

fn model_history_key(device: &DeviceReading) -> Option<String> {
    model_key(device, char::is_alphanumeric)
}

/// `letter` says which characters of the name are part of the key.
fn model_key(device: &DeviceReading, letter: fn(char) -> bool) -> Option<String> {
    let raw = if device.model.trim().is_empty() {
        device.product.as_str()
    } else {
        device.model.as_str()
    };
    if generic_product_name(raw) {
        return None;
    }
    let name = raw.chars().filter(|c| letter(*c)).collect::<String>().to_lowercase();
    if name.len() < 2 {
        return None;
    }
    let brand = device.brand_label.trim().to_ascii_lowercase();
    Some(format!("model:{brand}:{name}"))
}

/// Model name shared by the cable and the dongle, including while both are
/// visible. Two wireless devices with that same name keep separate endpoint
/// keys so a pair of identical mice does not collapse into one history.
pub(crate) fn charge_history_key(device: &DeviceReading, snapshot: &[DeviceReading]) -> String {
    let Some(model_key) = model_history_key(device) else {
        return device_state_key(device);
    };
    let mates: Vec<&DeviceReading> = snapshot
        .iter()
        .filter(|other| other.ok && !other.receiver_only)
        .filter(|other| model_history_key(other).as_deref() == Some(model_key.as_str()))
        .collect();
    let usb = |reading: &&DeviceReading| reading.transport.eq_ignore_ascii_case("usb");
    // shortcut: a second identical mouse on the cable still shares this key with the dongle one; split when a device id can tell the two bodies apart.
    if mates.len() <= 1 || (mates.len() == 2 && mates.iter().any(usb) && mates.iter().any(|reading| !usb(reading))) {
        model_key
    } else {
        device_state_key(device)
    }
}

/// What a card's things are kept under: its pictures, pin and place by
/// `identity`, its records and alert choices by `history_key`.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CardKeys {
    pub(crate) identity: String,
    pub(crate) history_key: String,
}

/// The keys this device had up to 0.7.0, which left every letter outside a-z
/// out of a name. `None` for a name without such letters.
fn former_keys(device: &DeviceReading) -> Option<CardKeys> {
    if device.model.is_ascii() && device.product.is_ascii() {
        return None;
    }
    let mut old = DeviceReading { image: None, ..device.clone() };
    if old.brand == Brand::generic() {
        if let Some(brand) = Brand::cut_short(&old.product) {
            old.brand_label = brand.label();
        }
    }
    Some(CardKeys {
        identity: crate::hud::identity(&old),
        history_key: model_key(&old, |c| c.is_ascii_alphanumeric()).unwrap_or_else(|| device_state_key(&old)),
    })
}

/// Carry what is kept under a device's old keys over to its new ones.
pub(crate) fn move_records(shared: &Shared, from: &CardKeys, to: &CardKeys) {
    adopt_endpoint_history(&mut shared.charge_history.locked(), &to.history_key, &from.history_key);
    shared.samples.locked().rename(&from.history_key, &to.history_key);
    shared.alerts.locked().rename(from, to);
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
    // Merge drain statistics: keep the entry with more accumulated data.
    if old.drain_ms.unwrap_or(0) > keep.drain_ms.unwrap_or(0) {
        keep.drain_points = old.drain_points;
        keep.drain_ms = old.drain_ms;
        keep.drain_by_rate = old.drain_by_rate;
        keep.drain_by_game = old.drain_by_game;
    }
}

pub(crate) fn adopt_endpoint_history(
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

const CHARGE_HISTORY_STORE_FILE: &str = "charge-history.json";
const CHARGE_HISTORY_KEY: &str = "devices";

pub(crate) fn load_charge_history(app: &AppHandle, shared: &Shared) {
    LAST_SAVE_MS.store(crate::now_ms(), Ordering::Relaxed);
    let Ok(store) = app.store(CHARGE_HISTORY_STORE_FILE) else {
        return;
    };
    let Some(value) = store.get(CHARGE_HISTORY_KEY) else {
        return;
    };
    match serde_json::from_value::<HashMap<String, ChargeHistoryEntry>>(value) {
        Ok(history) => {
            let mut seen = shared.last_valid_percent.locked();
            for (key, entry) in &history {
                if let Some(level) = entry.last_percent {
                    seen.insert(key.clone(), level);
                }
            }
            drop(seen);
            *shared.charge_history.locked() = history;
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

#[cfg(test)]
fn update_charge_history_entry(
    entry: &mut ChargeHistoryEntry,
    charging: bool,
    full: bool,
    percent: Option<u8>,
    finished: bool,
    unplugged: bool,
    now: u64,
) -> bool {
    update_charge_history_entry_at(entry, charging, full, percent, finished, unplugged, None, None, now)
}

/// Games remembered per device; the least played one gives way.
const MAX_GAMES: usize = 30;

/// Points used since the last counted drop. Its pace is judged over that whole
/// time, not over the gap between two reads, which may be seconds.
fn points_dropped(from: &mut Option<(u8, u64)>, level: u8, now: u64) -> u8 {
    let Some((mark, since)) = *from else {
        *from = Some((level, now));
        return 0;
    };
    if level >= mark && level - mark <= FLICKER_POINTS {
        return 0;
    }
    *from = Some((level, now));
    let used = mark.saturating_sub(level);
    if u64::from(used) * 3_600_000 > MAX_POINTS_PER_HOUR * now.saturating_sub(since) {
        return 0;
    }
    used
}

/// Add one stretch of use to a (points, ms) record, halving both once it
/// spans the drain window so newer use counts more.
fn learn(slot: &mut (u32, u64), used: u8, gap: u64) {
    slot.0 += u32::from(used);
    slot.1 += gap;
    if slot.1 > DRAIN_WINDOW_MS {
        slot.0 /= 2;
        slot.1 /= 2;
    }
}

/// `rate_hz` is the mouse's report rate at this reading, when it tells it;
/// `game` the executable of a game running now.
#[allow(clippy::too_many_arguments)]
fn update_charge_history_entry_at(
    entry: &mut ChargeHistoryEntry,
    charging: bool,
    full: bool,
    percent: Option<u8>,
    finished: bool,
    unplugged: bool,
    rate_hz: Option<u16>,
    game: Option<&str>,
    now: u64,
) -> bool {
    let prior = entry.last_percent;
    if let Some(level) = percent {
        entry.last_percent = Some(level);
        // Time in use: awake, off the cable, read again within a few minutes.
        let gap = entry.last_read_ms.map(|last| now.saturating_sub(last)).filter(|gap| *gap <= ACTIVE_GAP_MS);
        if charging || gap.is_none() {
            entry.drain_from = None;
        }
        let used = if charging { 0 } else { points_dropped(&mut entry.drain_from, level, now) };
        if let Some(gap) = gap {
            if !charging && entry.full_at_ms.is_some() && !entry.cycle_complete {
                entry.active_ms = Some(entry.active_ms.unwrap_or(0) + gap);
            }
            if !charging {
                // Any drop in use teaches the rate, full charge or not.
                let mut points = entry.drain_points.unwrap_or(0) + u32::from(used);
                let mut time = entry.drain_ms.unwrap_or(0) + gap;
                if time > DRAIN_WINDOW_MS {
                    points /= 2;
                    time /= 2;
                }
                entry.drain_points = Some(points);
                entry.drain_ms = Some(time);
                if let Some(hz) = rate_hz {
                    learn(entry.drain_by_rate.entry(hz).or_insert((0, 0)), used, gap);
                }
                if let Some(game) = game {
                    let game = game.to_ascii_lowercase();
                    if !entry.drain_by_game.contains_key(&game) && entry.drain_by_game.len() >= MAX_GAMES {
                        // Make room by forgetting the game least played.
                        if let Some(least) = entry.drain_by_game.iter().min_by_key(|(_, s)| s.1).map(|(k, _)| k.clone()) {
                            entry.drain_by_game.remove(&least);
                        }
                    }
                    learn(entry.drain_by_game.entry(game).or_insert((0, 0)), used, gap);
                }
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
        if let (Some(active_ms), Some(consumed)) = (entry.active_ms, entry.consumed_percent) {
            if consumed >= MIN_CYCLE_CONSUMED && active_ms >= MIN_CYCLE_ACTIVE_MS {
                entry.cycles.push(CycleRecord {
                    ended_ms: now,
                    active_ms,
                    consumed,
                });
                if entry.cycles.len() > MAX_CYCLES {
                    entry.cycles.remove(0);
                }
            }
        }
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

pub(crate) fn apply_charge_history(
    app: &AppHandle,
    shared: &Shared,
    snapshot: &mut DeviceSnapshot,
    finished: &[String],
    unplugged: &[String],
    now: u64,
) {
    // The game in front, whose matches teach their own drain.
    let game = shared.game_status.locked().active.as_ref().map(|active| active.exe.clone());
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
    for (device, (key, _)) in snapshot.devices.iter_mut().zip(&keys) {
        // Not the key another device here goes by now.
        let Some(from) = former_keys(device).filter(|from| !keys.iter().any(|(other, _)| *other == from.history_key)) else {
            continue;
        };
        move_records(shared, &from, &CardKeys { identity: crate::hud::identity(device), history_key: key.clone() });
        device.moved_from = Some(from);
    }

    let mut history = shared.charge_history.locked();
    for (device, (key, endpoint)) in snapshot.devices.iter_mut().zip(keys) {
        adopt_endpoint_history(&mut history, &key, &endpoint);
        device.low_threshold = Some(low_threshold(shared, device, &key));
        device.history_key = Some(key.clone());
        let eligible = can_alert_for(device);
        if eligible {
            let entry = history.entry(key.clone()).or_default();
            changed |= update_charge_history_entry_at(
                entry,
                device.charging,
                device.full,
                device.percent,
                finished.contains(&key) || unplugged.contains(&key),
                unplugged.contains(&key),
                device.mouse_config.as_ref().and_then(|config| config.polling_hz),
                game.as_deref(),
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
            device.drain_by_rate = entry.drain_by_rate.clone();
            device.drain_by_game = entry.drain_by_game.clone();
            device.battery_runtime_complete = entry.cycle_complete;
            if let Some(found) = health(&entry.cycles) {
                device.hours_per_full = Some(found.hours_per_full);
                device.health_percent = found.capacity_percent;
                device.health_fade_at_ms = found.fade_at_ms;
            }
        }
    }

    // Every poll teaches the drain and time in use; without a periodic save a
    // restart (an update) lost everything learned since the last charge event.
    if changed || crate::store::records_due(LAST_SAVE_MS.load(Ordering::Relaxed), now) {
        save_charge_history(app, &history);
        LAST_SAVE_MS.store(now, Ordering::Relaxed);
    }
}

static LAST_SAVE_MS: AtomicU64 = AtomicU64::new(0);

/// Write the charge history now, at a clean quit.
pub(crate) fn flush_charge_history(app: &AppHandle, shared: &Shared) {
    save_charge_history(app, &shared.charge_history.locked());
    LAST_SAVE_MS.store(crate::now_ms(), Ordering::Relaxed);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::devices;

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
        let both = [wireless.clone(), wired.clone()];
        assert_eq!(charge_history_key(&wireless, &both), charge_history_key(&wired, &both));
        let second = DeviceReading::ok(brand.clone(), "Viper V3", "2.4 GHz", 10, false)
            .identified_as("receiver:other", "Razer", "Viper V3");
        let pair = [wireless.clone(), second.clone()];
        assert_ne!(charge_history_key(&wireless, &pair), charge_history_key(&second, &pair));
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

    fn named(name: &str) -> DeviceReading {
        DeviceReading::ok(devices::Brand::classify("", name), name, "2.4 GHz", 50, false).measured_on(0x1234, 0x5678)
    }

    #[test]
    fn names_that_differ_only_outside_a_to_z_have_their_own_history() {
        let key = |name: &str| charge_history_key(&named(name), &[]);
        assert_eq!(key("Мышь 2.4G"), "model:device:мышь24g");
        assert_eq!(key("Наушники 2.4G"), "model:device:наушники24g");
        assert_eq!(key("Kulaklık 2"), "model:device:kulaklık2");
        assert_eq!(key("Rampage X-1 Pro"), "model:rampage:rampagex1pro", "a plain name keeps its key");
    }

    #[test]
    fn a_device_is_still_found_under_its_former_keys() {
        let former = |name: &str| former_keys(&named(name)).map(|keys| (keys.identity, keys.history_key));
        let pair = |identity: &str, key: &str| Some((identity.to_string(), key.to_string()));
        assert_eq!(former("Kulaklık 2"), pair("Kulakl Kulaklık 2", "model:kulakl:kulaklk2"));
        assert_eq!(former("Мышь 2.4G"), pair("Device Мышь 2.4G", "model:device:24g"));
        assert_eq!(former("Наушники"), pair("Device Наушники", &device_state_key(&named("Наушники"))));
        assert_eq!(former("Rampage X-1 Pro"), None);
    }

    #[test]
    fn a_new_name_keeps_the_record_the_samples_and_the_alert_choices() {
        let shared = Shared::new();
        let keys = |identity: &str, key: &str| CardKeys { identity: identity.into(), history_key: key.into() };
        let (from, to) = (keys("Device Old", "model:device:old"), keys("Device New", "model:device:new"));
        let entry = ChargeHistoryEntry { full_at_ms: Some(7), ..Default::default() };
        shared.charge_history.locked().insert(from.history_key.clone(), entry);
        shared.samples.locked().record(&from.history_key, 60, false, 1_000);
        {
            let mut alerts = shared.alerts.locked();
            alerts.device_thresholds.insert(from.history_key.clone(), 35);
            alerts.device_sounds.insert(from.history_key.clone(), "silent".into());
            alerts.muted_devices = vec!["model:x:other".into(), from.history_key.clone()];
            alerts.hidden_devices.insert(from.identity.clone(), from.history_key.clone());
            alerts.pinned_devices = vec![from.identity.clone()];
        }
        move_records(&shared, &from, &to);
        assert_eq!(shared.charge_history.locked().get(&to.history_key).and_then(|entry| entry.full_at_ms), Some(7));
        assert_eq!(shared.samples.locked().since(&to.history_key, 0).len(), 1);
        let alerts = shared.alerts.locked();
        assert_eq!(alerts.device_thresholds.get(&to.history_key), Some(&35));
        assert_eq!(alerts.device_sounds.get(&to.history_key).map(String::as_str), Some("silent"));
        assert_eq!(alerts.muted_devices, ["model:x:other", "model:device:new"]);
        assert!(alerts.hides(&to.history_key) && !alerts.hides(&from.history_key));
        assert_eq!(alerts.pinned_devices, ["Device New"]);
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
    fn a_generic_windows_name_keeps_the_endpoint_key() {
        let brand = devices::Brand::new("Logitech");
        let mouse = DeviceReading::ok(brand, "Wireless Mouse", "Bluetooth", 40, false)
            .identified_as("endpoint-a", "Logitech", "Wireless Mouse");
        assert_eq!(
            charge_history_key(&mouse, std::slice::from_ref(&mouse)),
            device_state_key(&mouse)
        );
    }

    #[test]
    fn an_unplug_sag_is_not_learned_as_use() {
        let mut history = ChargeHistoryEntry::default();
        update_charge_history_entry(&mut history, true, true, Some(100), true, false, 0);
        update_charge_history_entry(&mut history, false, false, Some(88), true, true, 5_000);
        assert_eq!(history.drain_points.unwrap_or(0), 0);
        update_charge_history_entry(&mut history, false, false, Some(87), false, false, 65_000);
        assert_eq!(history.drain_points, Some(1));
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
    fn use_is_learned_however_often_the_device_is_read() {
        // The dashboard reads every 5 s, the tray just under a minute apart.
        for step in [5_000u64, 10_000, 30_000, 59_990, 60_000] {
            let mut history = ChargeHistoryEntry::default();
            for i in 0..=(40 * 60_000 / step) {
                let now = i * step;
                let level = 80 - (now / (9 * 60_000)) as u8;
                update_charge_history_entry(&mut history, false, false, Some(level), false, false, now);
            }
            assert_eq!(history.drain_points, Some(4), "read every {step} ms");
        }
    }

    #[test]
    fn a_gauge_that_flickers_is_not_use() {
        let mut history = ChargeHistoryEntry::default();
        let mut at = 0;
        let mut read = |charging, level| {
            at += 2 * 60_000;
            update_charge_history_entry(&mut history, charging, false, Some(level), false, false, at);
            history.drain_points.unwrap_or(0)
        };
        read(false, 50);
        for _ in 0..5 {
            assert_eq!(read(false, 49), 1);
            assert_eq!(read(false, 50), 1);
        }
        assert_eq!(read(false, 48), 2);
        // A wrong low level does not stop the learning once the real one is back.
        assert_eq!(read(false, 20), 2);
        read(false, 48);
        assert_eq!(read(false, 47), 3);
        // After a charge the count starts at the new level.
        read(true, 90);
        read(false, 90);
        assert_eq!(read(false, 89), 4);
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

    fn cycle(day: u64, hours: f32) -> CycleRecord {
        // 50 points used in `hours / 2` hours: `hours` per full charge.
        CycleRecord {
            ended_ms: day * 24 * 3_600_000,
            active_ms: (hours / 2.0 * 3_600_000.0) as u64,
            consumed: 50,
        }
    }

    #[test]
    fn health_compares_recent_cycles_with_the_first_ones() {
        assert_eq!(health(&[]), None);
        // One cycle: a rate, but no capacity yet.
        let one = health(&[cycle(0, 70.0)]).unwrap();
        assert!((one.hours_per_full - 70.0).abs() < 0.1);
        assert_eq!(one.capacity_percent, None);
        // Four cycles inside a fortnight: still too short a record.
        let short = [cycle(0, 70.0), cycle(4, 70.0), cycle(8, 60.0), cycle(12, 60.0)];
        assert_eq!(health(&short).unwrap().capacity_percent, None);
        // Over two months, from 70 h to about 60 h per charge: ≈ 86%.
        let aged = [cycle(0, 70.0), cycle(10, 70.0), cycle(30, 66.0), cycle(45, 60.0), cycle(60, 60.0)];
        let found = health(&aged).unwrap();
        assert_eq!(found.capacity_percent, Some(86));
        assert!((found.hours_per_full - 60.0).abs() < 0.1);
        // A battery that lasts longer than it used to is not over 100%.
        let better = [cycle(0, 50.0), cycle(20, 50.0), cycle(40, 70.0), cycle(60, 70.0)];
        assert_eq!(health(&better).unwrap().capacity_percent, Some(100));
    }

    #[test]
    fn a_falling_trend_is_projected_to_the_eighty_percent_mark() {
        let day = 24 * 3_600_000u64;
        // About 0.2 h less per charge each day, from 70 h: 56 h (80%) is
        // reached a little after the last cycle at day 60.
        let aged = [cycle(0, 70.0), cycle(10, 70.0), cycle(30, 66.0), cycle(45, 60.0), cycle(60, 60.0)];
        let at = fade_forecast(&aged).expect("a falling trend");
        assert!(at > 60 * day && at < 120 * day, "{} days", at / day);
        // One cycle dated before the first, by a clock that was wrong then: it
        // counts as the first day's, not as one far in the future.
        let mut mixed: Vec<CycleRecord> = aged.iter().map(|c| CycleRecord { ended_ms: c.ended_ms + day, ..*c }).collect();
        mixed.insert(1, CycleRecord { ended_ms: day - 1, ..mixed[1] });
        let at = fade_forecast(&mixed).expect("still a falling trend");
        assert!(at > 60 * day && at < 160 * day, "{} days", at / day);
        // Not falling, or too short a record: nothing to say.
        let better = [cycle(0, 50.0), cycle(20, 50.0), cycle(40, 70.0), cycle(60, 70.0)];
        assert_eq!(fade_forecast(&better), None);
        // Already below 80% of the first cycles: no date in the past.
        let faded = [cycle(0, 70.0), cycle(10, 68.0), cycle(30, 55.0), cycle(45, 50.0), cycle(60, 48.0)];
        assert_eq!(fade_forecast(&faded), None);
        assert_eq!(fade_forecast(&[cycle(0, 70.0), cycle(4, 60.0), cycle(8, 50.0), cycle(12, 40.0)]), None);
    }

    #[test]
    fn only_long_enough_cycles_are_recorded() {
        let hour = 3_600_000u64;
        let mut history = ChargeHistoryEntry::default();
        update_charge_history_entry(&mut history, true, true, Some(100), true, false, 0);
        // Ten hours of use in one-minute reads, 100 down to 40.
        let mut level = 100u8;
        for minute in 1..=600u64 {
            if minute % 10 == 0 {
                level -= 1;
            }
            update_charge_history_entry(&mut history, false, false, Some(level), false, false, minute * 60_000);
        }
        update_charge_history_entry(&mut history, true, false, Some(level), false, false, 601 * 60_000);
        assert_eq!(history.cycles.len(), 1);
        assert_eq!(history.cycles[0].consumed, 60);
        assert!((history.cycles[0].hours_per_full() - 16.67).abs() < 0.1);
        // A short top-up cycle teaches nothing about the cell.
        update_charge_history_entry(&mut history, true, true, Some(100), true, false, 20 * hour);
        update_charge_history_entry(&mut history, false, false, Some(95), false, false, 20 * hour + 60_000);
        update_charge_history_entry(&mut history, true, false, Some(95), false, false, 20 * hour + 120_000);
        assert_eq!(history.cycles.len(), 1);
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
