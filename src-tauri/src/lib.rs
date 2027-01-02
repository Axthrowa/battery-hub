// Copyright (c) 2026 AxthrowA. All rights reserved.
// Every unsafe block says why it is sound (`// SAFETY:`); CI's clippy runs
// with -D warnings, so a new one without the note fails the build.
#![warn(clippy::undocumented_unsafe_blocks)]
mod api;
mod backup;
mod audio;
mod charge;
mod cli;
mod commands;
#[cfg(windows)]
mod device_watch;
mod devices;
mod export;
mod game_profile;
#[cfg(windows)]
mod game_watch;
mod history;
mod hud;
mod hud_art;
mod hud_window;
mod i18n;
mod image_db;
mod images;
mod mqtt;
mod net;
mod notify;
mod poll;
mod public_id;
mod push;
mod remote_catalog;
mod remote_queries;
mod report;
mod samples;
mod shortcut;
mod store;
mod tray;
mod tray_battery;
#[cfg(windows)]
mod trust;
mod unelevate;
mod firmware;
mod update_card;
mod updater;
mod webhook;

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use devices::{BatteryReading, DeviceSnapshot};
use tauri::tray::TrayIconBuilder;
use tauri::{Manager, RunEvent, WindowEvent};
use tauri_plugin_notification::{NotificationExt, PermissionState};

use crate::charge::ChargeWatch;
use crate::history::{load_charge_history, ChargeHistoryEntry};
use crate::notify::{
    announce_update, notification_status, register_toast_identity, LowBatteryAlert,
};
use crate::poll::{effective_poll_seconds, poll_loop, DEFAULT_POLL_SECONDS, MIN_POLL_SECONDS};
use crate::store::{flush_state, load_settings_from_store, reconcile_autostart};
use crate::tray::{
    close_window_to_tray, hide_tray_card, show_main_window, TRAY_CARD_ARMED,
    TRAY_CARD_LABEL, TRAY_ID, WINDOW_READY,
};

const EVENT_BATTERY: &str = "battery://update";
const EVENT_DEVICES: &str = "devices://update";
const EVENT_OPEN_DEVICE_SETTINGS: &str = "ui://open-device-settings";
const ARG_REQUIRE_DONGLE: &str = "--require-dongle";
const ARG_MINIMIZED: &str = "--minimized";
const ARG_SCAN_DEVICES: &str = "--scan-devices";
const ARG_JSON: &str = "--json";

struct Shared {
    poll_seconds: AtomicU64,
    scanning: AtomicBool,
    refresh_requested: Mutex<bool>,
    wake: Condvar,
    locale: Mutex<String>,
    last: Mutex<Option<BatteryReading>>,
    last_snapshot: Mutex<Option<DeviceSnapshot>>,
    /// Mouse settings applied here, by target, and when, until the polls that
    /// may have read the mouse before that are over; see `poll::store_snapshot`.
    /// Locked only while `last_snapshot` is.
    applied_configs: Mutex<HashMap<String, (devices::MouseConfig, Instant)>>,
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
    /// Alerts are snoozed until then; see `notify::snoozed`.
    snooze_until: Mutex<Option<Instant>>,
    /// Per-endpoint low-battery confirmation and toast state.
    low_battery_alerts: Mutex<HashMap<String, LowBatteryAlert>>,
    /// When each device last gave a reading, by model; decides whether its
    /// return is a new connection or only a wake from sleep.
    last_seen_ms: Mutex<HashMap<String, u64>>,
    /// Endpoint keys that already fired a charge-complete toast.
    full_charge_notified: Mutex<HashSet<String>>,
    /// Completions waiting briefly for Windows notifications to be enabled.
    full_charge_pending: Mutex<HashMap<String, notify::FullWait>>,
    /// Highest level each endpoint reached on the cable, and when it got there.
    charge_watch: Mutex<HashMap<String, ChargeWatch>>,
    /// Last valid level in the immediately preceding completed snapshot. This
    /// catches 99 -> 100 even when firmware omits the charging flag.
    last_valid_percent: Mutex<HashMap<String, u8>>,
    /// Full-charge timestamps and measured battery runtimes, persisted across
    /// tray restarts and application upgrades.
    charge_history: Mutex<HashMap<String, ChargeHistoryEntry>>,
    /// Thirty days of readings per device; see `samples`.
    samples: Mutex<samples::SampleLog>,
    /// Alert choices from Settings; see `notify::AlertSettings`.
    alerts: Mutex<notify::AlertSettings>,
    /// The local day each device was last reminded to charge on.
    reminded: Mutex<HashMap<String, i64>>,
    /// Devices told about 80% during the charge they are on now.
    eighty_notified: Mutex<HashSet<String>>,
    /// The global shortcut registered now, if any.
    shortcut: Mutex<Option<tauri_plugin_global_shortcut::Shortcut>>,
    /// The local API server, when switched on; see `api`.
    api: api::ApiState,
    /// Moving the default audio output to a headset; see `audio`.
    audio: Mutex<audio::AudioSwitch>,
    /// Report rate per game; see `game_profile`.
    game_profiles: Mutex<game_profile::GameProfileSettings>,
    game_status: Mutex<game_profile::GameStatus>,
    /// Whether the saved restores are a running game's, and so what its end is
    /// to put back. Held by whoever writes a mouse by them or changes them, so
    /// that the last write to a mouse and what is left to restore agree.
    restores_in_game: Mutex<bool>,
    /// The game-profile worker's inbox, once it runs.
    game_tx: Mutex<Option<std::sync::mpsc::Sender<game_profile::Signal>>>,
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
            applied_configs: Mutex::new(HashMap::new()),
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
            snooze_until: Mutex::new(None),
            low_battery_alerts: Mutex::new(HashMap::new()),
            last_seen_ms: Mutex::new(HashMap::new()),
            full_charge_notified: Mutex::new(HashSet::new()),
            full_charge_pending: Mutex::new(HashMap::new()),
            charge_watch: Mutex::new(HashMap::new()),
            last_valid_percent: Mutex::new(HashMap::new()),
            charge_history: Mutex::new(HashMap::new()),
            samples: Mutex::new(samples::SampleLog::default()),
            alerts: Mutex::new(notify::AlertSettings::default()),
            reminded: Mutex::new(HashMap::new()),
            eighty_notified: Mutex::new(HashSet::new()),
            shortcut: Mutex::new(None),
            api: api::ApiState::default(),
            audio: Mutex::new(audio::AudioSwitch::default()),
            game_profiles: Mutex::new(game_profile::GameProfileSettings::default()),
            game_status: Mutex::new(game_profile::GameStatus::default()),
            restores_in_game: Mutex::new(false),
            game_tx: Mutex::new(None),
        }
    }

    fn game_signal(&self, signal: game_profile::Signal) {
        if let Some(tx) = self.game_tx.locked().as_ref() {
            let _ = tx.send(signal);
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
            *self.refresh_requested.locked() = true;
        }
        self.wake.notify_all();
    }
}

/// Lock a mutex whether or not a thread panicked while holding it.
///
/// A poisoned lock still holds the last value written, and every value these
/// locks guard is a cache or a set of flags that the next poll rewrites.
/// Carrying on with it beats `unwrap()`, which in a release build (where a
/// panic aborts) would take the whole tray process down.
pub(crate) trait LockExt<T> {
    fn locked(&self) -> MutexGuard<'_, T>;
}

impl<T> LockExt<T> for Mutex<T> {
    fn locked(&self) -> MutexGuard<'_, T> {
        self.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// How long ago `then` was. A clock set back since makes it long ago, so that a
/// wait ends instead of lasting until the clock has caught up.
fn ms_since(then: u64, now: u64) -> u64 {
    now.checked_sub(then).unwrap_or(u64::MAX)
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

/// wry's own WebView2 defaults (no mini menu, no SmartScreen, autoplay for
/// alert sounds), spelled out because passing any arguments replaces them.
/// Then less memory and disk: every window (dashboard, HUD, tray card) shares
/// one renderer instead of one each, no spare renderer waits in memory, and
/// Edge's usage metrics are not written to disk.
const WEBVIEW_ARGS: &str = "--disable-features=msWebOOUI,msPdfOOUI,msSmartScreenProtection,SpareRendererForSitePerProcess,PersistentHistograms --renderer-process-limit=1 --autoplay-policy=no-user-gesture-required";

/// Browser arguments for every window. Arguments passed through the API win
/// over `WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS`, so msedgedriver could never
/// open its debug port; debug builds append that variable themselves. Every
/// window must get the same value: they share one WebView2 environment.
pub(crate) fn browser_args() -> String {
    match std::env::var("WEBVIEW2_ADDITIONAL_BROWSER_ARGUMENTS") {
        Ok(extra) if cfg!(debug_assertions) && !extra.trim().is_empty() => format!("{WEBVIEW_ARGS} {extra}"),
        _ => WEBVIEW_ARGS.to_string(),
    }
}

fn with_browser_args(mut context: tauri::Context) -> tauri::Context {
    let args = browser_args();
    for window in &mut context.config_mut().app.windows {
        window.additional_browser_args = Some(args.clone());
    }
    context
}

pub fn run() {
    devices::diagnostics::log_panics();

    // `--json`: print every device's state once and exit, for scripts.
    if std::env::args().any(|arg| arg == ARG_JSON) {
        std::process::exit(cli::print_json());
    }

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

    // Elevated only by inheritance: hand over to a copy with the user's own rights.
    if unelevate::relaunch_as_user() {
        devices::diagnostics::emit_line("[start] elevated; handed over to a copy with the user's own rights");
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
        .plugin(shortcut::plugin())
        .manage(shared)
        .manage(Arc::new(updater::UpdateState::default()))
        .invoke_handler(tauri::generate_handler![
            commands::scan_devices,
            commands::learned_devices,
            commands::add_learned_device,
            commands::remove_learned_device,
            commands::last_reading,
            commands::last_devices,
            commands::refresh_now,
            commands::set_mouse_setting,
            commands::razer_headset_settings,
            commands::set_razer_headset_settings,
            commands::set_poll_seconds,
            commands::set_notification_sound,
            commands::set_experimental_devices,
            commands::set_device_read_only,
            commands::assistant_status,
            commands::assistant_retry,
            report::device_report_preview,
            report::create_device_report,
            report::send_device_report,
            report::device_report_can_send,
            commands::set_notification_sound_file,
            commands::test_notification_sound,
            notify::snooze_alerts,
            notify::snoozed_until,
            backup::export_backup,
            backup::preview_backup,
            backup::import_backup,
            mqtt::test_mqtt,
            samples::long_history,
            notify::notification_status,
            store::app_store_get,
            store::app_store_set,
            commands::apply_localization,
            commands::lookup_device_image,
            commands::device_colours,
            commands::lookup_brand_logo,
            commands::show_dashboard,
            commands::open_dashboard_settings,
            commands::take_pending_device_settings,
            firmware::firmware_status,
            firmware::start_firmware_update,
            firmware::open_vendor_app,
            commands::quit_app,
            commands::close_to_tray,
            commands::update_status,
            commands::set_auto_update_check,
            commands::check_for_update,
            commands::install_update,
            commands::open_releases_page,
            commands::set_alert_settings,
            commands::battery_history,
            commands::system_sounds,
            export::export_csv,
            shortcut::set_global_shortcut,
            commands::set_api_config,
            push::push_secret_status,
            push::set_push_secret,
            push::test_push,
            webhook::test_webhook,
            commands::audio_outputs,
            commands::set_audio_settings,
            report::learned_share_preview,
            report::share_learned_device,
            commands::device_rated_hours,
            commands::set_game_profiles,
            commands::game_profile_status,
            commands::forget_detected_game,
            hud::set_hud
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
            // The update card and the notes come and go without the dashboard.
            if window.label() != "main" {
                return;
            }
            match event {
            // Let close proceed so WebView2 is destroyed. Process stays via prevent_exit.
            WindowEvent::CloseRequested { .. } => {
                WINDOW_READY.store(false, Ordering::Release);
                firmware::withdraw_question();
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

            // Asked for before the first line of this start is logged: the log
            // starts anew with this install's first salt.
            let _ = public_id::first_salt();

            // Before the first of them is opened.
            if let Ok(folder) = app.path().app_data_dir() {
                store::guard_files(&folder);
            }
            store::open_settings(app.handle());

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
            store::migrate_secrets(app.handle());
            load_settings_from_store(app.handle(), &state);
            load_charge_history(app.handle(), &state);
            samples::load(app.handle(), &state, now_ms());
            mqtt::note_old_topics(app.handle(), &state);
            hud::apply(app.handle(), store::stored_hud_config(app.handle()));
            let stored_shortcut = store::stored_setting(app.handle(), "globalShortcut");
            shortcut::apply_stored(app.handle(), &state, stored_shortcut.as_deref());
            if let Err(err) = state.api.apply(store::stored_api_config(app.handle()), None) {
                devices::diagnostics::emit_line(&format!("[api] not started: {err}"));
            }
            let mut tray = TrayIconBuilder::with_id(TRAY_ID)
                .show_menu_on_left_click(false)
                .tooltip("Battery Hub")
                .on_tray_icon_event(tray::on_tray_event);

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
            let game_tx = game_profile::spawn(app.handle().clone(), state.clone());
            *state.game_tx.locked() = Some(game_tx);
            state.scanning.store(true, Ordering::Release);
            let handle = app.handle().clone();
            std::thread::spawn(move || poll_loop(handle, state));
            update_card::greet_after_update(app.handle());
            updater::spawn_loop(
                app.handle().clone(),
                app.state::<Arc<updater::UpdateState>>().inner().clone(),
                now_ms,
                announce_update,
                devices::diagnostics::emit_line,
            );
            remote_catalog::spawn();
            remote_queries::spawn();

            Ok(())
        })
        .build(with_browser_args(tauri::generate_context!()))
        .expect("error while building tauri application")
        .run(|app, event| match event {
            RunEvent::ExitRequested { code, api, .. } => {
                if code.is_none() {
                    api.prevent_exit();
                }
            }
            RunEvent::Exit => {
                flush_state(app, "process-exit");
                devices::diagnostics::flush();
            }
            _ => {}
        });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_poisoned_lock_still_hands_over_its_value() {
        let lock = Arc::new(Mutex::new(7));
        let held = Arc::clone(&lock);
        let _ = std::thread::spawn(move || {
            let _guard = held.lock();
            panic!("poisoning the lock on purpose");
        })
        .join();
        assert!(lock.is_poisoned());
        assert_eq!(*lock.locked(), 7);
    }

    /// build.rs lists the commands for the permission system by hand; one
    /// missing there is refused at run time, so the two lists must agree, and
    /// every capability may only name commands that exist.
    #[test]
    fn every_command_is_in_the_permission_manifest() {
        let lib = include_str!("lib.rs");
        let start = lib.find("generate_handler![").unwrap();
        let end = start + lib[start..].find("])").unwrap();
        let mut handled: Vec<&str> = lib[start + "generate_handler![".len()..end]
            .split(',')
            .filter_map(|item| item.trim().rsplit("::").next())
            .filter(|name| !name.is_empty())
            .collect();
        let build = include_str!("../build.rs");
        let list = &build[build.find("APP_COMMANDS: &[&str] = &[").unwrap()..];
        let list = &list[..list.find("];").unwrap()];
        let mut manifest: Vec<&str> = list.split('"').skip(1).step_by(2).collect();
        handled.sort_unstable();
        manifest.sort_unstable();
        assert_eq!(handled, manifest);
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities")).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            let capability: serde_json::Value = serde_json::from_str(&text).unwrap();
            for permission in capability["permissions"].as_array().unwrap() {
                let Some(command) = permission.as_str().and_then(|p| p.strip_prefix("allow-")) else {
                    continue;
                };
                assert!(manifest.contains(&command.replace('-', "_").as_str()), "unknown command {command}");
            }
        }
    }
}
