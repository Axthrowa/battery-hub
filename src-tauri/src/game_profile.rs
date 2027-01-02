// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Game profiles: a game coming to the front gives the mouse that game's
//! report rate and DPI; the game ending puts back the desktop settings (or
//! what the mouse had). Games are the ones the user listed and, with
//! automatic detection on, any program run from a game library (Steam, Epic,
//! Riot, Battle.net, Xbox, …). As the game starts, every device that will
//! not last a match is named.
//!
//! The decision is the pure `step` below, so it can be tested without a game;
//! the worker does the I/O. It blocks on its channel and only keeps a clock
//! during the two short debounce windows, so it costs nothing while idle or
//! while a game runs. The rate is written twice per game — on entry and exit —
//! through the same path as the settings dialog, and the battery is not read
//! any more often during a match than outside one.
//!
//! What the mouse had is saved before the first write, and a launch that
//! finds it still saved (the app was killed mid-match) restores it first, so
//! a crash never leaves a mouse draining at 4 kHz on the desktop.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::api::{minutes_in_game, RateEstimate};
use crate::devices::{self, DeviceReading, MouseChange, MouseConfig};
use crate::notify::{can_alert_for, is_hidden};
use crate::{ms_since, now_ms, LockExt, Shared};

pub(crate) const EVENT_GAME_PROFILE: &str = "game://profile";
/// A launcher flashing the game's window for a moment is not a match.
const ARM_MS: u64 = 3_000;
/// PUBG and Call of Duty restart themselves after an update or a crash
/// report; the rate is not dropped and raised again for that.
const LEAVE_MS: u64 = 10_000;
const TICK: Duration = Duration::from_millis(500);
/// Session-store key for the rates to put back; see the module note.
const RESTORE_KEY: &str = "gameProfileRestore";
/// Session-store key for the games found on their own.
const DETECTED_KEY: &str = "detectedGames";
const MAX_RULES: usize = 40;
const MAX_DETECTED: usize = 60;
const MAX_IGNORED: usize = 100;
/// Match length assumed for a detected game until the user sets one.
const AUTO_MATCH_MINUTES: u16 = 30;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameRule {
    /// File name of the game's executable, any case, e.g. `TslGame.exe`.
    pub(crate) exe: String,
    pub(crate) label: String,
    pub(crate) rate_hz: u16,
    /// DPI in this game; `None` leaves the mouse's own.
    #[serde(default)]
    pub(crate) dpi: Option<u16>,
    /// How long one match usually runs, for the warning as it starts.
    pub(crate) match_minutes: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct GameProfileSettings {
    /// Off until the user turns it on: it writes to their mouse.
    pub(crate) enabled: bool,
    /// The rate and DPI after a game; `None` puts back what the mouse had.
    pub(crate) desktop_rate_hz: Option<u16>,
    pub(crate) desktop_dpi: Option<u16>,
    pub(crate) rules: Vec<GameRule>,
    /// Treat any program run from a game library as a game.
    pub(crate) auto_detect: bool,
    /// The profile a detected game gets until the user gives it its own.
    pub(crate) auto_rate_hz: u16,
    pub(crate) auto_dpi: Option<u16>,
    /// Executables the user said are not games.
    pub(crate) ignored: Vec<String>,
}

/// Off and empty: the rule list, defaults included, comes from the window
/// (`DEFAULT_GAME_PROFILES` in src/lib/gameProfile.ts), the only place the
/// feature can be switched on.
impl Default for GameProfileSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            desktop_rate_hz: None,
            desktop_dpi: None,
            rules: Vec::new(),
            auto_detect: true,
            auto_rate_hz: 4000,
            auto_dpi: None,
            ignored: Vec::new(),
        }
    }
}

impl GameProfileSettings {
    /// What the WebView sent, kept within sane bounds.
    pub(crate) fn sanitized(mut self) -> Self {
        self.rules.retain(|rule| valid_exe(&rule.exe));
        self.rules.truncate(MAX_RULES);
        for rule in &mut self.rules {
            rule.label = rule.label.trim().chars().take(60).collect();
            if rule.label.is_empty() {
                rule.label = rule.exe.trim_end_matches(".exe").to_string();
            }
            rule.rate_hz = rule.rate_hz.clamp(125, 8000);
            rule.dpi = rule.dpi.map(clamp_dpi);
            rule.match_minutes = rule.match_minutes.clamp(1, 240);
        }
        self.desktop_rate_hz = self.desktop_rate_hz.map(|hz| hz.clamp(125, 8000));
        self.desktop_dpi = self.desktop_dpi.map(clamp_dpi);
        self.auto_rate_hz = self.auto_rate_hz.clamp(125, 8000);
        self.auto_dpi = self.auto_dpi.map(clamp_dpi);
        self.ignored.retain(|exe| valid_exe(exe));
        self.ignored.truncate(MAX_IGNORED);
        self
    }

    pub(crate) fn is_ignored(&self, exe: &str) -> bool {
        self.ignored.iter().any(|ignored| ignored.eq_ignore_ascii_case(exe))
    }

    /// The profile a detected game runs with.
    pub(crate) fn auto_rule(&self, exe: &str) -> GameRule {
        GameRule {
            exe: exe.to_string(),
            label: exe.trim_end_matches(".exe").trim_end_matches(".EXE").to_string(),
            rate_hz: self.auto_rate_hz,
            dpi: self.auto_dpi,
            match_minutes: AUTO_MATCH_MINUTES,
        }
    }
}

fn clamp_dpi(dpi: u16) -> u16 {
    dpi.clamp(50, 50_000)
}

/// Folders games are installed under, lower case with backslashes.
const GAME_LIBRARIES: &[&str] = &[
    "\\steamapps\\common\\",
    "\\epic games\\",
    "\\riot games\\",
    "\\xboxgames\\",
    "\\battle.net\\",
    "\\blizzard",
    "\\call of duty",
    "\\ubisoft game launcher\\games\\",
    "\\ea games\\",
    "\\electronic arts\\",
    "\\gog galaxy\\games\\",
    "\\gog games\\",
    "\\rockstar games\\",
    "\\wargaming.net\\",
    "\\steamlibrary\\",
];

/// Programs in those folders that are not the game itself.
const NOT_GAMES: &[&str] = &[
    "launcher", "crashreport", "crashhandler", "bugreport", "easyanticheat", "beservice", "battleye",
    "unins", "setup", "install", "redist", "vc_redist", "dxsetup", "steamerrorreporter", "updater",
    "cefprocess", "webhelper", "socialclub", "battle.net", "riotclient", "epicgames", "ubisoftconnect",
    "eadesktop", "origin.exe", "galaxyclient", "steam.exe", "agent.exe", "overlay",
    // BattlEye's own starters (TslGame_BE.exe) and PUBG's bootstrapper.
    "_be.exe", "beclient", "execpubg",
];

/// Whether a program at this full path is a game: it is installed in a game
/// library and is not a launcher, updater, crash reporter or anti-cheat.
pub(crate) fn looks_like_game(path: &str) -> bool {
    let lower = path.replace('/', "\\").to_ascii_lowercase();
    if !lower.ends_with(".exe") || !GAME_LIBRARIES.iter().any(|library| lower.contains(library)) {
        return false;
    }
    let file = lower.rsplit('\\').next().unwrap_or(&lower);
    !NOT_GAMES.iter().any(|word| file.contains(word))
}

/// The DPI the mouse accepts nearest to the wish, from its `[from, to, step]`
/// runs.
pub(crate) fn nearest_dpi(ranges: &[[u16; 3]], wanted: u16) -> Option<u16> {
    ranges
        .iter()
        .filter(|[from, to, step]| from <= to && *step > 0)
        .map(|&[from, to, step]| {
            let inside = wanted.clamp(from, to);
            let steps = (f64::from(inside - from) / f64::from(step)).round() as u32;
            let snapped = u32::from(from) + steps * u32::from(step);
            snapped.min(u32::from(to)) as u16
        })
        .min_by_key(|dpi| dpi.abs_diff(wanted))
}

fn valid_exe(exe: &str) -> bool {
    exe.len() <= 80
        && exe.to_ascii_lowercase().ends_with(".exe")
        && !exe.contains(['\\', '/', ':'])
}

// --- the decision -------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Phase {
    Desktop,
    Arming { pid: u32, rule: usize, since: u64 },
    Gaming { pid: u32, rule: usize },
    Leaving { rule: usize, since: u64 },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Input<'a> {
    Foreground { pid: u32, exe: &'a str },
    Exited { pid: u32 },
    Tick,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Action {
    Nothing,
    Enter { pid: u32, rule: usize },
    Leave,
}

pub(crate) fn rule_for(rules: &[GameRule], exe: &str) -> Option<usize> {
    rules.iter().position(|rule| rule.exe.eq_ignore_ascii_case(exe))
}

pub(crate) fn step(phase: &mut Phase, input: Input, rules: &[GameRule], now: u64) -> Action {
    match (*phase, input) {
        (Phase::Desktop, Input::Foreground { pid, exe }) => {
            if let Some(rule) = rule_for(rules, exe) {
                *phase = Phase::Arming { pid, rule, since: now };
            }
            Action::Nothing
        }
        // Still in front of the game: keep counting. Anything else in front
        // before the time is up was a flash, not a launch.
        (Phase::Arming { pid, .. }, Input::Foreground { pid: front, .. }) if pid == front => Action::Nothing,
        (Phase::Arming { .. }, Input::Foreground { pid, exe }) => {
            *phase = Phase::Desktop;
            step(phase, Input::Foreground { pid, exe }, rules, now)
        }
        (Phase::Arming { pid, .. }, Input::Exited { pid: gone }) if pid == gone => {
            *phase = Phase::Desktop;
            Action::Nothing
        }
        (Phase::Arming { pid, rule, since }, Input::Tick) if ms_since(since, now) >= ARM_MS => {
            *phase = Phase::Gaming { pid, rule };
            Action::Enter { pid, rule }
        }
        // A launcher or bootstrapper started the session and the game itself
        // came to the front: the session follows the game, so the launcher
        // closing does not end it.
        (Phase::Gaming { pid, .. }, Input::Foreground { pid: front, exe }) if front != pid => {
            match rule_for(rules, exe) {
                Some(next) => {
                    *phase = Phase::Gaming { pid: front, rule: next };
                    Action::Enter { pid: front, rule: next }
                }
                None => Action::Nothing,
            }
        }
        // Alt-tab to Discord mid-match keeps the game's rate; only the game
        // ending ends it.
        (Phase::Gaming { pid, rule }, Input::Exited { pid: gone }) if pid == gone => {
            *phase = Phase::Leaving { rule, since: now };
            Action::Nothing
        }
        // A game came to the front within the grace period: the one that
        // restarted itself, or the game its launcher handed over to.
        (Phase::Leaving { .. }, Input::Foreground { pid, exe }) if rule_for(rules, exe).is_some() => {
            let rule = rule_for(rules, exe).unwrap_or_default();
            *phase = Phase::Gaming { pid, rule };
            Action::Enter { pid, rule }
        }
        (Phase::Leaving { since, .. }, Input::Tick) if ms_since(since, now) >= LEAVE_MS => {
            *phase = Phase::Desktop;
            Action::Leave
        }
        _ => Action::Nothing,
    }
}

/// Only arming and leaving keep a clock; otherwise the worker just waits.
pub(crate) fn needs_tick(phase: Phase) -> bool {
    matches!(phase, Phase::Arming { .. } | Phase::Leaving { .. })
}

/// The highest rate the mouse offers at or under the wish (4000 asked of a
/// 1000 Hz mouse gives 1000), else its lowest.
pub(crate) fn best_rate(choices: &[u16], wanted: u16) -> Option<u16> {
    choices
        .iter()
        .copied()
        .filter(|hz| *hz <= wanted)
        .max()
        .or_else(|| choices.iter().copied().min())
}

// --- what the window is told --------------------------------------------------

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameEstimate {
    pub(crate) name: String,
    pub(crate) history_key: Option<String>,
    /// The mouse's rate in this game; `None` for anything that is not one.
    pub(crate) rate_hz: Option<u16>,
    pub(crate) minutes: u32,
    pub(crate) guessed: bool,
    /// Will not last the match.
    pub(crate) short: bool,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct ActiveGame {
    pub(crate) label: String,
    pub(crate) exe: String,
    pub(crate) rate_hz: u16,
    pub(crate) dpi: Option<u16>,
    pub(crate) match_minutes: u16,
    pub(crate) estimates: Vec<GameEstimate>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameStatus {
    pub(crate) active: Option<ActiveGame>,
    /// The program last in front, offered as a one-click new rule.
    pub(crate) last_foreground: Option<String>,
    /// Games found on their own, newest last.
    pub(crate) detected: Vec<String>,
}

/// How long each shown device lasts in this game, the mouse at the rate the
/// game is about to get.
pub(crate) fn estimates(
    devices: &[DeviceReading],
    raised: &HashMap<String, u16>,
    match_minutes: u16,
    exe: &str,
    skip: impl Fn(&DeviceReading) -> bool,
) -> Vec<GameEstimate> {
    devices
        .iter()
        .filter(|device| can_alert_for(device) && !device.charging && !skip(device))
        .filter_map(|device| {
            let rate = device
                .mouse_config
                .as_ref()
                .and_then(|config| raised.get(&config.target).copied().or(config.polling_hz));
            let RateEstimate { minutes, guessed } = minutes_in_game(device, exe, rate)?;
            Some(GameEstimate {
                name: device.display_name(),
                history_key: device.history_key.clone(),
                rate_hz: rate,
                minutes,
                guessed,
                short: minutes < u32::from(match_minutes),
            })
        })
        .collect()
}

mod worker;
pub(crate) use worker::*;

#[cfg(test)]
mod tests;
