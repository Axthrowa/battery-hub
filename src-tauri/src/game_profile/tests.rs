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
fn a_list_that_changes_while_a_game_starts_does_not_swap_its_rule() {
    let mut rules = rules();
    let mut phase = Phase::Desktop;
    step(&mut phase, Input::Foreground { pid: 7, exe: "cod.exe" }, &rules, 0);
    rules.insert(0, GameRule { exe: "new.exe".into(), ..rules[0].clone() });
    let Action::Enter { rule: place, .. } = step(&mut phase, Input::Tick, &rules, ARM_MS) else { panic!("{phase:?}") };
    assert_eq!(rules[place].exe, "TslGame.exe", "the place is another game's by now");
    assert_eq!(front_rule(&rules, Some("COD.EXE")).unwrap().exe, "cod.exe");
    rules.pop();
    assert_eq!(front_rule(&rules, Some("cod.exe")), None, "taken off the list meanwhile");
    assert_eq!(front_rule(&rules, None), None);
}

#[test]
fn a_clock_set_back_does_not_keep_the_game_rate_or_hold_it_off() {
    let rules = rules();
    let mut phase = Phase::Arming { pid: 7, rule: 0, since: 3_600_000 };
    assert_eq!(step(&mut phase, Input::Tick, &rules, 1_000), Action::Enter { pid: 7, rule: 0 });
    let mut phase = Phase::Leaving { rule: 0, since: 3_600_000 };
    assert_eq!(step(&mut phase, Input::Tick, &rules, 1_000), Action::Leave);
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
fn a_game_with_origin_in_its_name_is_a_game() {
    assert!(looks_like_game(r"D:\SteamLibrary\steamapps\common\Assassin's Creed Origins\ACOrigins.exe"));
    assert!(looks_like_game(r"C:\Program Files\EA Games\Dragon Age\bin_ship\DragonAgeOrigins.exe"));
    assert!(!looks_like_game(r"C:\Program Files\EA Games\Origin\Origin.exe"));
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
    assert_eq!((change.polling_hz, change.dpi, change.stage), (Some(4000), Some(800), Some(2)));
    rule.dpi = None;
    assert_eq!(game_change(&mouse(), &rule).unwrap().stage, None, "a rate alone is for no stage");
    rule.rate_hz = 1000;
    assert_eq!(game_change(&mouse(), &rule), None, "already right");

    let before = Before { rate_hz: Some(1000), dpi: Some(1600), stage: Some(2) };
    let settings = GameProfileSettings::default();
    let back = desktop_change(&before, &settings, Some(&mouse()));
    assert_eq!((back.polling_hz, back.dpi, back.stage), (Some(1000), Some(1600), Some(2)));
    let settings = GameProfileSettings { desktop_rate_hz: Some(500), desktop_dpi: Some(1210), ..Default::default() };
    let back = desktop_change(&before, &settings, Some(&mouse()));
    assert_eq!((back.polling_hz, back.dpi), (Some(500), Some(1200)), "desktop settings, snapped");
}

/// What an Ajazz mouse does with a change: a stage named in it becomes the
/// active one, a DPI goes into that stage, or without one into the active
/// stage, and a stage the mouse does not have is refused.
fn take(stages: &mut [u16], active: &mut u8, change: &MouseChange) -> bool {
    let stage = change.stage.unwrap_or(*active);
    let Some(slot) = stages.get_mut(usize::from(stage)) else { return false };
    *slot = change.dpi.unwrap_or(*slot);
    *active = stage;
    true
}

fn reading(stages: &[u16], stage: u8) -> MouseConfig {
    MouseConfig { dpi: stages.get(usize::from(stage)).copied(), stage: Some(stage), stages: stages.to_vec(), ..mouse() }
}

fn game_at_400_dpi() -> GameRule {
    GameRule { dpi: Some(400), ..rules().remove(0) }
}

#[test]
fn a_stage_changed_after_the_last_reading_keeps_its_dpi() {
    let (mut stages, mut active) = ([800, 1600], 0);
    let last_reading = reading(&stages, active);
    active = 1; // the mouse's button
    let (before, plan) = plan_entry(&[last_reading], &game_at_400_dpi(), None, None, |_| true);
    assert!(take(&mut stages, &mut active, &plan[0].1));
    assert_eq!((stages, active), ([400, 1600], 0));
    let back = desktop_change(&before[&plan[0].0], &GameProfileSettings::default(), Some(&reading(&stages, active)));
    assert!(take(&mut stages, &mut active, &back));
    assert_eq!((stages, active), ([800, 1600], 0));
}

/// The entry, carried or saved, gives one stage its DPI back, so that is the
/// only one a game may write to.
#[test]
fn a_stage_changed_in_the_game_before_keeps_its_dpi() {
    let had = Before { rate_hz: Some(1000), dpi: Some(800), stage: Some(0) };
    let kept = HashMap::from([(mouse().target, had)]);
    let saved = serde_json::to_value(&kept).unwrap();
    for (carried, saved) in [(Some(kept.clone()), None), (None, Some(saved))] {
        let (mut stages, mut active) = ([400, 1600], 1);
        let (before, plan) = plan_entry(&[reading(&stages, active)], &game_at_400_dpi(), carried, saved, |_| true);
        assert_eq!(before, kept);
        assert!(take(&mut stages, &mut active, &plan[0].1));
        let back = desktop_change(&before[&plan[0].0], &GameProfileSettings::default(), Some(&reading(&stages, active)));
        assert!(take(&mut stages, &mut active, &back));
        assert_eq!(stages, [800, 1600]);
    }
}

#[test]
fn a_chosen_desktop_dpi_goes_to_one_stage_too() {
    let settings = GameProfileSettings { desktop_dpi: Some(1200), ..Default::default() };
    let before = Before { rate_hz: Some(1000), dpi: Some(800), stage: Some(0) };
    let change = desktop_change(&before, &settings, Some(&reading(&[400, 1600], 1)));
    assert_eq!((change.dpi, change.stage), (Some(1200), Some(0)), "where the game's DPI is");
    let rate_only = Before { dpi: None, stage: None, ..before };
    let change = desktop_change(&rate_only, &settings, Some(&reading(&[800, 1600], 1)));
    assert_eq!((change.dpi, change.stage), (Some(1200), Some(1)), "the one last read, not whichever is active");
}

#[test]
fn a_stage_that_is_gone_is_not_owed_anything() {
    let had = Before { rate_hz: Some(1000), dpi: Some(1600), stage: Some(2) };
    for stages in [&[800, 1200][..], &[800, 1200, 0]] {
        let now = reading(stages, 0);
        let back = desktop_change(&had, &GameProfileSettings::default(), Some(&now));
        assert_eq!((back.polling_hz, back.dpi, back.stage), (Some(1000), None, None), "{stages:?}");
        let chosen = GameProfileSettings { desktop_dpi: Some(1000), ..Default::default() };
        let back = desktop_change(&had, &chosen, Some(&now));
        assert_eq!((back.dpi, back.stage), (Some(1000), Some(0)), "{stages:?}");

        // Else this game's DPI would stay: the mouse refuses the old stage.
        let saved = serde_json::to_value(HashMap::from([(now.target.clone(), had)])).unwrap();
        let (before, plan) = plan_entry(std::slice::from_ref(&now), &game_at_400_dpi(), None, Some(saved), |_| true);
        assert_eq!(before[&now.target], Before { rate_hz: Some(1000), dpi: Some(800), stage: Some(0) });
        assert_eq!(plan[0].1.stage, Some(0));
    }
}

#[test]
fn a_mouse_that_may_not_be_written_is_left_out_of_the_game() {
    let free = mouse();
    let held = MouseConfig { target: "logitech:c54d:1".into(), ..mouse() };
    let mice = [free.clone(), held.clone()];
    let writable = |target: &str| target == free.target;
    let rule = rules().remove(0);

    let (before, plan) = plan_entry(&mice, &rule, None, None, writable);
    assert_eq!(before.keys().collect::<Vec<_>>(), [&free.target], "nothing to put back on the other");
    assert_eq!(plan.iter().map(|(target, _)| target).collect::<Vec<_>>(), [&free.target]);

    // From before the game restarted itself, when both could be written.
    let had = Before { rate_hz: Some(500), dpi: Some(400), stage: None };
    let carried = HashMap::from([(free.target.clone(), had), (held.target.clone(), had)]);
    let (before, plan) = plan_entry(&mice, &rule, Some(carried.clone()), None, writable);
    assert_eq!(before, carried, "still what to go back to");
    assert_eq!(plan.len(), 1);
}

#[test]
fn a_game_that_changes_only_the_rate_leaves_the_dpi_to_the_user() {
    let settings = GameProfileSettings::default();
    let rate_only = rules().remove(0);
    let already_there = GameRule { dpi: Some(1600), ..rate_only.clone() };
    for rule in [&rate_only, &already_there] {
        let (before, _) = plan_entry(&[mouse()], rule, None, None, |_| true);
        assert_eq!(before[&mouse().target], Before { rate_hz: Some(1000), dpi: None, stage: None });
        // The user has moved to another stage in the game.
        let back = desktop_change(&before[&mouse().target], &settings, Some(&reading(&[800, 1200, 1600, 3200], 1)));
        assert_eq!((back.polling_hz, back.dpi, back.stage), (Some(1000), None, None));
    }
}

#[test]
fn an_entry_gets_its_dpi_from_the_first_game_that_changes_it() {
    let had = Before { rate_hz: Some(1000), dpi: None, stage: None };
    let target = mouse().target;
    let raised = MouseConfig { polling_hz: Some(4000), ..mouse() };
    let entry = |had, rule: &GameRule| {
        let carried = HashMap::from([(target.clone(), had)]);
        plan_entry(std::slice::from_ref(&raised), rule, Some(carried), None, |_| true).0[&target]
    };
    let with_dpi = Before { dpi: Some(1600), stage: Some(2), ..had };
    assert_eq!(entry(had, &game_at_400_dpi()), with_dpi);
    let earlier = Before { dpi: Some(800), stage: Some(0), ..had };
    assert_eq!(entry(earlier, &game_at_400_dpi()), earlier, "it holds one already");
    assert_eq!(entry(earlier, &rules()[0]), earlier, "also when this game asks for none");
}

/// The mouse still has the last game's settings, so those are not "before".
#[test]
fn a_refused_restore_is_still_owed_after_the_next_game() {
    let raised = MouseConfig { polling_hz: Some(4000), dpi: Some(800), ..mouse() };
    let owed = HashMap::from([(raised.target.clone(), Before { rate_hz: Some(1000), dpi: Some(1600), stage: Some(2) })]);
    let saved = serde_json::to_value(&owed).unwrap();
    let rule = rules().remove(0);
    for writable in [false, true] {
        let (before, _) = plan_entry(std::slice::from_ref(&raised), &rule, None, Some(saved.clone()), |_| writable);
        assert_eq!(before, owed, "writable: {writable}");
    }
    let (before, _) = plan_entry(&[], &rule, Some(HashMap::new()), Some(saved), |_| true);
    assert!(before.is_empty(), "a game that restarted itself brings its own");
}

#[test]
fn saved_restores_are_tried_again_only_when_the_settings_change() {
    let foreground = Signal::Foreground { pid: 7, exe: "x.exe".into(), path: String::new() };
    assert!(retries_restores(Some(&Signal::Settings), false));
    assert!(!retries_restores(Some(&Signal::Settings), true), "the end of the game does it");
    for signal in [None, Some(&foreground), Some(&Signal::Exited { pid: 7 })] {
        assert!(!retries_restores(signal, false));
    }
}

/// The session store of one test.
struct Store(std::sync::Mutex<HashMap<String, Before>>);

impl Owed for Store {
    fn owed(&self) -> HashMap<String, Before> {
        self.0.locked().clone()
    }

    fn set_owed(&self, before: &HashMap<String, Before>) {
        *self.0.locked() = before.clone();
    }
}

const OWED: Before = Before { rate_hz: Some(1000), dpi: Some(800), stage: Some(0) };

/// A restore for `mouse()` was refused.
fn owing() -> Store {
    Store(std::sync::Mutex::new(HashMap::from([(mouse().target, OWED)])))
}

fn no_game() -> std::sync::Mutex<bool> {
    std::sync::Mutex::new(false)
}

#[test]
fn a_restore_does_not_write_over_a_dpi_the_user_set_since() {
    let (store, in_game) = (owing(), no_game());
    restore_saved(&store, &in_game, |_, _| Err("read-only".into()));
    assert_eq!(store.owed()[&mouse().target], OWED);

    let dpi = MouseChange { dpi: Some(1600), stage: Some(2), ..Default::default() };
    assert!(user_change(&store, &in_game, &dpi, || Ok(mouse())).is_ok());

    let written = std::cell::RefCell::new(Vec::new());
    restore_saved(&store, &in_game, |target, change| {
        written.borrow_mut().push((target.to_string(), change.clone()));
        Ok(mouse())
    });
    let rate = MouseChange { polling_hz: Some(1000), ..Default::default() };
    assert_eq!(written.take(), [(mouse().target, rate)]);
    assert!(store.owed().is_empty());
}

#[test]
fn a_saved_restore_gives_up_what_the_user_sets() {
    let rate_only = Before { dpi: None, stage: None, ..OWED };
    let dpi_only = Before { rate_hz: None, ..OWED };
    let change = MouseChange::default();
    for (change, left) in [
        (MouseChange { dpi: Some(1600), ..change.clone() }, Some(rate_only)),
        (MouseChange { dpi: Some(1600), stage: Some(2), ..change.clone() }, Some(rate_only)),
        (MouseChange { stage: Some(2), ..change.clone() }, Some(rate_only)),
        (MouseChange { polling_hz: Some(500), ..change.clone() }, Some(dpi_only)),
        (MouseChange { dpi: Some(1600), polling_hz: Some(500), ..change.clone() }, None),
        (MouseChange { onboard: true, ..change.clone() }, None),
        (MouseChange { button: Some(Default::default()), ..change }, Some(OWED)),
    ] {
        let store = owing();
        user_change(&store, &no_game(), &change, || Ok(mouse())).unwrap();
        assert_eq!(store.owed().get(&mouse().target), left.as_ref(), "{change:?}");
        assert_eq!(store.owed().len(), usize::from(left.is_some()), "{change:?}");
    }
}

#[test]
fn a_saved_restore_keeps_what_the_user_did_not_set() {
    let change = MouseChange { dpi: Some(1600), polling_hz: Some(500), ..Default::default() };
    let onboard = MouseChange { onboard: true, ..Default::default() };
    let other = MouseConfig { target: "ajazz:4026".into(), ..mouse() };
    for change in [change, onboard] {
        let store = owing();
        assert!(user_change(&store, &no_game(), &change, || Err("refused".into())).is_err());
        assert_eq!(store.owed()[&mouse().target], OWED, "the change failed");
        user_change(&store, &no_game(), &change, || Ok(other.clone())).unwrap();
        assert_eq!(store.owed()[&mouse().target], OWED, "another mouse");
        user_change(&store, &std::sync::Mutex::new(true), &change, || Ok(mouse())).unwrap();
        assert_eq!(store.owed()[&mouse().target], OWED, "a game runs, and its end puts these back");
    }
}

#[test]
fn a_restore_that_is_running_does_not_bring_a_dropped_dpi_back() {
    let (store, in_game) = (owing(), no_game());
    let order = std::sync::Mutex::new(Vec::new());
    let (started, begun) = std::sync::mpsc::channel();
    std::thread::scope(|scope| {
        scope.spawn(|| {
            restore_saved(&store, &in_game, |_, _| {
                started.send(()).unwrap();
                std::thread::sleep(Duration::from_millis(100));
                order.locked().push("restore");
                Err("asleep".into())
            })
        });
        begun.recv().unwrap();
        let dpi = MouseChange { dpi: Some(1600), ..Default::default() };
        user_change(&store, &in_game, &dpi, || {
            order.locked().push("user");
            Ok(mouse())
        })
        .unwrap();
    });
    assert_eq!(*order.locked(), ["restore", "user"], "the user's value is the last one written");
    assert_eq!(store.owed()[&mouse().target], Before { dpi: None, stage: None, ..OWED });
}

/// Two mice at 1000 Hz, a game that wants 4000, and a quit that begins and puts
/// the mice back after the game has written the first one.
#[test]
fn a_quit_as_a_game_starts_leaves_no_mouse_at_the_games_rate() {
    let mice = [mouse(), MouseConfig { target: "ajazz:4026".into(), ..mouse() }];
    let (before, plan) = plan_entry(&mice, &rules()[0], None, None, |_| true);
    assert_eq!(plan.len(), 2);
    let store = Store(std::sync::Mutex::new(before));
    let (in_game, quitting) = (std::sync::Mutex::new(true), AtomicBool::new(false));
    let rates = std::cell::RefCell::new(HashMap::from(mice.each_ref().map(|mouse| (mouse.target.clone(), 1000))));
    let set = |target: &str, change: &MouseChange| {
        assert!(in_game.try_lock().is_err(), "a restore has to wait for this write");
        rates.borrow_mut().insert(target.to_string(), change.polling_hz.unwrap());
    };
    let first = plan[0].0.clone();
    let quit_before_second = plan.into_iter().enumerate().map(|(at, entry)| {
        if at == 1 {
            assert_eq!(rates.borrow()[&first], 4000, "the game has written the first mouse");
            quitting.store(true, Ordering::Release);
            restore_saved(&store, &in_game, |target, change| {
                set(target, change);
                Ok(mouse())
            });
            assert_eq!(rates.borrow()[&first], 1000, "and the quit has put it back");
        }
        entry
    });
    write_plan(quit_before_second, &in_game, &quitting, |target, change| {
        set(target, change);
        true
    });
    assert!(rates.borrow().values().all(|hz| *hz == 1000), "{rates:?}");
    assert!(store.owed().is_empty());
}

#[test]
fn a_run_of_settings_changes_is_taken_as_one_and_nothing_else_is_lost() {
    let name = |signal: &Signal| match signal {
        Signal::Foreground { pid, .. } => format!("foreground {pid}"),
        Signal::Exited { pid } => format!("exited {pid}"),
        Signal::Settings => "settings".to_string(),
    };
    let foreground = |pid| Signal::Foreground { pid, exe: "x.exe".into(), path: String::new() };
    for tick in [false, true] {
        let (tx, rx) = std::sync::mpsc::channel();
        let settings = || Signal::Settings;
        for signal in [
            settings(), settings(), settings(), foreground(1), Signal::Exited { pid: 1 }, settings(),
            foreground(2), foreground(3), settings(), settings(),
        ] {
            tx.send(signal).unwrap();
        }
        let mut held = None;
        let mut taken = Vec::new();
        while !matches!(taken.last().map(String::as_str), Some("exited 9")) {
            taken.push(name(&next_signal(&rx, &mut held, tick).unwrap().unwrap()));
            // One that comes while the last run is being handled.
            if taken.len() == 7 {
                tx.send(Signal::Exited { pid: 9 }).unwrap();
            }
        }
        let expected =
            ["settings", "foreground 1", "exited 1", "settings", "foreground 2", "foreground 3", "settings", "exited 9"];
        assert_eq!(taken, expected, "tick: {tick}");
        drop(tx);
        assert!(next_signal(&rx, &mut held, tick).is_err(), "the senders are gone");
    }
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
    let rate_only = Before { rate_hz: Some(1000), dpi: None, stage: None };
    assert_eq!(saved_before(Some(old)), HashMap::from([("logitech:c547:1".to_string(), rate_only)]));
    assert!(saved_before(None).is_empty());
    assert!(saved_before(Some(serde_json::json!("damaged"))).is_empty());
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
