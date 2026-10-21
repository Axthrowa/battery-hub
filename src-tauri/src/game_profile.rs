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
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Emitter};
use tauri_plugin_notification::NotificationExt;

use crate::api::{minutes_in_game, RateEstimate};
use crate::devices::{self, DeviceReading, MouseChange, MouseConfig};
use crate::notify::{can_alert_for, is_hidden};
use crate::{now_ms, LockExt, Shared};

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
    "eadesktop", "origin", "galaxyclient", "steam.exe", "agent.exe", "overlay",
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
        (Phase::Arming { pid, rule, since }, Input::Tick) if now.saturating_sub(since) >= ARM_MS => {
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
        (Phase::Leaving { since, .. }, Input::Tick) if now.saturating_sub(since) >= LEAVE_MS => {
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

// --- the worker ---------------------------------------------------------------

pub(crate) enum Signal {
    /// `path` is the executable's full path, for telling a game by where it
    /// is installed.
    Foreground { pid: u32, exe: String, path: String },
    Exited { pid: u32 },
    /// Settings changed; a game turned off mid-match is left at once.
    Settings,
}

/// What a mouse had before a game, to put back after it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Before {
    pub(crate) rate_hz: Option<u16>,
    pub(crate) dpi: Option<u16>,
    /// Ajazz writes DPI into the active stage; the stage goes back too, so a
    /// stage changed mid-match by the mouse's button is not overwritten.
    pub(crate) stage: Option<u8>,
}

struct Running {
    rule: GameRule,
    /// Mouse target to what it had before the game.
    before: HashMap<String, Before>,
    /// Mouse target to the rate it runs at in this game.
    raised: HashMap<String, u16>,
}

pub(crate) fn spawn(app: AppHandle, shared: Arc<Shared>) -> Sender<Signal> {
    let (tx, rx) = std::sync::mpsc::channel();
    #[cfg(windows)]
    crate::game_watch::spawn(tx.clone());
    let exits = tx.clone();
    std::thread::Builder::new()
        .name("game-profile".into())
        .spawn(move || run(app, shared, rx, exits))
        .expect("game-profile thread");
    tx
}

/// The listed rules, then every game found on its own that the user has not
/// listed or ignored, with the automatic profile.
pub(crate) fn effective_rules(settings: &GameProfileSettings, detected: &[String]) -> Vec<GameRule> {
    let mut rules = settings.rules.clone();
    if settings.auto_detect {
        for exe in detected {
            if rule_for(&rules, exe).is_none() && !settings.is_ignored(exe) {
                rules.push(settings.auto_rule(exe));
            }
        }
    }
    rules
}

fn run(app: AppHandle, shared: Arc<Shared>, rx: Receiver<Signal>, exits: Sender<Signal>) {
    restore_saved(&app);
    // Kept in the shared status only, so the window can forget one.
    shared.game_status.locked().detected = crate::store::session_value(&app, DETECTED_KEY)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut phase = Phase::Desktop;
    let mut running: Option<Running> = None;
    loop {
        let signal = if needs_tick(phase) {
            match rx.recv_timeout(TICK) {
                Ok(signal) => Some(signal),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        } else {
            match rx.recv() {
                Ok(signal) => Some(signal),
                Err(_) => return,
            }
        };
        let settings = shared.game_profiles.locked().clone();
        let mut detected = shared.game_status.locked().detected.clone();
        if let Some(Signal::Foreground { exe, path, .. }) = &signal {
            shared.game_status.locked().last_foreground = Some(exe.clone());
            let known = rule_for(&settings.rules, exe).is_some() || detected.iter().any(|d| d.eq_ignore_ascii_case(exe));
            // A full list takes no more: adding then trimming dropped the new
            // game at once, so it was "detected" again on every switch to it.
            if settings.enabled
                && settings.auto_detect
                && !known
                && detected.len() < MAX_DETECTED
                && !settings.is_ignored(exe)
                && looks_like_game(path)
            {
                devices::diagnostics::emit_line(&format!("[game] detected {exe}"));
                detected.push(exe.clone());
                crate::store::session_set(&app, DETECTED_KEY, serde_json::to_value(&detected).unwrap_or_default());
                shared.game_status.locked().detected = detected.clone();
                publish_status(&app, &shared);
            }
        }
        if !settings.enabled {
            phase = Phase::Desktop;
            if let Some(game) = running.take() {
                leave(&app, &shared, game, &settings);
            }
            continue;
        }
        let rules = effective_rules(&settings, &detected);
        let input = match &signal {
            Some(Signal::Foreground { pid, exe, .. }) => Input::Foreground { pid: *pid, exe },
            Some(Signal::Exited { pid }) => Input::Exited { pid: *pid },
            Some(Signal::Settings) | None => Input::Tick,
        };
        match step(&mut phase, input, &rules, now_ms()) {
            Action::Enter { pid, rule } => {
                watch_exit(pid, exits.clone());
                let rule = rules[rule].clone();
                let carried = running.take().map(|game| game.before);
                running = Some(enter(&app, &shared, rule, carried));
            }
            Action::Leave => {
                if let Some(game) = running.take() {
                    leave(&app, &shared, game, &settings);
                }
            }
            Action::Nothing => {}
        }
    }
}

fn watch_exit(pid: u32, exits: Sender<Signal>) {
    #[cfg(windows)]
    crate::game_watch::watch_exit(pid, exits);
    #[cfg(not(windows))]
    let _ = (pid, exits);
}

/// Every mouse in the last snapshot that can change its rate or DPI, once each.
fn mice(shared: &Shared) -> Vec<MouseConfig> {
    let snapshot = shared.last_snapshot.locked().clone();
    let mut seen = std::collections::HashSet::new();
    snapshot
        .map(|snapshot| snapshot.devices)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|device| device.mouse_config)
        .filter(|config| {
            (config.polling_hz.is_some() && !config.polling_choices.is_empty())
                || (config.dpi.is_some() && !config.dpi_ranges.is_empty())
        })
        .filter(|config| seen.insert(config.target.clone()))
        .collect()
}

fn apply(app: &AppHandle, shared: &Shared, target: &str, change: &MouseChange) -> bool {
    match devices::apply_mouse_change(target, change) {
        Ok(config) => {
            devices::diagnostics::emit_line(&format!(
                "[game] {target} -> {:?} Hz {:?} DPI (now {:?} Hz {:?} DPI)",
                change.polling_hz, change.dpi, config.polling_hz, config.dpi
            ));
            crate::commands::publish_mouse_config(app, shared, config);
            true
        }
        Err(err) => {
            devices::diagnostics::emit_line(&format!("[game] {target} change {change:?} refused: {err}"));
            false
        }
    }
}

/// The change that gives `mouse` this game's rate and DPI, as near as it
/// allows; `None` when it already has them.
pub(crate) fn game_change(mouse: &MouseConfig, rule: &GameRule) -> Option<MouseChange> {
    let rate = mouse
        .polling_hz
        .and_then(|_| best_rate(&mouse.polling_choices, rule.rate_hz))
        .filter(|hz| Some(*hz) != mouse.polling_hz);
    let dpi = rule
        .dpi
        .and_then(|wanted| nearest_dpi(&mouse.dpi_ranges, wanted))
        .filter(|dpi| mouse.dpi.is_some() && Some(*dpi) != mouse.dpi);
    (rate.is_some() || dpi.is_some()).then(|| MouseChange { polling_hz: rate, dpi, ..Default::default() })
}

/// The change that puts a mouse back: the desktop settings when chosen,
/// otherwise what it had before the game.
pub(crate) fn desktop_change(before: &Before, settings: &GameProfileSettings, mouse: Option<&MouseConfig>) -> MouseChange {
    let rate = settings.desktop_rate_hz.or(before.rate_hz);
    let rate = match mouse {
        Some(mouse) if !mouse.polling_choices.is_empty() => rate.and_then(|hz| best_rate(&mouse.polling_choices, hz)),
        _ => rate,
    };
    let dpi = settings.desktop_dpi.or(before.dpi);
    let dpi = match mouse {
        Some(mouse) if !mouse.dpi_ranges.is_empty() => dpi.and_then(|value| nearest_dpi(&mouse.dpi_ranges, value)),
        _ => dpi,
    };
    MouseChange {
        polling_hz: rate,
        dpi,
        stage: before.stage.filter(|_| dpi.is_some()),
        ..Default::default()
    }
}

/// `carried`: what the mice had before a game that restarted itself, which
/// is still what to go back to.
fn enter(app: &AppHandle, shared: &Shared, rule: GameRule, carried: Option<HashMap<String, Before>>) -> Running {
    devices::diagnostics::emit_line(&format!("[game] {} started", rule.exe));
    let mut before = carried.unwrap_or_default();
    let mut plan = Vec::new();
    for mouse in mice(shared) {
        before.entry(mouse.target.clone()).or_insert(Before {
            rate_hz: mouse.polling_hz,
            dpi: mouse.dpi,
            stage: mouse.stage,
        });
        if let Some(change) = game_change(&mouse, &rule) {
            plan.push((mouse.target.clone(), change));
        }
    }
    // Written down before the mouse is touched; see the module note.
    save_restore(app, &before);
    let mut raised = HashMap::new();
    for (target, change) in plan {
        if apply(app, shared, &target, &change) {
            if let Some(hz) = change.polling_hz {
                raised.insert(target, hz);
            }
        }
    }
    let game = Running { rule, before, raised };
    let active = active_game(shared, &game);
    warn_before_match(app, shared, &active);
    shared.game_status.locked().active = Some(active);
    publish_status(app, shared);
    game
}

fn leave(app: &AppHandle, shared: &Shared, game: Running, settings: &GameProfileSettings) {
    devices::diagnostics::emit_line(&format!("[game] {} ended", game.rule.exe));
    let configs: HashMap<String, MouseConfig> = mice(shared).into_iter().map(|c| (c.target.clone(), c)).collect();
    let mut failed = HashMap::new();
    for (target, had) in &game.before {
        let change = desktop_change(had, settings, configs.get(target));
        if change.is_empty() {
            continue;
        }
        if !apply(app, shared, target, &change) {
            failed.insert(target.clone(), *had);
        }
    }
    // A mouse that was asleep or out of range keeps its entry for next launch.
    save_restore(app, &failed);
    shared.game_status.locked().active = None;
    publish_status(app, shared);
}

/// Called on a clean quit mid-match, so the mouse is not left at the game's
/// settings.
pub(crate) fn restore_now(app: &AppHandle) {
    restore_saved(app);
}

fn restore_saved(app: &AppHandle) {
    let Some(value) = crate::store::session_value(app, RESTORE_KEY) else { return };
    // Before 0.3.46 only the rate was kept, as a bare number.
    let saved: HashMap<String, Before> = serde_json::from_value(value.clone())
        .or_else(|_| {
            serde_json::from_value::<HashMap<String, u16>>(value).map(|rates| {
                rates
                    .into_iter()
                    .map(|(target, hz)| (target, Before { rate_hz: Some(hz), dpi: None, stage: None }))
                    .collect()
            })
        })
        .unwrap_or_default();
    if saved.is_empty() {
        return;
    }
    let mut left = HashMap::new();
    for (target, had) in saved {
        let change = MouseChange {
            polling_hz: had.rate_hz,
            dpi: had.dpi,
            stage: had.stage.filter(|_| had.dpi.is_some()),
            ..Default::default()
        };
        if change.is_empty() {
            continue;
        }
        match devices::apply_mouse_change(&target, &change) {
            Ok(_) => devices::diagnostics::emit_line(&format!("[game] restored {target} to {change:?}")),
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[game] restore {target} failed: {err}"));
                left.insert(target, had);
            }
        }
    }
    save_restore(app, &left);
}

fn save_restore(app: &AppHandle, before: &HashMap<String, Before>) {
    let value = serde_json::to_value(before).unwrap_or_default();
    crate::store::session_set(app, RESTORE_KEY, value);
}

fn active_game(shared: &Shared, game: &Running) -> ActiveGame {
    let devices = shared.last_snapshot.locked().clone().map(|s| s.devices).unwrap_or_default();
    let found = estimates(&devices, &game.raised, game.rule.match_minutes, &game.rule.exe, |device| {
        is_hidden(shared, device, &devices)
    });
    ActiveGame {
        label: game.rule.label.clone(),
        exe: game.rule.exe.clone(),
        rate_hz: game.raised.values().copied().max().unwrap_or(game.rule.rate_hz),
        dpi: game.rule.dpi,
        match_minutes: game.rule.match_minutes,
        estimates: found,
    }
}

/// Said as the game starts — the launcher or loading screen, before it goes
/// full screen and the usual toasts are held back.
fn warn_before_match(app: &AppHandle, shared: &Shared, game: &ActiveGame) {
    let lang = crate::i18n::Lang::of(&shared.locale.locked());
    for estimate in game.estimates.iter().filter(|estimate| estimate.short) {
        let (title, body) = lang.before_match(
            &game.label,
            &estimate.name,
            estimate.rate_hz,
            estimate.minutes,
            estimate.guessed,
            game.match_minutes,
        );
        match app.notification().builder().title(&title).body(&body).show() {
            Ok(()) => devices::diagnostics::emit_line(&format!("[game] warned: {body}")),
            Err(err) => devices::diagnostics::emit_line(&format!("[game] warning FAILED: {body} — {err}")),
        }
    }
}

fn publish_status(app: &AppHandle, shared: &Shared) {
    let status = shared.game_status.locked().clone();
    let _ = app.emit(EVENT_GAME_PROFILE, &status);
}

/// Forget a detected game (the window's "remove" on it).
pub(crate) fn forget_detected(app: &AppHandle, shared: &Shared, exe: &str) {
    let mut status = shared.game_status.locked();
    status.detected.retain(|d| !d.eq_ignore_ascii_case(exe));
    let value = serde_json::to_value(&status.detected).unwrap_or_default();
    drop(status);
    crate::store::session_set(app, DETECTED_KEY, value);
    publish_status(app, shared);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<GameRule> {
        let rule = |exe: &str, label: &str| GameRule { exe: exe.into(), label: label.into(), rate_hz: 4000, dpi: None, match_minutes: 30 };
        vec![rule("TslGame.exe", "PUBG: BATTLEGROUNDS"), rule("cod.exe", "Call of Duty")]
    }

    #[test]
    fn a_listed_game_raises_the_rate_once_it_has_stayed_in_front() {
        let rules = rules();
        let mut phase = Phase::Desktop;
        assert_eq!(step(&mut phase, Input::Foreground { pid: 7, exe: "tslgame.exe" }, &rules, 0), Action::Nothing);
        assert_eq!(step(&mut phase, Input::Tick, &rules, 1_000), Action::Nothing);
        assert_eq!(step(&mut phase, Input::Tick, &rules, ARM_MS), Action::Enter { pid: 7, rule: 0 });
        assert!(!needs_tick(phase), "a running game needs no clock");
    }

    #[test]
    fn a_launcher_flash_does_not_raise_the_rate() {
        let rules = rules();
        let mut phase = Phase::Desktop;
        step(&mut phase, Input::Foreground { pid: 7, exe: "TslGame.exe" }, &rules, 0);
        step(&mut phase, Input::Foreground { pid: 9, exe: "explorer.exe" }, &rules, 500);
        assert_eq!(phase, Phase::Desktop);
        assert_eq!(step(&mut phase, Input::Tick, &rules, 10_000), Action::Nothing);
    }

    #[test]
    fn alt_tab_keeps_the_game_rate_and_the_game_ending_brings_it_back() {
        let rules = rules();
        let mut phase = Phase::Gaming { pid: 7, rule: 0 };
        assert_eq!(step(&mut phase, Input::Foreground { pid: 9, exe: "discord.exe" }, &rules, 0), Action::Nothing);
        assert_eq!(phase, Phase::Gaming { pid: 7, rule: 0 });
        assert_eq!(step(&mut phase, Input::Exited { pid: 3 }, &rules, 0), Action::Nothing, "another process");
        assert_eq!(step(&mut phase, Input::Exited { pid: 7 }, &rules, 1_000), Action::Nothing);
        assert_eq!(step(&mut phase, Input::Tick, &rules, 5_000), Action::Nothing);
        assert_eq!(step(&mut phase, Input::Tick, &rules, 1_000 + LEAVE_MS), Action::Leave);
        assert_eq!(phase, Phase::Desktop);
    }

    #[test]
    fn a_game_that_restarts_itself_is_not_dropped() {
        let rules = rules();
        let mut phase = Phase::Leaving { rule: 0, since: 0 };
        let back = step(&mut phase, Input::Foreground { pid: 11, exe: "TSLGAME.EXE" }, &rules, 4_000);
        assert_eq!(back, Action::Enter { pid: 11, rule: 0 }, "the new process is watched");
        assert_eq!(phase, Phase::Gaming { pid: 11, rule: 0 });
    }

    #[test]
    fn best_rate_never_asks_more_than_the_mouse_has() {
        assert_eq!(best_rate(&[125, 500, 1000], 4000), Some(1000));
        assert_eq!(best_rate(&[125, 250, 500, 1000, 2000, 4000, 8000], 4000), Some(4000));
        assert_eq!(best_rate(&[1000, 2000], 500), Some(1000), "the lowest it has");
        assert_eq!(best_rate(&[], 1000), None);
    }

    #[test]
    fn sent_rules_are_kept_in_bounds() {
        let sent = GameProfileSettings {
            enabled: true,
            desktop_rate_hz: Some(1),
            rules: vec![
                GameRule { exe: "C:\\Games\\x.exe".into(), label: "x".into(), rate_hz: 4000, dpi: None, match_minutes: 30 },
                GameRule { exe: "game.exe".into(), label: "  ".into(), rate_hz: 64_000, dpi: Some(60_000), match_minutes: 0 },
            ],
            ignored: vec!["ok.exe".into(), "C:\\x.exe".into()],
            ..Default::default()
        }
        .sanitized();
        assert_eq!(sent.rules[0].dpi, Some(50_000));
        assert_eq!(sent.ignored, vec!["ok.exe".to_string()]);
        assert_eq!(sent.desktop_rate_hz, Some(125));
        assert_eq!(sent.rules.len(), 1, "a path is not a file name");
        assert_eq!(sent.rules[0].label, "game");
        assert_eq!(sent.rules[0].rate_hz, 8000);
        assert_eq!(sent.rules[0].match_minutes, 1);
    }

    #[test]
    fn the_match_estimate_uses_the_raised_rate_and_flags_short_devices() {
        let mut mouse = DeviceReading::ok(devices::Brand::new("Logitech"), "PRO X2", "2.4 GHz", 15, false);
        mouse.mouse_config = Some(MouseConfig {
            target: "logitech:c547:1".into(),
            dpi: None,
            stage: None,
            stages: Vec::new(),
            dpi_ranges: Vec::new(),
            polling_hz: Some(1000),
            polling_choices: vec![125, 1000, 4000],
            volatile: false,
            verified: true,
            buttons: Vec::new(),
        });
        // 1000 Hz: 3 points an hour; 4000 Hz: 30 points an hour.
        mouse.drain_by_rate.insert(1000, (6, 2 * 3_600_000));
        mouse.drain_by_rate.insert(4000, (30, 3_600_000));
        let raised = HashMap::from([("logitech:c547:1".to_string(), 4000)]);
        let found = estimates(std::slice::from_ref(&mouse), &raised, 30, "tslgame.exe", |_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rate_hz, Some(4000));
        assert_eq!(found[0].minutes, 30, "15 points at 30 an hour");
        assert!(!found[0].guessed);
        assert!(!found[0].short, "30 minutes lasts a 30-minute match");
        let found = estimates(std::slice::from_ref(&mouse), &raised, 35, "tslgame.exe", |_| false);
        assert!(found[0].short);
        let desktop = estimates(std::slice::from_ref(&mouse), &HashMap::new(), 35, "tslgame.exe", |_| false);
        assert_eq!(desktop[0].minutes, 300, "at its own 1000 Hz");
        // What PUBG itself has cost wins over the rate's estimate: 45 points
        // an hour there, so 15% is 20 minutes.
        mouse.drain_by_game.insert("tslgame.exe".into(), (45, 3_600_000));
        let in_game = estimates(std::slice::from_ref(&mouse), &raised, 30, "TslGame.exe", |_| false);
        assert_eq!((in_game[0].minutes, in_game[0].guessed), (20, false));
    }

    #[test]
    fn a_game_is_told_by_its_library_folder_not_its_launcher() {
        assert!(looks_like_game(r"C:\Program Files (x86)\Steam\steamapps\common\PUBG\TslGame\Binaries\Win64\TslGame.exe"));
        assert!(looks_like_game(r"D:\SteamLibrary\steamapps\common\Counter-Strike Global Offensive\game\bin\win64\cs2.exe"));
        assert!(looks_like_game(r"C:\Riot Games\VALORANT\live\ShooterGame\Binaries\Win64\VALORANT-Win64-Shipping.exe"));
        assert!(!looks_like_game(r"C:\Riot Games\Riot Client\RiotClientServices.exe"), "the launcher");
        assert!(!looks_like_game(r"C:\Program Files (x86)\Steam\steamapps\common\X\EasyAntiCheat_EOS_Setup.exe"));
        assert!(!looks_like_game(r"C:\Program Files (x86)\Steam\steam.exe"), "not in a library");
        assert!(!looks_like_game(r"C:\Program Files\Mozilla Firefox\firefox.exe"));
    }

    #[test]
    fn nearest_dpi_snaps_to_what_the_mouse_accepts() {
        let ranges = [[50, 10_000, 50], [10_100, 42_000, 100]];
        assert_eq!(nearest_dpi(&ranges, 1600), Some(1600));
        assert_eq!(nearest_dpi(&ranges, 1625), Some(1650), "half way rounds up");
        assert_eq!(nearest_dpi(&ranges, 10_040), Some(10_000));
        assert_eq!(nearest_dpi(&ranges, 60_000), Some(42_000));
        assert_eq!(nearest_dpi(&[], 800), None);
    }

    fn mouse() -> MouseConfig {
        MouseConfig {
            target: "ajazz:5007".into(),
            dpi: Some(1600),
            stage: Some(2),
            stages: vec![800, 1200, 1600, 3200],
            dpi_ranges: vec![[50, 26_000, 50]],
            polling_hz: Some(1000),
            polling_choices: vec![125, 500, 1000, 2000, 4000],
            volatile: false,
            verified: true,
            buttons: Vec::new(),
        }
    }

    #[test]
    fn a_game_gets_its_rate_and_dpi_and_the_desktop_gets_them_back() {
        let mut rule = rules().remove(0);
        rule.dpi = Some(800);
        let change = game_change(&mouse(), &rule).unwrap();
        assert_eq!((change.polling_hz, change.dpi, change.stage), (Some(4000), Some(800), None));
        rule.rate_hz = 1000;
        rule.dpi = None;
        assert_eq!(game_change(&mouse(), &rule), None, "already right");

        let before = Before { rate_hz: Some(1000), dpi: Some(1600), stage: Some(2) };
        let settings = GameProfileSettings::default();
        let back = desktop_change(&before, &settings, Some(&mouse()));
        assert_eq!((back.polling_hz, back.dpi, back.stage), (Some(1000), Some(1600), Some(2)));
        let settings = GameProfileSettings { desktop_rate_hz: Some(500), desktop_dpi: Some(1210), ..Default::default() };
        let back = desktop_change(&before, &settings, Some(&mouse()));
        assert_eq!((back.polling_hz, back.dpi), (Some(500), Some(1200)), "desktop settings, snapped");
    }

    #[test]
    fn detected_games_join_the_listed_ones_unless_ignored() {
        let settings = GameProfileSettings {
            rules: rules(),
            auto_dpi: Some(800),
            ignored: vec!["Notes.exe".into()],
            ..Default::default()
        };
        let detected = vec!["eldenring.exe".to_string(), "notes.exe".to_string(), "TSLGAME.EXE".to_string()];
        let all = effective_rules(&settings, &detected);
        assert_eq!(all.len(), 3, "two listed, one detected");
        assert_eq!(all[2].exe, "eldenring.exe");
        assert_eq!((all[2].rate_hz, all[2].dpi, all[2].label.as_str()), (4000, Some(800), "eldenring"));
        let off = GameProfileSettings { auto_detect: false, ..settings };
        assert_eq!(effective_rules(&off, &detected).len(), 2);
    }

    #[test]
    fn a_rate_only_restore_from_an_older_version_is_still_read() {
        let old = serde_json::json!({ "logitech:c547:1": 1000 });
        let parsed: Result<HashMap<String, Before>, _> = serde_json::from_value(old.clone());
        assert!(parsed.is_err(), "the old shape needs the fallback");
        let rates: HashMap<String, u16> = serde_json::from_value(old).unwrap();
        assert_eq!(rates["logitech:c547:1"], 1000);
    }

    #[test]
    fn the_session_follows_the_game_its_launcher_hands_over_to() {
        let mut list = rules();
        list.push(GameRule { exe: "ExecPubg.exe".into(), label: "boot".into(), rate_hz: 4000, dpi: None, match_minutes: 30 });
        let mut phase = Phase::Gaming { pid: 5, rule: 2 };
        let handed = step(&mut phase, Input::Foreground { pid: 9, exe: "TslGame.exe" }, &list, 0);
        assert_eq!(handed, Action::Enter { pid: 9, rule: 0 }, "the game's exit is watched now");
        assert_eq!(step(&mut phase, Input::Exited { pid: 5 }, &list, 1_000), Action::Nothing, "the launcher closing");
        assert_eq!(phase, Phase::Gaming { pid: 9, rule: 0 });
        assert_eq!(step(&mut phase, Input::Foreground { pid: 3, exe: "discord.exe" }, &list, 0), Action::Nothing);
    }

    #[test]
    fn anti_cheat_starters_are_not_games() {
        assert!(!looks_like_game(r"D:\SteamLibrary\steamapps\common\PUBG\TslGame\Binaries\Win64\TslGame_BE.exe"));
        assert!(!looks_like_game(r"D:\SteamLibrary\steamapps\common\PUBG\TslGame\Binaries\Win64\ExecPubg.exe"));
        assert!(looks_like_game(r"D:\SteamLibrary\steamapps\common\PUBG\TslGame\Binaries\Win64\TslGame.exe"));
    }
}
