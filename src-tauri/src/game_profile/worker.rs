//! The worker: blocks on its channel, writes the rate on entry and exit,
//! and keeps what the mouse had so a crash never strands it.

use super::*;

pub(crate) enum Signal {
    /// `path` is the executable's full path, for telling a game by where it
    /// is installed.
    Foreground { pid: u32, exe: String, path: String },
    Exited { pid: u32 },
    /// Settings changed; a game turned off mid-match is left at once.
    Settings,
}

/// What a mouse had before a game, to put back after it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Before {
    pub(crate) rate_hz: Option<u16>,
    /// `None` when no game has changed it: it is the user's to change then.
    pub(crate) dpi: Option<u16>,
    /// The Ajazz stage `dpi` is from. A game's DPI goes into that stage and no
    /// other, so one chosen meanwhile by the mouse's button is not overwritten.
    pub(crate) stage: Option<u8>,
}

impl Before {
    /// Let go of what the user has just set. A DPI cannot go back without its
    /// stage, so either one takes both. Says whether anything was let go.
    fn give_up(&mut self, change: &MouseChange) -> bool {
        let had = *self;
        if change.onboard || change.dpi.is_some() || change.stage.is_some() {
            (self.dpi, self.stage) = (None, None);
        }
        if change.onboard || change.polling_hz.is_some() {
            self.rate_hz = None;
        }
        *self != had
    }
}

/// The restores still to be made, by mouse target, as they are kept on disk.
pub(crate) trait Owed {
    fn owed(&self) -> HashMap<String, Before>;
    fn set_owed(&self, before: &HashMap<String, Before>);
}

impl Owed for AppHandle {
    fn owed(&self) -> HashMap<String, Before> {
        saved_before(crate::store::session_value(self, RESTORE_KEY))
    }

    fn set_owed(&self, before: &HashMap<String, Before>) {
        crate::store::session_set(self, RESTORE_KEY, serde_json::to_value(before).unwrap_or_default());
    }
}

/// Whether the mouse still has this stage; one that is switched off holds 0.
fn has_stage(mouse: &MouseConfig, stage: u8) -> bool {
    mouse.stages.get(usize::from(stage)).is_some_and(|dpi| *dpi != 0)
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

/// The rule of the game in front. By name, not by the place `step` found it at:
/// the list may have changed in the seconds since the game came to the front.
pub(crate) fn front_rule(rules: &[GameRule], front: Option<&str>) -> Option<GameRule> {
    rules.get(rule_for(rules, front?)?).cloned()
}

/// Whether to try the saved restores now: a setting may be what had them
/// refused. Not with every poll: by then they could overwrite what the user
/// has set in G HUB or Synapse meanwhile.
pub(crate) fn retries_restores(signal: Option<&Signal>, in_game: bool) -> bool {
    matches!(signal, Some(Signal::Settings)) && !in_game
}

/// The next signal; `None` when the clock ticked first. Changes of the settings
/// that wait behind one count as that one, since each can retry the restores and
/// a sleeping mouse takes seconds to refuse. The signal after them is `held` for
/// the next call.
pub(crate) fn next_signal(
    rx: &Receiver<Signal>,
    held: &mut Option<Signal>,
    tick: bool,
) -> Result<Option<Signal>, RecvTimeoutError> {
    let signal = match held.take() {
        Some(signal) => signal,
        None if tick => match rx.recv_timeout(TICK) {
            Err(RecvTimeoutError::Timeout) => return Ok(None),
            signal => signal?,
        },
        None => rx.recv()?,
    };
    if matches!(signal, Signal::Settings) {
        *held = rx.try_iter().find(|next| !matches!(next, Signal::Settings));
    }
    Ok(Some(signal))
}

fn run(app: AppHandle, shared: Arc<Shared>, rx: Receiver<Signal>, exits: Sender<Signal>) {
    // The next game must find what the mouse has now, not the last reading.
    let restore = || {
        restore_saved(&app, &shared.restores_in_game, |target, change| {
            devices::apply_mouse_change(target, change)
                .inspect(|config| crate::commands::publish_mouse_config(&app, &shared, config.clone()))
        })
    };
    restore();
    // Kept in the shared status only, so the window can forget one.
    shared.game_status.locked().detected = crate::store::session_value(&app, DETECTED_KEY)
        .and_then(|value| serde_json::from_value(value).ok())
        .unwrap_or_default();
    let mut phase = Phase::Desktop;
    let mut running: Option<Running> = None;
    let mut held = None;
    loop {
        let Ok(signal) = next_signal(&rx, &mut held, needs_tick(phase)) else { return };
        if retries_restores(signal.as_ref(), running.is_some()) {
            restore();
        }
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
            Action::Enter { pid, .. } => {
                let front = shared.game_status.locked().last_foreground.clone();
                let Some(rule) = front_rule(&rules, front.as_deref()) else {
                    phase = Phase::Desktop;
                    continue;
                };
                watch_exit(pid, exits.clone());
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
/// allows; `None` when it already has them. The DPI names the stage that was
/// read: the mouse's button may have moved it to another one since.
pub(crate) fn game_change(mouse: &MouseConfig, rule: &GameRule) -> Option<MouseChange> {
    let rate = mouse
        .polling_hz
        .and_then(|_| best_rate(&mouse.polling_choices, rule.rate_hz))
        .filter(|hz| Some(*hz) != mouse.polling_hz);
    let dpi = rule
        .dpi
        .and_then(|wanted| nearest_dpi(&mouse.dpi_ranges, wanted))
        .filter(|dpi| mouse.dpi.is_some() && Some(*dpi) != mouse.dpi);
    let stage = mouse.stage.filter(|_| dpi.is_some());
    (rate.is_some() || dpi.is_some()).then(|| MouseChange { polling_hz: rate, dpi, stage, ..Default::default() })
}

/// The change that puts a mouse back: the desktop settings when chosen,
/// otherwise what it had before the game.
pub(crate) fn desktop_change(before: &Before, settings: &GameProfileSettings, mouse: Option<&MouseConfig>) -> MouseChange {
    let mut before = *before;
    // A stage the mouse no longer has cannot get its DPI back, and the mouse
    // would refuse the rate along with it.
    if before.stage.is_some_and(|stage| mouse.is_some_and(|mouse| !has_stage(mouse, stage))) {
        (before.dpi, before.stage) = (None, None);
    }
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
        stage: before.stage.or(mouse.and_then(|mouse| mouse.stage)).filter(|_| dpi.is_some()),
        ..Default::default()
    }
}

/// What each mouse had before the game, and the changes the game asks for.
/// A mouse that may not be written gets neither: its settings are in other
/// hands, and what it has now must not be put back over them later.
///
/// `carried`: what the mice had before a game that restarted itself, which
/// is still what to go back to. Without one it is `saved`, the restores that
/// were refused so far: those mice still have an earlier game's settings.
pub(crate) fn plan_entry(
    mice: &[MouseConfig],
    rule: &GameRule,
    carried: Option<HashMap<String, Before>>,
    saved: Option<serde_json::Value>,
    writable: impl Fn(&str) -> bool,
) -> (HashMap<String, Before>, Vec<(String, MouseChange)>) {
    // shortcut: a kept entry can be older than a choice the user has made since
    // in G HUB or Synapse, which the end of this game then overwrites; compare
    // it with what the mouse has now if that ever bothers anyone. A choice made
    // in this app has changed the entry; see `user_change`.
    let mut before = carried.unwrap_or_else(|| saved_before(saved));
    let mut plan = Vec::new();
    for mouse in mice.iter().filter(|mouse| writable(&mouse.target)) {
        let had = before.entry(mouse.target.clone()).or_insert(Before {
            rate_hz: mouse.polling_hz,
            dpi: None,
            stage: None,
        });
        if had.stage.is_some_and(|stage| !has_stage(mouse, stage)) {
            (had.dpi, had.stage) = (None, None);
        }
        if let Some(mut change) = game_change(mouse, rule) {
            if change.dpi.is_some() {
                if had.dpi.is_none() {
                    (had.dpi, had.stage) = (mouse.dpi, mouse.stage);
                }
                // An entry from an earlier game may be for another stage than the
                // mouse is on now, and only that one gets its own DPI back.
                change.stage = had.stage.or(change.stage);
            }
            plan.push((mouse.target.clone(), change));
        }
    }
    (before, plan)
}

/// Write a game's settings, and say which mice got which rate. A quit sets
/// `quitting` and then restores under `in_game`: a mouse written here before
/// that is put back by it, and one whose turn comes later is not written.
pub(crate) fn write_plan(
    plan: impl IntoIterator<Item = (String, MouseChange)>,
    in_game: &Mutex<bool>,
    quitting: &AtomicBool,
    apply: impl Fn(&str, &MouseChange) -> bool,
) -> HashMap<String, u16> {
    let mut raised = HashMap::new();
    for (target, change) in plan {
        let _in_game = in_game.locked();
        if quitting.load(Ordering::Acquire) {
            break;
        }
        if apply(&target, &change) {
            if let Some(hz) = change.polling_hz {
                raised.insert(target, hz);
            }
        }
    }
    raised
}

fn enter(app: &AppHandle, shared: &Shared, rule: GameRule, carried: Option<HashMap<String, Before>>) -> Running {
    devices::diagnostics::emit_line(&format!("[game] {} started", rule.exe));
    // From here the entries are what this game's end puts back. A change of the
    // user's is either in them and in the reading, or comes after both.
    let mut in_game = shared.restores_in_game.locked();
    *in_game = true;
    let saved = crate::store::session_value(app, RESTORE_KEY);
    let (before, plan) = plan_entry(&mice(shared), &rule, carried, saved, |target| {
        devices::writable(target)
            .inspect_err(|err| devices::diagnostics::emit_line(&format!("[game] {target} left alone: {err}")))
            .is_ok()
    });
    // Written down before the mouse is touched; see the module note. Once the
    // app is quitting no mouse is, so that would only leave a restore behind.
    if !shared.shutting_down.load(Ordering::Acquire) {
        app.set_owed(&before);
    }
    drop(in_game);
    let raised = write_plan(plan, &shared.restores_in_game, &shared.shutting_down, |target, change| {
        apply(app, shared, target, change)
    });
    let game = Running { rule, before, raised };
    if shared.shutting_down.load(Ordering::Acquire) {
        return game;
    }
    let active = active_game(shared, &game);
    warn_before_match(app, shared, &active);
    shared.game_status.locked().active = Some(active);
    publish_status(app, shared);
    game
}

fn leave(app: &AppHandle, shared: &Shared, game: Running, settings: &GameProfileSettings) {
    devices::diagnostics::emit_line(&format!("[game] {} ended", game.rule.exe));
    // To the end: a change of the user's that comes now waits, is written last,
    // and finds the entries that are still owed.
    let mut in_game = shared.restores_in_game.locked();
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
    // A mouse that was asleep, out of range or in G HUB's or Synapse's hands
    // keeps its entry for next launch, the next change of the settings, or the
    // end of the next game.
    app.set_owed(&failed);
    *in_game = false;
    drop(in_game);
    shared.game_status.locked().active = None;
    publish_status(app, shared);
}

/// Called on a clean quit mid-match, so the mouse is not left at the game's
/// settings.
pub(crate) fn restore_now(app: &AppHandle, shared: &Shared) {
    restore_saved(app, &shared.restores_in_game, devices::apply_mouse_change);
}

/// Run a change the user makes in this app. A restore still owed to that mouse
/// is older, so what has been set is taken out of it. Not while a game runs:
/// its end puts back what the mouse had before the game.
pub(crate) fn user_change(
    store: &impl Owed,
    in_game: &Mutex<bool>,
    change: &MouseChange,
    apply: impl FnOnce() -> Result<MouseConfig, String>,
) -> Result<MouseConfig, String> {
    let in_game = in_game.locked();
    let config = apply()?;
    if !*in_game {
        let mut owed = store.owed();
        // By the name the mouse gives itself, as the entries are.
        if owed.get_mut(&config.target).is_some_and(|had| had.give_up(change)) {
            owed.retain(|_, had| *had != Before::default());
            store.set_owed(&owed);
        }
    }
    Ok(config)
}

/// The restores still to be made, as the session store holds them.
pub(crate) fn saved_before(value: Option<serde_json::Value>) -> HashMap<String, Before> {
    let Some(value) = value else { return HashMap::new() };
    // Before 0.3.46 only the rate was kept, as a bare number.
    serde_json::from_value(value.clone())
        .or_else(|_| {
            serde_json::from_value::<HashMap<String, u16>>(value).map(|rates| {
                rates
                    .into_iter()
                    .map(|(target, hz)| (target, Before { rate_hz: Some(hz), dpi: None, stage: None }))
                    .collect()
            })
        })
        .unwrap_or_default()
}

/// Try every saved restore, and keep those that fail.
pub(crate) fn restore_saved(
    store: &impl Owed,
    in_game: &Mutex<bool>,
    apply: impl Fn(&str, &MouseChange) -> Result<MouseConfig, String>,
) {
    let _in_game = in_game.locked();
    let saved = store.owed();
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
        match apply(&target, &change) {
            Ok(_) => devices::diagnostics::emit_line(&format!("[game] restored {target} to {change:?}")),
            Err(err) => {
                devices::diagnostics::emit_line(&format!("[game] restore {target} failed: {err}"));
                left.insert(target, had);
            }
        }
    }
    store.set_owed(&left);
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
