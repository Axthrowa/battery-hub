// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Game profiles: a game the user listed coming to the front raises the
//! mouse's report rate; the game ending puts back what the mouse had. As the
//! game starts, every device that will not last a match is named.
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

use crate::api::{minutes_at, RateEstimate};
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
const MAX_RULES: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameRule {
    /// File name of the game's executable, any case, e.g. `TslGame.exe`.
    pub(crate) exe: String,
    pub(crate) label: String,
    pub(crate) rate_hz: u16,
    /// How long one match usually runs, for the warning as it starts.
    pub(crate) match_minutes: u16,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub(crate) struct GameProfileSettings {
    /// Off until the user turns it on: it writes to their mouse.
    pub(crate) enabled: bool,
    /// The rate after a game; `None` puts back what the mouse had before.
    pub(crate) desktop_rate_hz: Option<u16>,
    pub(crate) rules: Vec<GameRule>,
}

impl Default for GameProfileSettings {
    fn default() -> Self {
        Self { enabled: false, desktop_rate_hz: None, rules: default_rules() }
    }
}

pub(crate) fn default_rules() -> Vec<GameRule> {
    let rule = |exe: &str, label: &str, match_minutes| GameRule {
        exe: exe.into(),
        label: label.into(),
        rate_hz: 4000,
        match_minutes,
    };
    vec![
        rule("TslGame.exe", "PUBG: BATTLEGROUNDS", 30),
        rule("cod.exe", "Call of Duty", 25),
        rule("cs2.exe", "Counter-Strike 2", 40),
        rule("VALORANT-Win64-Shipping.exe", "VALORANT", 35),
        rule("FortniteClient-Win64-Shipping.exe", "Fortnite", 25),
        rule("r5apex.exe", "Apex Legends", 20),
    ]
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
            rule.match_minutes = rule.match_minutes.clamp(1, 240);
        }
        self.desktop_rate_hz = self.desktop_rate_hz.map(|hz| hz.clamp(125, 8000));
        self
    }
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
        // Alt-tab to Discord mid-match keeps the game's rate; only the game
        // ending ends it.
        (Phase::Gaming { pid, rule }, Input::Exited { pid: gone }) if pid == gone => {
            *phase = Phase::Leaving { rule, since: now };
            Action::Nothing
        }
        // The game came back within the grace period (it restarted itself).
        (Phase::Leaving { rule, .. }, Input::Foreground { pid, exe }) if rule_for(rules, exe) == Some(rule) => {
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
    pub(crate) match_minutes: u16,
    pub(crate) estimates: Vec<GameEstimate>,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct GameStatus {
    pub(crate) active: Option<ActiveGame>,
    /// The program last in front, offered as a one-click new rule.
    pub(crate) last_foreground: Option<String>,
}

/// How long each shown device lasts in this game, the mouse at the rate the
/// game is about to get.
pub(crate) fn estimates(
    devices: &[DeviceReading],
    raised: &HashMap<String, u16>,
    match_minutes: u16,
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
            let RateEstimate { minutes, guessed } = minutes_at(device, rate)?;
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
    Foreground { pid: u32, exe: String },
    Exited { pid: u32 },
    /// Settings changed; a game turned off mid-match is left at once.
    Settings,
}

struct Running {
    rule: GameRule,
    /// Mouse target to the rate it had before the game.
    before: HashMap<String, u16>,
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

fn run(app: AppHandle, shared: Arc<Shared>, rx: Receiver<Signal>, exits: Sender<Signal>) {
    restore_saved(&app);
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
        if let Some(Signal::Foreground { exe, .. }) = &signal {
            shared.game_status.locked().last_foreground = Some(exe.clone());
        }
        if !settings.enabled {
            phase = Phase::Desktop;
            if let Some(game) = running.take() {
                leave(&app, &shared, game, &settings);
            }
            continue;
        }
        let input = match &signal {
            Some(Signal::Foreground { pid, exe }) => Input::Foreground { pid: *pid, exe },
            Some(Signal::Exited { pid }) => Input::Exited { pid: *pid },
            Some(Signal::Settings) | None => Input::Tick,
        };
        match step(&mut phase, input, &settings.rules, now_ms()) {
            Action::Enter { pid, rule } => {
                watch_exit(pid, exits.clone());
                let rule = settings.rules[rule].clone();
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

/// Every mouse in the last snapshot that can change its rate, once each.
fn mice(shared: &Shared) -> Vec<MouseConfig> {
    let snapshot = shared.last_snapshot.locked().clone();
    let mut seen = std::collections::HashSet::new();
    snapshot
        .map(|snapshot| snapshot.devices)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|device| device.mouse_config)
        .filter(|config| config.polling_hz.is_some() && !config.polling_choices.is_empty())
        .filter(|config| seen.insert(config.target.clone()))
        .collect()
}

fn set_rate(app: &AppHandle, shared: &Shared, target: &str, hz: u16) -> bool {
    let change = MouseChange { polling_hz: Some(hz), ..Default::default() };
    match devices::apply_mouse_change(target, &change) {
        Ok(config) => {
            devices::diagnostics::emit_line(&format!("[game] {target} -> {hz} Hz (now {:?})", config.polling_hz));
            crate::commands::publish_mouse_config(app, shared, config);
            true
        }
        Err(err) => {
            devices::diagnostics::emit_line(&format!("[game] {target} -> {hz} Hz refused: {err}"));
            false
        }
    }
}

/// `carried`: the rates from before a game that restarted itself, which are
/// still the ones to go back to.
fn enter(app: &AppHandle, shared: &Shared, rule: GameRule, carried: Option<HashMap<String, u16>>) -> Running {
    devices::diagnostics::emit_line(&format!("[game] {} started", rule.exe));
    let mut before = carried.unwrap_or_default();
    let mut plan = Vec::new();
    for mouse in mice(shared) {
        let (Some(now), Some(hz)) = (mouse.polling_hz, best_rate(&mouse.polling_choices, rule.rate_hz)) else {
            continue;
        };
        before.entry(mouse.target.clone()).or_insert(now);
        if now != hz {
            plan.push((mouse.target, hz));
        }
    }
    // Written down before the mouse is touched; see the module note.
    save_restore(app, &before);
    let mut raised = HashMap::new();
    for (target, hz) in plan {
        if set_rate(app, shared, &target, hz) {
            raised.insert(target, hz);
        }
    }
    let game = Running { rule, before, raised };
    let active = active_game(shared, &game);
    warn_before_match(app, shared, &active);
    publish(app, shared, Some(active));
    game
}

fn leave(app: &AppHandle, shared: &Shared, game: Running, settings: &GameProfileSettings) {
    devices::diagnostics::emit_line(&format!("[game] {} ended", game.rule.exe));
    let mut failed = HashMap::new();
    for (target, had) in &game.before {
        let back = settings.desktop_rate_hz.unwrap_or(*had);
        if !set_rate(app, shared, target, back) {
            failed.insert(target.clone(), *had);
        }
    }
    // A mouse that was asleep or out of range keeps its entry for next launch.
    save_restore(app, &failed);
    publish(app, shared, None);
}

/// Called on a clean quit mid-match, so the mouse is not left raised.
pub(crate) fn restore_now(app: &AppHandle) {
    restore_saved(app);
}

fn restore_saved(app: &AppHandle) {
    let saved: HashMap<String, u16> = crate::store::session_value(app, RESTORE_KEY)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    if saved.is_empty() {
        return;
    }
    let mut left = HashMap::new();
    for (target, hz) in saved {
        let change = MouseChange { polling_hz: Some(hz), ..Default::default() };
        match devices::apply_mouse_change(&target, &change) {
            Ok(_) => devices::diagnostics::emit_line(&format!("[game] restored {target} to {hz} Hz")),
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[game] restore {target} to {hz} Hz failed: {err}"));
                left.insert(target, hz);
            }
        }
    }
    save_restore(app, &left);
}

fn save_restore(app: &AppHandle, rates: &HashMap<String, u16>) {
    let value = serde_json::to_value(rates).unwrap_or_default();
    crate::store::session_set(app, RESTORE_KEY, value);
}

fn active_game(shared: &Shared, game: &Running) -> ActiveGame {
    let devices = shared.last_snapshot.locked().clone().map(|s| s.devices).unwrap_or_default();
    let found = estimates(&devices, &game.raised, game.rule.match_minutes, |device| {
        is_hidden(shared, device, &devices)
    });
    ActiveGame {
        label: game.rule.label.clone(),
        exe: game.rule.exe.clone(),
        rate_hz: game.raised.values().copied().max().unwrap_or(game.rule.rate_hz),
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

fn publish(app: &AppHandle, shared: &Shared, active: Option<ActiveGame>) {
    let status = {
        let mut status = shared.game_status.locked();
        status.active = active;
        status.clone()
    };
    let _ = app.emit(EVENT_GAME_PROFILE, &status);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules() -> Vec<GameRule> {
        default_rules()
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
                GameRule { exe: "C:\\Games\\x.exe".into(), label: "x".into(), rate_hz: 4000, match_minutes: 30 },
                GameRule { exe: "game.exe".into(), label: "  ".into(), rate_hz: 64_000, match_minutes: 0 },
            ],
        }
        .sanitized();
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
        let found = estimates(std::slice::from_ref(&mouse), &raised, 30, |_| false);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].rate_hz, Some(4000));
        assert_eq!(found[0].minutes, 30, "15 points at 30 an hour");
        assert!(!found[0].guessed);
        assert!(!found[0].short, "30 minutes lasts a 30-minute match");
        let found = estimates(std::slice::from_ref(&mouse), &raised, 35, |_| false);
        assert!(found[0].short);
        let desktop = estimates(std::slice::from_ref(&mouse), &HashMap::new(), 35, |_| false);
        assert_eq!(desktop[0].minutes, 300, "at its own 1000 Hz");
    }
}
