// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Update checks against the signed `latest.json` on GitHub Releases.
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

use tauri::AppHandle;
use tauri_plugin_updater::UpdaterExt;

/// Where a build that cannot update itself sends the user instead.
pub const RELEASES_URL: &str = "https://github.com/Axthrowa/battery-hub/releases/latest";
/// Long enough after login for the first poll and the network to settle.
const FIRST_CHECK_DELAY: Duration = Duration::from_secs(2 * 60);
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

#[derive(Debug, Clone, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpdateStatus {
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
}

impl Default for UpdateState {
    fn default() -> Self {
        Self {
            auto_check: AtomicBool::new(true),
            last_check_ms: AtomicU64::new(0),
            available: Mutex::new(None),
            notified_version: Mutex::new(None),
            installing: AtomicBool::new(false),
        }
    }
}

impl UpdateState {
    pub fn set_auto_check(&self, enabled: bool) {
        self.auto_check.store(enabled, Ordering::Relaxed);
    }

    pub fn status(&self) -> UpdateStatus {
        let last = self.last_check_ms.load(Ordering::Relaxed);
        UpdateStatus {
            auto_check: self.auto_check.load(Ordering::Relaxed),
            current_version: env!("CARGO_PKG_VERSION").to_string(),
            available: self
                .available
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .clone(),
            last_check_ms: (last != 0).then_some(last),
            installable: installable(),
        }
    }
}

/// Whether a background check is due.
pub fn check_due(auto_check: bool, last_check_ms: u64, now: u64) -> bool {
    auto_check && (last_check_ms == 0 || now.saturating_sub(last_check_ms) >= CHECK_EVERY_MS)
}

/// A version is announced once; the next one is announced again.
pub fn should_notify(notified: Option<&str>, version: &str) -> bool {
    notified != Some(version)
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

/// Ask GitHub now, and remember the answer for the settings panel.
pub async fn check(app: &AppHandle, state: &UpdateState, now: u64) -> Result<Option<UpdateInfo>, String> {
    let found = app
        .updater()
        .map_err(|err| err.to_string())?
        .check()
        .await
        .map_err(|err| err.to_string())?;
    let found = found.as_ref().map(info);
    state.last_check_ms.store(now, Ordering::Relaxed);
    *state
        .available
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner()) = found.clone();
    Ok(found)
}

/// Download, verify against the public key and run the setup program. On
/// Windows the updater starts the installer and ends this process itself, so
/// `before_exit` is the last chance to save state.
pub async fn install(app: &AppHandle, state: &UpdateState, before_exit: impl FnOnce()) -> Result<(), String> {
    if !installable() {
        return Err("This copy was not installed by the setup program; download the new version instead.".into());
    }
    if state.installing.swap(true, Ordering::AcqRel) {
        return Err("An update is already being installed.".into());
    }
    let outcome = async {
        let update = app
            .updater()
            .map_err(|err| err.to_string())?
            .check()
            .await
            .map_err(|err| err.to_string())?
            .ok_or_else(|| "Battery Hub is already up to date.".to_string())?;
        let bytes = update
            .download(|_, _| {}, || {})
            .await
            .map_err(|err| err.to_string())?;
        before_exit();
        update.install(bytes).map_err(|err| err.to_string())
    }
    .await;
    state.installing.store(false, Ordering::Release);
    outcome
}

/// The background check. `announce` is handed each newly found version once;
/// failures are logged and retried at the next due time, never fatal.
pub fn spawn_loop(
    app: AppHandle,
    state: std::sync::Arc<UpdateState>,
    now_ms: fn() -> u64,
    announce: impl Fn(&AppHandle, &UpdateInfo) + Send + 'static,
    log: fn(&str),
) {
    std::thread::spawn(move || {
        std::thread::sleep(FIRST_CHECK_DELAY);
        loop {
            let now = now_ms();
            let last = state.last_check_ms.load(Ordering::Relaxed);
            if check_due(state.auto_check.load(Ordering::Relaxed), last, now) {
                match tauri::async_runtime::block_on(check(&app, &state, now)) {
                    Ok(Some(found)) => {
                        let mut notified = state
                            .notified_version
                            .lock()
                            .unwrap_or_else(|poisoned| poisoned.into_inner());
                        if should_notify(notified.as_deref(), &found.version) {
                            *notified = Some(found.version.clone());
                            drop(notified);
                            log(&format!("[update] {} available", found.version));
                            announce(&app, &found);
                        }
                    }
                    Ok(None) => log("[update] up to date"),
                    Err(err) => {
                        // Count the attempt so a dead network is not asked
                        // every hour; the next try is a day away either way.
                        state.last_check_ms.store(now, Ordering::Relaxed);
                        log(&format!("[update] check failed: {err}"));
                    }
                }
            }
            std::thread::sleep(WAKE_EVERY);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_check_is_due_once_a_day_and_only_when_switched_on() {
        assert!(check_due(true, 0, 5));
        assert!(!check_due(false, 0, 5));
        assert!(!check_due(true, 1_000, 1_000 + CHECK_EVERY_MS - 1));
        assert!(check_due(true, 1_000, 1_000 + CHECK_EVERY_MS));
        // A clock set backwards does not make a check due forever.
        assert!(!check_due(true, 5_000, 1_000));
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
