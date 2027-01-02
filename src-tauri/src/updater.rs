// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Update checks against the signed `latest.json` on GitHub Releases.
//!
//! The manifest is read through `api.github.com` (the copy the releases
//! repository keeps of the newest published `latest.json`), with the release
//! download as a fallback. Release downloads are redirected to
//! `release-assets.githubusercontent.com`, whose TLS handshake some networks
//! stall for about 20 seconds before failing, so a check through it alone was
//! slow and an install often failed on its first try. The installer itself
//! can only come from there: it gets a short connect timeout and is retried.
//!
//! The check runs in the tray process, like everything else that has to keep
//! going with the window closed: the dashboard is destroyed on close, and an
//! update that is only looked for while it is open would rarely be found.
//! Installing is always the user's choice, from Settings → General; the
//! background check only says that a new version exists.

use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::Duration;

use tauri::{AppHandle, Emitter};
use tauri_plugin_updater::{Update, Updater, UpdaterExt};

use crate::LockExt;

/// The newest published manifest, served by the API without a redirect.
const MANIFEST_API: &str =
    "https://api.github.com/repos/Axthrowa/battery-hub-releases/contents/latest.json?ref=main";
/// The same manifest as a release download, for when the API is unavailable.
const MANIFEST_RELEASE: &str =
    "https://github.com/Axthrowa/battery-hub-releases/releases/latest/download/latest.json";
/// A stalled handshake fails within this instead of hanging.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// No byte for this long mid-download is a dead connection.
const READ_TIMEOUT: Duration = Duration::from_secs(30);
const CHECK_TRIES: u32 = 3;
const DOWNLOAD_TRIES: u32 = 4;
pub const EVENT_UPDATE: &str = "update://status";

/// Where a build that cannot update itself sends the user instead.
pub const RELEASES_URL: &str = "https://github.com/Axthrowa/battery-hub-releases/releases/latest";
/// Long enough after login for the first poll and the network to settle.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(30);
/// How often the background check runs when it is switched on.
pub const CHECK_EVERY_MS: u64 = 24 * 3_600_000;
/// How often the loop wakes to see whether a check is due. Waking hourly
/// rather than sleeping a whole day means a laptop that slept through the
/// due time still checks soon after it wakes.
const WAKE_EVERY: Duration = Duration::from_secs(3600);

#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateInfo {
    pub version: String,
    pub current_version: String,
    pub notes: Option<String>,
    /// Publication time, Unix milliseconds.
    pub date_ms: Option<i64>,
}

/// What the updater is doing right now, for every window that shows it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum Phase {
    #[default]
    Idle,
    Checking,
    Downloading,
    Installing,
}

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
    pub phase: Phase,
    /// Bytes downloaded and the size, while downloading.
    pub downloaded: u64,
    pub total: Option<u64>,
    /// The last check or install that failed, cleared by the next attempt.
    pub error: Option<String>,
    pub auto_check: bool,
    pub current_version: String,
    pub available: Option<UpdateInfo>,
    pub last_check_ms: Option<u64>,
    /// Installed by the setup program, so the update can replace it in
    /// place. A portable copy is only told where to download.
    pub installable: bool,
}

pub struct UpdateState {
    auto_check: AtomicBool,
    last_check_ms: AtomicU64,
    available: Mutex<Option<UpdateInfo>>,
    notified_version: Mutex<Option<String>>,
    installing: AtomicBool,
    /// The update the last check found, reused by the install so it does not
    /// have to ask GitHub a second time.
    found: Mutex<Option<Update>>,
    progress: Mutex<(Phase, u64, Option<u64>, Option<String>)>,
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            auto_check: AtomicBool::new(true),
            last_check_ms: AtomicU64::new(0),
            available: Mutex::new(None),
            notified_version: Mutex::new(None),
            installing: AtomicBool::new(false),
            found: Mutex::new(None),
            progress: Mutex::new((Phase::Idle, 0, None, None)),
        }
    }
}

impl UpdateState {
    pub fn set_auto_check(&self, enabled: bool) {
        self.auto_check.store(enabled, Ordering::Relaxed);
    }

    pub fn status(&self) -> UpdateStatus {
        let last = self.last_check_ms.load(Ordering::Relaxed);
        let (phase, downloaded, total, error) = self.progress.locked().clone();
        UpdateStatus {
            phase,
            downloaded,
            total,
            error,
            auto_check: self.auto_check.load(Ordering::Relaxed),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            available: self.available.locked().clone(),
            last_check_ms: (last != 0).then_some(last),
            installable: installable(),
        }
    }
}

/// Set what the updater is doing and tell every window.
fn report(app: &AppHandle, state: &UpdateState, phase: Phase, downloaded: u64, total: Option<u64>, error: Option<String>) {
    *state.progress.locked() = (phase, downloaded, total, error);
    let _ = app.emit(EVENT_UPDATE, state.status());
}

fn updater(app: &AppHandle) -> Result<Updater, String> {
    let endpoints = [MANIFEST_API, MANIFEST_RELEASE]
        .iter()
        .filter_map(|url| url.parse().ok())
        .collect();
    app.updater_builder()
        .endpoints(endpoints)
        .and_then(|builder| builder.header("Accept", "application/vnd.github.raw"))
        .map_err(|err| err.to_string())?
        // The setup program hands this to the app it starts again, which then
        // stays in the tray: the update began in the background.
        .installer_arg(crate::ARG_MINIMIZED)
        .configure_client(|client| client.connect_timeout(CONNECT_TIMEOUT).read_timeout(READ_TIMEOUT))
        .build()
        .map_err(|err| err.to_string())
}

/// Whether a background check is due.
pub fn check_due(auto_check: bool, last_check_ms: u64, now: u64) -> bool {
    auto_check && (last_check_ms == 0 || now.saturating_sub(last_check_ms) >= CHECK_EVERY_MS)
}

/// A version is announced once; the next one is announced again.
pub fn should_notify(notified: Option<&str>, version: &str) -> bool {
    notified != Some(version)
}

/// Whether this start is the first one of a newer version. `seen` is the
/// version that ran last; versions up to 0.7.3 did not note it, so a copy with
/// settings but no note was updated, and one with neither is new.
pub fn just_updated(seen: Option<&str>, used_before: bool, current: &str) -> bool {
    let parts = |version: &str| version.split('.').map(|part| part.parse().unwrap_or(0)).collect::<Vec<u32>>();
    seen.map_or(used_before, |seen| parts(current) > parts(seen))
}

/// The setup program leaves `uninstall.exe` beside the binary; a portable copy
/// or a `Kur.cmd` install does not, and the NSIS update would install a second
/// copy elsewhere instead of replacing it.
pub fn installable_in(dir: &Path) -> bool {
    dir.join("uninstall.exe").is_file()
}

fn installable() -> bool {
    std::env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(installable_in))
        .unwrap_or(false)
}

fn info(update: &tauri_plugin_updater::Update) -> UpdateInfo {
    UpdateInfo {
        version: update.version.clone(),
        current_version: update.current_version.clone(),
        notes: update.body.clone().filter(|notes| !notes.trim().is_empty()),
        date_ms: update
            .date
            .map(|date| (date.unix_timestamp_nanos() / 1_000_000) as i64),
    }
}

async fn pause(duration: Duration) {
    let _ = tauri::async_runtime::spawn_blocking(move || std::thread::sleep(duration)).await;
}

/// The error for the log and the window. The download redirects to a file
/// host's signed address, so a request error loses its address first.
fn reason(err: tauri_plugin_updater::Error) -> String {
    match err {
        tauri_plugin_updater::Error::Reqwest(err) => crate::net::redacted(err),
        err => err.to_string(),
    }
}

async fn fetch(app: &AppHandle) -> Result<Option<Update>, String> {
    let mut last = String::new();
    for attempt in 0..CHECK_TRIES {
        if attempt > 0 {
            pause(Duration::from_secs(2)).await;
        }
        match updater(app)?.check().await {
            Ok(found) => return Ok(found),
            Err(err) => {
                last = reason(err);
                crate::devices::diagnostics::emit_line(&format!("[update] check try {} failed: {last}", attempt + 1));
            }
        }
    }
    Err(last)
}

/// Ask GitHub now, and remember the answer for every window.
pub async fn check(app: &AppHandle, state: &UpdateState, now: u64) -> Result<Option<UpdateInfo>, String> {
    crate::net::allowed()?;
    if state.installing.load(Ordering::Acquire) {
        return Ok(state.available.locked().clone());
    }
    report(app, state, Phase::Checking, 0, None, None);
    let outcome = fetch(app).await;
    state.last_check_ms.store(now, Ordering::Relaxed);
    match outcome {
        Ok(found) => {
            let info = found.as_ref().map(info);
            *state.available.locked() = info.clone();
            *state.found.locked() = found;
            report(app, state, Phase::Idle, 0, None, None);
            Ok(info)
        }
        Err(err) => {
            report(app, state, Phase::Idle, 0, None, Some(err.clone()));
            Err(err)
        }
    }
}

/// Download, verify against the public key and run the setup program. On
/// Windows the updater starts the installer and ends this process itself, so
/// `before_exit` is the last chance to save state.
pub async fn install(app: &AppHandle, state: &UpdateState, before_exit: impl FnOnce()) -> Result<(), String> {
    crate::net::allowed()?;
    if !installable() {
        return Err("This copy was not installed by the setup program; download the new version instead.".into());
    }
    if state.installing.swap(true, Ordering::AcqRel) {
        return Err("An update is already being installed.".into());
    }
    let outcome = async {
        let cached = state.found.locked().clone();
        let mut update = match cached {
            Some(update) => update,
            None => {
                report(app, state, Phase::Checking, 0, None, None);
                fetch(app).await?.ok_or_else(|| "Battery Hub is already up to date.".to_string())?
            }
        };
        // The manifest's Accept header would follow the installer request.
        update.headers.remove("accept");
        let bytes = download(app, state, &update).await?;
        report(app, state, Phase::Installing, 0, None, None);
        before_exit();
        update.install(bytes).map_err(|err| err.to_string())
    }
    .await;
    state.installing.store(false, Ordering::Release);
    if let Err(err) = &outcome {
        crate::devices::diagnostics::emit_line(&format!("[update] install failed: {err}"));
        report(app, state, Phase::Idle, 0, None, Some(err.clone()));
    }
    outcome
}

/// The installer, verified against the public key, retried when the
/// connection stalls or drops.
async fn download(app: &AppHandle, state: &UpdateState, update: &Update) -> Result<Vec<u8>, String> {
    let mut last = String::new();
    for attempt in 0..DOWNLOAD_TRIES {
        if attempt > 0 {
            pause(Duration::from_secs(2)).await;
        }
        report(app, state, Phase::Downloading, 0, None, None);
        let mut received = 0u64;
        let mut shown = 0u64;
        let result = update
            .download(
                |chunk, total| {
                    received += chunk as u64;
                    // Every 256 KiB is often enough for a progress bar.
                    if received - shown >= 256 * 1024 || total == Some(received) {
                        shown = received;
                        report(app, state, Phase::Downloading, received, total, None);
                    }
                },
                || {},
            )
            .await;
        match result {
            Ok(bytes) => return Ok(bytes),
            Err(err) => {
                last = reason(err);
                crate::devices::diagnostics::emit_line(&format!("[update] download try {} failed: {last}", attempt + 1));
                // A bad signature will not get better on a second try.
                if last.to_ascii_lowercase().contains("signature") {
                    break;
                }
            }
        }
    }
    Err(last)
}

/// Announce the version that waits, if any; its number once it was told.
fn announce_waiting(waiting: &mut Option<UpdateInfo>, announce: impl FnOnce(&UpdateInfo) -> bool) -> Option<String> {
    waiting.take_if(|found| announce(found)).map(|found| found.version)
}

/// The background check. `announce` is handed each newly found version and
/// says whether it reached the user; a version it could not announce (a game
/// was running) is offered again every `WAKE_EVERY`.
/// Failures are logged and retried at the next due time, never fatal.
pub fn spawn_loop(
    app: AppHandle,
    state: std::sync::Arc<UpdateState>,
    now_ms: fn() -> u64,
    announce: impl Fn(&AppHandle, &UpdateInfo) -> bool + Send + 'static,
    log: fn(&str),
) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_DELAY);
        // Every launch checks once, then once a day.
        let mut launch = true;
        // Found, but not told yet.
        let mut waiting = None;
        loop {
            let now = now_ms();
            let last = state.last_check_ms.load(Ordering::Relaxed);
            let auto = state.auto_check.load(Ordering::Relaxed);
            let due = (launch && auto) || check_due(auto, last, now);
            launch = false;
            // Offline mode: not a failed check, just none until it is off.
            if !crate::net::offline() && due {
                match tauri::async_runtime::block_on(check(&app, &state, now)) {
                    Ok(Some(found)) => {
                        if should_notify(state.notified_version.locked().as_deref(), &found.version) {
                            log(&format!("[update] {} available", found.version));
                            waiting = Some(found);
                        }
                    }
                    Ok(None) => {
                        waiting = None;
                        log("[update] up to date");
                    }
                    Err(err) => {
                        // Count the attempt so a dead network is not asked
                        // every hour; the next try is a day away either way.
                        state.last_check_ms.store(now, Ordering::Relaxed);
                        log(&format!("[update] check failed: {err}"));
                    }
                }
            }
            if let Some(version) = announce_waiting(&mut waiting, |found| announce(&app, found)) {
                *state.notified_version.locked() = Some(version);
            }
            std::thread::sleep(WAKE_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn notes_show_after_an_update_only() {
        assert!(just_updated(Some("0.7.9"), true, "0.7.10"));
        assert!(!just_updated(Some("0.7.10"), true, "0.7.10"));
        // Put back to an older version by hand.
        assert!(!just_updated(Some("0.8.0"), true, "0.7.10"));
        // From a version that kept no note, and a new installation.
        assert!(just_updated(None, true, "0.7.4"));
        assert!(!just_updated(None, false, "0.7.4"));
    }

    #[test]
    fn news_held_back_by_a_game_is_offered_again() {
        let found = UpdateInfo { version: "9.9.9".into(), current_version: "1.0.0".into(), notes: None, date_ms: None };
        let mut waiting = Some(found);
        assert_eq!(announce_waiting(&mut waiting, |_| false), None, "a game runs");
        assert_eq!(announce_waiting(&mut waiting, |found| found.version == "9.9.9").as_deref(), Some("9.9.9"));
        assert_eq!(announce_waiting(&mut waiting, |_| panic!("told once")), None);
    }

    #[test]
    fn a_check_is_due_once_a_day_and_only_when_switched_on() {
        assert!(check_due(true, 0, 5));
        assert!(!check_due(false, 0, 5));
        assert!(!check_due(true, 1_000, 1_000 + CHECK_EVERY_MS - 1));
        assert!(check_due(true, 1_000, 1_000 + CHECK_EVERY_MS));
        // A clock set backwards does not make a check due forever.
        assert!(!check_due(true, 5_000, 1_000));
    }

    /// CVE-2026-95625: without this the unsigned manifest can pair a high
    /// version with an older, genuinely signed installer. The plugin's own
    /// tests cover the check; this keeps the switch from being turned off.
    #[test]
    fn the_signed_version_is_required_and_the_webview_cannot_install() {
        let config: serde_json::Value = serde_json::from_str(include_str!("../tauri.conf.json")).unwrap();
        assert_eq!(config["plugins"]["updater"]["requireSignedVersion"], true);
        assert_eq!(config["plugins"]["updater"].get("allowDowngrades"), None);
        assert_eq!(config["app"]["security"]["freezePrototype"], true);
        for file in std::fs::read_dir(concat!(env!("CARGO_MANIFEST_DIR"), "/capabilities")).unwrap() {
            let text = std::fs::read_to_string(file.unwrap().path()).unwrap();
            assert!(!text.contains("updater:"), "updates are checked and installed from Rust only");
        }
    }

    #[test]
    fn each_version_is_announced_once() {
        assert!(should_notify(None, "0.3.33"));
        assert!(!should_notify(Some("0.3.33"), "0.3.33"));
        assert!(should_notify(Some("0.3.33"), "0.3.34"));
    }

    #[test]
    fn only_a_setup_install_updates_in_place() {
        let dir = std::env::temp_dir().join(format!("bh-updater-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        assert!(!installable_in(&dir));
        let _ = std::fs::write(dir.join("uninstall.exe"), b"MZ");
        assert!(installable_in(&dir));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
