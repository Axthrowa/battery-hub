// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Hardware diagnostics — HID/BT dumps to a log file (no console window).
//!
//! Set env `BATTERY_HUB_DEBUG=1` to also AllocConsole for live terminal output.

use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The tray app runs for days — keep the diagnostics log from growing forever.
const LOG_MAX_BYTES: u64 = 1024 * 1024;

/// The first lines go to the file at once, for a start that ends in a crash.
/// Later ones wait in memory and are written together, on exit at the latest.
const WRITE_THROUGH: Duration = Duration::from_secs(5 * 60);
const WRITE_LOG_EVERY: Duration = Duration::from_secs(60 * 60);
const MAX_WAITING: usize = 64 * 1024;
static WAITING: Mutex<Option<Waiting>> = Mutex::new(None);

struct Waiting {
    started: Instant,
    written: Instant,
    text: String,
}

impl Waiting {
    fn new(now: Instant) -> Self {
        Self { started: now, written: now, text: String::new() }
    }

    fn add(&mut self, log: &Path, text: &str, now: Instant) {
        self.text.push_str(text);
        if now.duration_since(self.started) < WRITE_THROUGH
            || now.duration_since(self.written) >= WRITE_LOG_EVERY
            || self.text.len() >= MAX_WAITING
        {
            self.write(log, now);
        }
    }

    fn write(&mut self, log: &Path, now: Instant) {
        if !self.text.is_empty() {
            append_to(log, &self.text);
            self.text.clear();
        }
        self.written = now;
    }
}

/// Writes the lines still waiting.
pub(crate) fn flush() {
    let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(waiting), Some(path)) = (waiting.as_mut(), log_path()) {
        waiting.write(&path, Instant::now());
    }
}

static CONSOLE_READY: AtomicBool = AtomicBool::new(false);
/// A line repeated within this long is not written again: every poll used to
/// log the same "device off" lines, a steady trickle of disk writes.
const REPEAT_QUIET: Duration = Duration::from_secs(30 * 60);
static RECENT: Mutex<Option<HashMap<String, Instant>>> = Mutex::new(None);

/// True when `line` was written less than `REPEAT_QUIET` ago.
fn repeated(line: &str, now: Instant) -> bool {
    let mut guard = RECENT.lock().unwrap_or_else(|e| e.into_inner());
    let recent = guard.get_or_insert_with(HashMap::new);
    if recent.get(line).is_some_and(|at| now.duration_since(*at) < REPEAT_QUIET) {
        return true;
    }
    if recent.len() >= 512 {
        recent.retain(|_, at| now.duration_since(*at) < REPEAT_QUIET);
    }
    recent.insert(line.to_string(), now);
    false
}
static SCAN_COUNT: AtomicU64 = AtomicU64::new(0);

fn log_path() -> Option<PathBuf> {
    // Tests must not write into the user's real log.
    if cfg!(test) {
        return None;
    }
    Some(crate::store::data_folder()?.join("diagnostics.log"))
}

/// The log and the older one beside it are deleted.
fn remove_logs(log: &Path) {
    let _ = std::fs::remove_file(log);
    let _ = std::fs::remove_file(log.with_extension("log.1"));
}

/// The log starts anew with this install's ids (`public_id::stored`). A file
/// that cannot be deleted stays.
pub(crate) fn start_anew() {
    if let Some(log) = log_path() {
        remove_logs(&log);
    }
}

fn debug_console_enabled() -> bool {
    matches!(
        std::env::var("BATTERY_HUB_DEBUG").as_deref(),
        Ok("1") | Ok("true") | Ok("TRUE") | Ok("yes")
    )
}

fn emit(line: &str) {
    if debug_console_enabled() {
        println!("{line}");
    }
    if repeated(line, Instant::now()) {
        return;
    }
    append(line);
}

fn append(line: &str) {
    if let Some(path) = log_path() {
        let now = Instant::now();
        let mut waiting = WAITING.lock().unwrap_or_else(|e| e.into_inner());
        waiting.get_or_insert_with(|| Waiting::new(now)).add(&path, &stamped(line), now);
    }
}

fn stamped(line: &str) -> String {
    format!("{} {line}\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S%.3f"))
}

fn append_to(path: &Path, text: &str) {
    let oversized = std::fs::metadata(path)
        .map(|meta| meta.len() > LOG_MAX_BYTES)
        .unwrap_or(false);
    if oversized {
        // Keep the previous file as diagnostics.log.1, so the lines from
        // just before a failure survive the cap.
        let _ = std::fs::rename(path, path.with_extension("log.1"));
    }
    if let Ok(mut f) = OpenOptions::new().create(true).append(true).open(path) {
        let _ = f.write_all(text.as_bytes());
    }
}

/// Public wrapper so other modules / the poll loop can append to the same log.
pub fn emit_line(line: &str) {
    ensure_debug_console();
    emit(line);
}

/// Writes a panic to the log before the process goes: the release build aborts
/// on one, and all the user sees is the tray icon missing.
pub(crate) fn log_panics() {
    let default = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Not `emit`: it waits for locks, which the panicking thread may hold.
        if let Some(path) = log_path() {
            let waiting = WAITING.try_lock().ok().and_then(|mut waiting| waiting.as_mut().map(|w| std::mem::take(&mut w.text)));
            let line = stamped(&format!(
                "[panic] version={} thread={} {info}",
                env!("CARGO_PKG_VERSION"),
                std::thread::current().name().unwrap_or("?")
            ));
            append_to(&path, &(waiting.unwrap_or_default() + &line));
        }
        default(info);
    }));
}

/// Only allocates a visible console when `BATTERY_HUB_DEBUG=1`.
pub fn ensure_debug_console() {
    if !debug_console_enabled() {
        return;
    }
    if CONSOLE_READY.swap(true, Ordering::AcqRel) {
        return;
    }
    #[cfg(windows)]
    {
        type Bool = i32;
        #[link(name = "kernel32")]
        extern "system" {
            fn AttachConsole(dw_process_id: u32) -> Bool;
            fn AllocConsole() -> Bool;
        }
        const ATTACH_PARENT_PROCESS: u32 = 0xFFFF_FFFF;
        // SAFETY: no pointer arguments.
        unsafe {
            if AttachConsole(ATTACH_PARENT_PROCESS) == 0 {
                let _ = AllocConsole();
            }
        }
    }
    emit("[Battery Hub] diagnostics console ready");
    if let Some(path) = log_path() {
        emit(&format!("[Battery Hub] also writing to {}", path.display()));
    }
}

/// The part of a HID path that helps debugging (VID, PID, interface,
/// collection), without the instance id after it, which can carry a serial
/// number or a Bluetooth address. Device reports leave paths out entirely.
fn masked_path(path: &str) -> String {
    let mut parts = path.splitn(3, '#');
    match (parts.next(), parts.next(), parts.next()) {
        (Some(prefix), Some(hardware), Some(_)) => format!("{prefix}#{hardware}#…"),
        _ => "…".into(),
    }
}

/// Dump EVERY HID device on the bus (not filtered by brand VID).
pub fn dump_all_hid_devices() {
    ensure_debug_console();
    emit("========== HID SCAN DUMP (ALL DEVICES) ==========");
    emit("Copy VID/PID of your Logitech / Ajazz dongle into src-tauri/src/devices/hid.rs");

    match hidapi::HidApi::new() {
        Ok(api) => {
            let mut n = 0u32;
            for d in api.device_list() {
                n += 1;
                let manufacturer = d.manufacturer_string().unwrap_or("?");
                let product = d.product_string().unwrap_or("?");
                let path = masked_path(&d.path().to_string_lossy());
                emit(&format!(
                    "  [{n:03}] VID=0x{:04X} PID=0x{:04X} usage_page=0x{:04X} usage=0x{:04X} | {manufacturer} | {product} | {path}",
                    d.vendor_id(),
                    d.product_id(),
                    d.usage_page(),
                    d.usage(),
                ));
            }
            if n == 0 {
                emit("  (no HID devices enumerated)");
            } else {
                emit(&format!("  total HID interfaces: {n}"));
            }
        }
        Err(e) => emit(&format!("  HID init failed: {e}")),
    }
    emit("======== END HID SCAN DUMP ========");
}

/// Dump every Windows Bluetooth class device + battery property probe.
pub fn dump_bluetooth_devices() {
    ensure_debug_console();
    emit("========== BLUETOOTH SCAN DUMP ==========");

    #[cfg(windows)]
    {
        for line in crate::devices::soundcore::diagnose_all() {
            emit(&line);
        }
    }
    #[cfg(not(windows))]
    {
        emit("  Bluetooth diagnose requires Windows.");
    }

    emit("======== END BLUETOOTH SCAN DUMP ========");
}

/// Full bus dumps are expensive and compete with the battery readers. Keep
/// them opt-in; ordinary poll/timing lines still go to diagnostics.log.
pub fn run_poll_diagnostics() {
    if !debug_console_enabled() {
        return;
    }
    let n = SCAN_COUNT.fetch_add(1, Ordering::Relaxed);
    if n == 0 || n.is_multiple_of(10) {
        dump_all_hid_devices();
        dump_bluetooth_devices();
    } else {
        emit(&format!(
            "[diag] poll #{n} (full HID/BT dump every 10 polls — see diagnostics.log)"
        ));
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paths_lose_their_instance_id() {
        assert_eq!(
            super::masked_path(r"\?\HID#VID_1532&PID_0527&MI_03&Col04#8&2a3b4c5d&0&0003#{4d1e55b2-f16f-11cf-88cb-001111000030}"),
            r"\?\HID#VID_1532&PID_0527&MI_03&Col04#…"
        );
        assert_eq!(super::masked_path("no-hash"), "…");
    }

    #[test]
    fn the_log_starts_anew_and_leaves_its_neighbours() {
        let folder = std::env::temp_dir().join(format!("battery-hub-log-{}", std::process::id()));
        std::fs::create_dir_all(&folder).unwrap();
        for name in ["diagnostics.log", "diagnostics.log.1", "devices.json"] {
            std::fs::write(folder.join(name), "x").unwrap();
        }
        super::remove_logs(&folder.join("diagnostics.log"));
        let left: Vec<_> = std::fs::read_dir(&folder).unwrap().map(|entry| entry.unwrap().file_name()).collect();
        // Nothing there any more, and a folder that is not there: no panic.
        super::remove_logs(&folder.join("diagnostics.log"));
        std::fs::remove_dir_all(&folder).unwrap();
        super::remove_logs(&folder.join("diagnostics.log"));
        assert_eq!(left, ["devices.json"]);
    }

    #[test]
    fn every_line_in_the_log_says_when() {
        let log = std::env::temp_dir().join(format!("battery-hub-line-{}.log", std::process::id()));
        super::append_to(&log, &super::stamped("[timing] slow poll"));
        let written = std::fs::read_to_string(&log).unwrap();
        std::fs::remove_file(&log).unwrap();
        let (at, line) = written.trim_end().split_at("2026-12-26 18:32:03.123".len());
        assert!(chrono::NaiveDateTime::parse_from_str(at, "%Y-%m-%d %H:%M:%S%.3f").is_ok(), "{written}");
        assert_eq!(line, " [timing] slow poll");
    }
}

#[cfg(test)]
mod waiting_tests {
    use super::*;

    #[test]
    fn after_the_first_minutes_lines_wait_and_are_written_together() {
        let log = std::env::temp_dir().join(format!("battery-hub-waiting-{}.log", std::process::id()));
        let _ = std::fs::remove_file(&log);
        let lines = || std::fs::read_to_string(&log).unwrap_or_default().lines().count();
        let start = Instant::now();
        let mut waiting = Waiting::new(start);
        waiting.add(&log, "a\n", start);
        assert_eq!(lines(), 1, "a crash at start must leave its lines");
        waiting.add(&log, "b\n", start + WRITE_THROUGH);
        waiting.add(&log, "c\n", start + WRITE_THROUGH);
        assert_eq!(lines(), 1);
        waiting.add(&log, "d\n", start + WRITE_LOG_EVERY);
        assert_eq!(std::fs::read_to_string(&log).unwrap(), "a\nb\nc\nd\n");
        let later = start + WRITE_LOG_EVERY + Duration::from_secs(1);
        waiting.add(&log, "e\n", later);
        assert_eq!(lines(), 4);
        waiting.write(&log, later);
        assert_eq!(lines(), 5);
        waiting.add(&log, &"x\n".repeat(MAX_WAITING), later);
        assert!(lines() > 5, "a burst does not pile up in memory");
        std::fs::remove_file(&log).unwrap();
    }
}

#[cfg(test)]
mod repeat_tests {
    use super::*;

    #[test]
    fn a_line_repeated_soon_is_skipped_and_written_again_later() {
        let start = Instant::now();
        assert!(!repeated("[test] unique-line-1", start));
        assert!(repeated("[test] unique-line-1", start + Duration::from_secs(5)));
        assert!(!repeated("[test] unique-line-2", start));
        assert!(!repeated("[test] unique-line-1", start + REPEAT_QUIET + Duration::from_secs(1)));
    }
}
