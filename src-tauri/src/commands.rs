// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Tauri commands the WebView calls that belong to no narrower module.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Instant;

use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_notification::NotificationExt;

use crate::devices::discover::DeviceCandidate;
use crate::devices::learned::LearnedDevice;
use crate::devices::{BatteryReading, DeviceSnapshot, MouseChange, MouseConfig};
use crate::history::{move_records, CardKeys};
use crate::notify::{sound_file_path, with_sound, SoundKind, SOUND_FILE_MAX};
use crate::poll::MIN_POLL_SECONDS;
use crate::store::{flush_state, graceful_shutdown};
use crate::tray::{
    apply_tray_later, close_window_to_tray, hide_tray_card, listener_alive, show_main_window,
};
use crate::{
    devices, image_db, now_ms, updater, LockExt, Shared, EVENT_DEVICES, EVENT_OPEN_DEVICE_SETTINGS,
};

/// Deep scan for hardware whose battery byte the user can confirm by sight.
#[tauri::command(async)]
pub(crate) fn scan_devices(state: State<'_, Arc<Shared>>) -> Vec<DeviceCandidate> {
    let answered = state
        .last_snapshot
        .locked()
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
pub(crate) fn learned_devices() -> Vec<LearnedDevice> {
    devices::learned::all()
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Taught {
    devices: Vec<LearnedDevice>,
    /// The old and the new keys when this gave a device already in the list
    /// another name: the dashboard moves its pictures and settings along.
    renamed: Option<(CardKeys, CardKeys)>,
}

#[tauri::command]
pub(crate) fn add_learned_device(app: AppHandle, state: State<'_, Arc<Shared>>, device: LearnedDevice) -> Result<Taught, String> {
    let to = device.card_keys();
    let from = devices::learned::all().iter().find(|known| known.id == device.id).map(LearnedDevice::card_keys);
    let devices = devices::learned::add(device)?;
    let renamed = from.filter(|from| *from != to).map(|from| (from, to));
    if let Some((from, to)) = &renamed {
        move_records(&state, from, to);
        crate::history::flush_charge_history(&app, &state);
        crate::samples::save(&app, &state, crate::now_ms(), true);
    }
    state.nudge(true);
    Ok(Taught { devices, renamed })
}

#[tauri::command]
pub(crate) fn remove_learned_device(
    state: State<'_, Arc<Shared>>,
    id: String,
) -> Result<Vec<LearnedDevice>, String> {
    let list = devices::learned::remove(&id)?;
    state.nudge(true);
    Ok(list)
}

#[tauri::command]
pub(crate) fn last_reading(state: State<'_, Arc<Shared>>) -> Option<BatteryReading> {
    state.last.locked().clone()
}

#[tauri::command]
pub(crate) fn last_devices(state: State<'_, Arc<Shared>>) -> Option<DeviceSnapshot> {
    state.last_snapshot.locked().clone()
}

/// Change a mouse's DPI, stage or report rate. The reply is what the mouse
/// holds afterwards, read back from it; the published snapshot is patched at
/// once so every window shows it without waiting for the next poll.
#[tauri::command(async)]
pub(crate) fn set_mouse_setting(
    app: AppHandle,
    state: State<'_, Arc<Shared>>,
    target: String,
    change: MouseChange,
) -> Result<MouseConfig, String> {
    crate::game_profile::user_change(&app, &state.restores_in_game, &change, || {
        let config = devices::apply_mouse_change(&target, &change)?;
        devices::diagnostics::emit_line(&format!(
            "[mouse] {target} set {change:?} -> dpi {:?} stage {:?} rate {:?}",
            config.dpi, config.stage, config.polling_hz
        ));
        publish_mouse_config(&app, &state, config.clone());
        Ok(config)
    })
}

/// What a Razer headset holds in its firmware; `None` for what it lacks.
#[tauri::command(async)]
pub(crate) fn razer_headset_settings(product_id: u16) -> Result<devices::razer_headset::HeadsetSettings, String> {
    devices::razer_headset::read(product_id)
}

/// Write a Razer headset's settings; the reply is read back from it.
#[tauri::command(async)]
pub(crate) fn set_razer_headset_settings(
    product_id: u16,
    settings: devices::razer_headset::HeadsetSettings,
) -> Result<devices::razer_headset::HeadsetSettings, String> {
    let applied = devices::razer_headset::apply(product_id, &settings)?;
    devices::diagnostics::emit_line(&format!("[razer headset] {product_id:#06x} set {applied:?}"));
    Ok(applied)
}

/// Put a mouse's new settings into the published snapshot, and keep them for a
/// poll that is still running.
pub(crate) fn patch_mouse_config(state: &Shared, config: devices::MouseConfig) -> Option<DeviceSnapshot> {
    let mut guard = state.last_snapshot.locked();
    let patched = guard.as_mut().map(|snapshot| {
        for device in snapshot.devices.iter_mut() {
            if device.mouse_config.as_ref().is_some_and(|c| c.target == config.target) {
                device.mouse_config = Some(config.clone());
            }
        }
        snapshot.clone()
    });
    state.applied_configs.locked().insert(config.target.clone(), (config, Instant::now()));
    patched
}

/// Put a mouse's new settings into the published snapshot at once, so every
/// window shows them without waiting for the next poll.
pub(crate) fn publish_mouse_config(app: &AppHandle, state: &Shared, config: devices::MouseConfig) {
    if let Some(snapshot) = patch_mouse_config(state, config) {
        if listener_alive(app) {
            let _ = app.emit(EVENT_DEVICES, &snapshot);
        }
    }
}

/// Settings → Games: the rules and the switch. Applied at once; a game
/// turned off mid-match is left straight away.
#[tauri::command]
pub(crate) fn set_game_profiles(state: State<'_, Arc<Shared>>, settings: crate::game_profile::GameProfileSettings) {
    let settings = settings.sanitized();
    let before = std::mem::replace(&mut *state.game_profiles.locked(), settings.clone());
    // The window sends its settings each time it opens, which is no change.
    if settings != before {
        state.game_signal(crate::game_profile::Signal::Settings);
    }
}

/// Settings → Games: drop a game found on its own from the list.
#[tauri::command]
pub(crate) fn forget_detected_game(app: AppHandle, state: State<'_, Arc<Shared>>, exe: String) {
    crate::game_profile::forget_detected(&app, &state, &exe);
}

#[tauri::command]
pub(crate) fn game_profile_status(state: State<'_, Arc<Shared>>) -> crate::game_profile::GameStatus {
    state.game_status.locked().clone()
}

#[tauri::command]
pub(crate) fn refresh_now(state: State<'_, Arc<Shared>>) {
    // A scan that started before a cable was unplugged may contain the old
    // endpoint. Queue one more pass in that case; the user should not need to
    // click Refresh twice to observe the new wireless connection.
    devices::quiet::reset();
    state.nudge(true);
}

#[tauri::command]
pub(crate) fn set_poll_seconds(state: State<'_, Arc<Shared>>, seconds: u64) {
    state
        .poll_seconds
        .store(seconds.clamp(MIN_POLL_SECONDS, 3600), Ordering::Relaxed);
    state.nudge(false);
}

#[tauri::command]
pub(crate) fn set_notification_sound(state: State<'_, Arc<Shared>>, enabled: bool) {
    state.notify_sound.store(enabled, Ordering::Relaxed);
}

/// What the passive learner is doing, per device it watches.
#[tauri::command]
pub(crate) fn assistant_status() -> Vec<devices::autolearn::Learning> {
    devices::autolearn::status(now_ms())
}

/// Let the learner read a device it stopped touching.
#[tauri::command]
pub(crate) fn assistant_retry(vendor_id: u16, product_id: u16) {
    devices::autolearn::retry(vendor_id, product_id);
}

/// Turn experimental (unverified) device settings on or off, then poll again
/// so cards gain or lose their settings at once. A mouse that could not get its
/// settings back after a game gets them now.
#[tauri::command]
pub(crate) fn set_experimental_devices(state: State<'_, Arc<Shared>>, enabled: bool) {
    if devices::set_experimental(enabled) {
        state.game_signal(crate::game_profile::Signal::Settings);
    }
    state.nudge(true);
}

/// Keep every device's settings as they are: this app then only reads.
/// Switched off, a mouse that was refused its settings after a game gets them.
#[tauri::command]
pub(crate) fn set_device_read_only(state: State<'_, Arc<Shared>>, enabled: bool) {
    if devices::set_read_only(enabled) {
        state.game_signal(crate::game_profile::Signal::Settings);
    }
}

/// Store a sound the user picked, or clear it when given nothing.
#[tauri::command]
pub(crate) fn set_notification_sound_file(kind: SoundKind, data: Option<Vec<u8>>) -> Result<bool, String> {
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
pub(crate) fn test_notification_sound(app: AppHandle, state: State<'_, Arc<Shared>>, kind: SoundKind) {
    let lang = crate::i18n::Lang::of(&state.locale.locked());
    let (title, body) = ("Battery Hub", lang.sound_test(matches!(kind, SoundKind::Full)));
    let toast = with_sound(
        &state,
        app.notification().builder().title(title).body(body),
        kind,
        None,
    );
    match toast.show() {
        Ok(()) => devices::diagnostics::emit_line("[notify] test sent"),
        Err(err) => devices::diagnostics::emit_line(&format!("[notify] test FAILED — {err}")),
    }
}

#[tauri::command]
pub(crate) fn update_status(updates: State<'_, Arc<updater::UpdateState>>) -> updater::UpdateStatus {
    updates.status()
}

#[tauri::command]
pub(crate) fn set_auto_update_check(updates: State<'_, Arc<updater::UpdateState>>, enabled: bool) {
    updates.set_auto_check(enabled);
}

/// The "Check now" button: asks GitHub straight away, whatever the schedule.
#[tauri::command]
pub(crate) async fn check_for_update(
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
pub(crate) async fn install_update(
    app: AppHandle,
    state: State<'_, Arc<Shared>>,
    updates: State<'_, Arc<updater::UpdateState>>,
) -> Result<(), String> {
    let updates = updates.inner().clone();
    let flushed = AtomicBool::new(false);
    updater::install(&app, &updates, || {
        flushed.store(flush_state(&app, "update-install"), Ordering::Relaxed);
    })
    .await
    .inspect_err(|_| {
        // The setup program did not start, so the app runs on: game profiles
        // work again, and the next quit saves and restores.
        if flushed.load(Ordering::Relaxed) {
            state.shutting_down.store(false, Ordering::Release);
        }
        // The card closed itself when the download began; without the
        // dashboard nothing else would show the reason.
        if app.get_webview_window("main").is_none() {
            crate::update_card::show(&app);
        }
    })
}

/// For a copy that cannot update itself: the release page, in the browser.
#[tauri::command]
pub(crate) fn open_releases_page() {
    #[cfg(windows)]
    {
        let _ = crate::trust::explorer()
            .arg(updater::RELEASES_URL)
            .spawn();
    }
}

#[tauri::command]
pub(crate) fn apply_localization(app: AppHandle, state: State<'_, Arc<Shared>>, locale: String) {
    *state.locale.locked() = locale;
    *state.last_tooltip.locked() = String::new();
    *state.last_tray_fingerprint.locked() = String::new();
    apply_tray_later(app, &state);
}

/// The alert choices from Settings, whenever they change: the tray raises
/// these toasts itself, with the window closed or not.
#[tauri::command]
pub(crate) fn set_alert_settings(app: AppHandle, state: State<'_, Arc<Shared>>, settings: crate::notify::AlertSettings) {
    crate::net::set_offline(settings.offline);
    *state.alerts.locked() = settings;
    // They decide which devices the tray shows.
    apply_tray_later(app, &state);
}

/// One device's readings over the last `days` days (30 at most), oldest
/// first, as `[seconds, percent, charging]`.
#[tauri::command]
pub(crate) fn battery_history(state: State<'_, Arc<Shared>>, key: String, days: u64) -> Vec<crate::samples::Sample> {
    let since = crate::now_ms().saturating_sub(days.min(30) * 24 * 3_600_000);
    state.samples.locked().since(&key, since)
}

/// The maker's stated battery life in hours, to set beside the measured one.
#[tauri::command]
pub(crate) fn device_rated_hours(brand: String, model: String) -> Option<f32> {
    image_db::bundled_rated_hours(&brand, &model)
}

/// Settings → General → Local API: start, move or stop the server. A port
/// that cannot be taken comes back as the reason.
#[tauri::command]
pub(crate) fn set_api_config(state: State<'_, Arc<Shared>>, mut config: crate::api::ApiConfig) -> Result<(), String> {
    config.token = crate::push::read_secret(crate::push::Secret::ApiToken).filter(|t| !t.is_empty());
    let snapshot = state.last_snapshot.locked().clone();
    state.api.apply(config, snapshot.as_ref())
}

#[derive(serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct AudioChoice {
    outputs: Vec<crate::audio::Output>,
    /// The output the headset's name matches, for "Automatic".
    matched: Option<String>,
}

/// The audio outputs Windows has now, which is the default, and which one
/// the headset named here would be switched to automatically.
#[tauri::command]
pub(crate) async fn audio_outputs(name: String, brand: String) -> Result<AudioChoice, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let outputs = crate::audio::outputs()?;
        let matched = crate::audio::match_output(&name, &brand, &outputs).map(|o| o.id.clone());
        Ok(AudioChoice { outputs, matched })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Settings → device → Audio output: the switch, and outputs picked by hand.
#[tauri::command]
pub(crate) fn set_audio_settings(state: State<'_, Arc<Shared>>, settings: crate::audio::AudioSettings) {
    state.audio.locked().settings = settings;
}

/// The Windows sounds an alert can use on this machine.
#[tauri::command]
pub(crate) fn system_sounds() -> Vec<String> {
    crate::notify::system_sounds()
}

#[tauri::command]
pub(crate) async fn lookup_device_image(app: AppHandle, brand: String, model: String) -> Result<Option<String>, String> {
    // The product database bundled with the app answers first: a cut-out
    // that ships with the app, or the maker's picture of that exact product.
    if let Some(found) = image_db::bundled_picture(&brand, &model) {
        let app = app.clone();
        let brand = brand.clone();
        let uri = tauri::async_runtime::spawn_blocking(move || colour_picture(&app, &brand, found))
            .await
            .map_err(|err| err.to_string())?;
        if uri.is_some() {
            return Ok(uri);
        }
    }
    tauri::async_runtime::spawn_blocking(move || image_db::product(&brand, &model))
        .await
        .map_err(|err| err.to_string())
}

/// A catalogue picture as a data URI: read from the app's assets, or
/// fetched from the maker's site (and kept) the first time.
fn colour_picture(app: &AppHandle, brand: &str, found: image_db::Picture) -> Option<String> {
    match found {
        image_db::Picture::Asset(path) => image_db::bundled_uri(&app.asset_resolver().get(path)?.bytes),
        image_db::Picture::Remote { url, cache_as } => image_db::catalog_download(brand, &cache_as, &url),
    }
}

/// One colour of a model in the bundled product database.
#[derive(serde::Serialize)]
pub(crate) struct DeviceColour {
    name: String,
    image: String,
}

#[derive(serde::Serialize)]
pub(crate) struct DeviceColours {
    colours: Vec<DeviceColour>,
    /// False when a picture did not arrive, so the window asks again.
    complete: bool,
}

/// The colours a model comes in, each with its picture, so a card can show
/// the user's own one. Empty when the database knows a single colour.
#[tauri::command]
pub(crate) async fn device_colours(app: AppHandle, brand: String, model: String) -> DeviceColours {
    // Each colour may be a download: all of them at once, kept in order.
    let jobs: Vec<_> = image_db::bundled_colours(&brand, &model)
        .into_iter()
        .map(|(name, found)| {
            let (app, brand) = (app.clone(), brand.clone());
            (name, tauri::async_runtime::spawn_blocking(move || colour_picture(&app, &brand, found)))
        })
        .collect();
    let mut colours = Vec::new();
    let mut complete = true;
    for (name, job) in jobs {
        match job.await {
            Ok(Some(image)) => colours.push(DeviceColour { name, image }),
            _ => complete = false,
        }
    }
    DeviceColours { colours, complete }
}

#[tauri::command]
pub(crate) async fn lookup_brand_logo(brand: String) -> Result<Option<String>, String> {
    tauri::async_runtime::spawn_blocking(move || image_db::logo(&brand))
        .await
        .map_err(|err| err.to_string())
}

// Async on purpose: these can rebuild the main window, and building a webview
// from a synchronous command deadlocks on Windows — the window came up black
// and would not close.
#[tauri::command]
pub(crate) async fn show_dashboard(app: AppHandle) {
    hide_tray_card(&app);
    show_main_window(&app);
}

/// The tray card's Settings: the app's own settings, passed like a device's.
#[tauri::command]
pub(crate) async fn open_dashboard_settings(app: AppHandle) {
    hide_tray_card(&app);
    *PENDING_DEVICE_SETTINGS.locked() = Some(String::new());
    show_main_window(&app);
    let _ = app.emit(EVENT_OPEN_DEVICE_SETTINGS, ());
}

/// The settings the dashboard should open: a device's identity, or "" for
/// the app's own. Kept until the dashboard takes it: a dashboard closed to
/// the tray is rebuilt by `show_main_window`, and an event sent before it has
/// loaded is lost.
static PENDING_DEVICE_SETTINGS: std::sync::Mutex<Option<String>> = std::sync::Mutex::new(None);

/// The HUD's picture: bring up the dashboard with that device's settings.
pub(crate) async fn open_device_settings(app: AppHandle, id: String) {
    *PENDING_DEVICE_SETTINGS.locked() = Some(id);
    show_main_window(&app);
    let _ = app.emit(EVENT_OPEN_DEVICE_SETTINGS, ());
}

/// The dashboard asks on load and on `EVENT_OPEN_DEVICE_SETTINGS`.
#[tauri::command]
pub(crate) fn take_pending_device_settings() -> Option<String> {
    PENDING_DEVICE_SETTINGS.locked().take()
}

#[tauri::command]
pub(crate) fn quit_app(app: AppHandle) {
    graceful_shutdown(&app, "user-quit");
}

#[tauri::command]
pub(crate) fn close_to_tray(app: AppHandle) {
    if let Some(window) = app.get_webview_window("main") {
        close_window_to_tray(&window.as_ref().window_ref());
    }
}
