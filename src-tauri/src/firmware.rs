// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Firmware updates go through the vendor's own app: Battery Hub never writes
//! firmware. G HUB reports and starts updates through its local API
//! (`devices::ghub`), after the user's yes in a Windows dialog; for the other
//! brands the vendor app is opened.

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::Arc;

use serde::Serialize;
use tauri::{AppHandle, Manager};
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::WindowsAndMessaging::{
    MessageBoxW, PeekMessageW, PostThreadMessageW, IDOK, MB_DEFBUTTON2, MB_ICONWARNING, MB_OKCANCEL,
    MB_SETFOREGROUND, MESSAGEBOX_RESULT, MSG, PM_NOREMOVE, WM_QUIT, WM_USER,
};

use crate::devices::ghub::{self, Firmware};
use crate::i18n::Lang;
use crate::{LockExt, Shared};

/// Each brand's app, under `%ProgramFiles%`, and the name shown for it.
const VENDOR_APPS: [(&str, &str, &str); 4] = [
    ("logitech", r"LGHUB\lghub.exe", "Logitech G HUB"),
    ("razer", r"Razer\RazerAppEngine\RazerAppEngine.exe", "Razer Synapse"),
    ("steelseries", r"SteelSeries\GG\SteelSeriesGGClient.exe", "SteelSeries GG"),
    ("corsair", r"Corsair\Corsair iCUE5 Software\iCUE.exe", "Corsair iCUE"),
];

/// The installed app for this brand: its path and name.
fn vendor_app(brand: &str) -> Option<(PathBuf, &'static str)> {
    let brand = brand.to_ascii_lowercase();
    let root = std::env::var_os("ProgramFiles").map(PathBuf::from)?;
    VENDOR_APPS
        .iter()
        .find(|(key, _, _)| brand.contains(key))
        .map(|(_, exe, name)| (root.join(exe), *name))
        .filter(|(path, _)| path.is_file())
}

/// Whether this brand's app is installed; looked up once per run.
pub(crate) fn has_vendor_app(brand: &str) -> bool {
    static INSTALLED: std::sync::OnceLock<Vec<&'static str>> = std::sync::OnceLock::new();
    let brand = brand.to_ascii_lowercase();
    INSTALLED
        .get_or_init(|| VENDOR_APPS.iter().map(|(key, _, _)| *key).filter(|key| vendor_app(key).is_some()).collect())
        .iter()
        .any(|key| brand.contains(key))
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FirmwareInfo {
    /// The vendor app installed for this brand, if any.
    pub vendor_app: Option<&'static str>,
    /// G HUB's view, for Logitech devices while G HUB runs.
    pub ghub: Option<Firmware>,
}

#[tauri::command(async)]
pub fn firmware_status(brand: String, product_id: u16, name: String, check: bool) -> FirmwareInfo {
    let app = vendor_app(&brand);
    let ghub = (brand.eq_ignore_ascii_case("logitech") && app.is_some())
        .then(|| ghub::firmware(product_id, &name, check))
        .flatten();
    FirmwareInfo { vendor_app: app.map(|(_, name)| name), ghub }
}

/// On a thread for blocking work: the question may stay open for minutes.
#[tauri::command(async)]
pub async fn start_firmware_update(app: AppHandle, product_id: u16, name: String) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let shared = app.state::<Arc<Shared>>();
        let confirm = |device: &str, current: &str, new: &str| {
            let text = Lang::of(&shared.locale.locked()).firmware_question(device, current, new);
            ask(&app, text) && !shared.shutting_down.load(Ordering::Acquire)
        };
        start_confirmed(&ASKING, || ghub::ready_update(product_id, &name), confirm, ghub::start_update)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// What the page gets when the user said no; it shows nothing for it.
const CANCELLED: &str = "cancelled";
/// Characters of a name or version in the question.
const LONGEST: usize = 60;
/// Set from the look at G HUB before the question until the start is over.
static ASKING: AtomicBool = AtomicBool::new(false);
/// The thread showing the question; 0 without one, or once it is withdrawn.
static QUESTION: AtomicU32 = AtomicU32::new(0);

/// Clears the flag it was made for.
struct Asking<'a>(&'a AtomicBool);

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::Release);
    }
}

/// `start` the update `look` finds once `confirm` said yes to its device name,
/// installed version and new version. All three are G HUB's own words, and G HUB
/// is asked again after the yes: it counts only for the update that was shown.
fn start_confirmed(
    asking: &AtomicBool,
    look: impl Fn() -> Result<Firmware, String>,
    confirm: impl FnOnce(&str, &str, &str) -> bool,
    start: impl FnOnce(&Firmware) -> Result<(), String>,
) -> Result<(), String> {
    if asking.swap(true, Ordering::AcqRel) {
        return Err("a firmware update is already being started".into());
    }
    let _asking = Asking(asking);
    let shown = look()?;
    let device = plain(&shown.name).ok_or("G HUB does not name the device")?;
    let new = shown.available.as_deref().and_then(plain).ok_or("G HUB does not name the new version")?;
    let current = shown.current.as_deref().and_then(plain).unwrap_or_else(|| "—".into());
    if !confirm(&device, &current, &new) {
        return Err(CANCELLED.into());
    }
    let now = look()?;
    if !now.same_update(&shown) {
        return Err("G HUB now has another update than the one shown; check again".into());
    }
    start(&now)
}

/// One line without control characters or marks that change the reading
/// direction, cut to `LONGEST`. None when nothing is left.
fn plain(text: &str) -> Option<String> {
    let shown = |c: &char| {
        c.is_whitespace()
            || !(c.is_control()
                || matches!(c, '\u{61c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2069}' | '\u{feff}'))
    };
    let kept: String = text.chars().filter(shown).collect();
    let line = kept.split_whitespace().collect::<Vec<_>>().join(" ");
    if line.chars().count() > LONGEST {
        return Some(line.chars().take(LONGEST - 1).chain(['…']).collect());
    }
    (!line.is_empty()).then_some(line)
}

/// Ask in a Windows dialog, Cancel being the default, and wait for the answer.
fn ask(app: &AppHandle, text: String) -> bool {
    // In front of the main window, and over it: Windows takes no input for it
    // meanwhile. Without one to see, the dialog comes to the front by itself.
    let owner = app
        .get_webview_window("main")
        .filter(|window| window.is_visible().unwrap_or(false) && !window.is_minimized().unwrap_or(true))
        .and_then(|window| window.hwnd().ok())
        .map(|hwnd| hwnd.0 as isize);
    // A thread of its own, never the UI thread: the dialog runs the message
    // loop there, and the WM_QUIT that ends it must not reach later work.
    let dialog = std::thread::spawn(move || {
        let style = MB_OKCANCEL | MB_ICONWARNING | MB_DEFBUTTON2;
        let style = if owner.is_some() { style } else { style | MB_SETFOREGROUND };
        // SAFETY: `message` is a valid out-pointer and both strings live
        // through the call; a window that is gone by now makes it fail.
        unsafe {
            // Gives this thread its message queue, for `withdraw_question`.
            let mut message = MSG::default();
            let _ = PeekMessageW(&mut message, None, WM_USER, WM_USER, PM_NOREMOVE);
            QUESTION.store(GetCurrentThreadId(), Ordering::Release);
            let owner = owner.map(|raw| HWND(raw as *mut _));
            let answer = MessageBoxW(owner, &HSTRING::from(text), w!("Battery Hub"), style);
            let error = windows::core::Error::from_win32();
            let still_asked = QUESTION.swap(0, Ordering::AcqRel) != 0;
            if not_shown(answer, still_asked) {
                crate::devices::diagnostics::emit_line(&format!("[firmware] the question could not be shown: {error}"));
            }
            accepted(answer, still_asked)
        }
    });
    dialog.join().unwrap_or(false)
}

/// Only OK, and only while the question had not been withdrawn.
fn accepted(answer: MESSAGEBOX_RESULT, still_asked: bool) -> bool {
    answer == IDOK && still_asked
}

/// Windows could not show the question: no button, and nobody took it back.
fn not_shown(answer: MESSAGEBOX_RESULT, still_asked: bool) -> bool {
    answer.0 == 0 && still_asked
}

/// Take back an open question: the main window closes or the app quits. Windows
/// does not close a dialog of another thread with its owner. Never waits.
pub(crate) fn withdraw_question() {
    let thread = QUESTION.swap(0, Ordering::AcqRel);
    if thread != 0 {
        // SAFETY: no preconditions; it fails for a thread that has ended.
        let _ = unsafe { PostThreadMessageW(thread, WM_QUIT, WPARAM(0), LPARAM(0)) };
    }
}

#[tauri::command(async)]
pub fn open_vendor_app(brand: String) -> Result<(), String> {
    let (path, _) = vendor_app(&brand).ok_or("no vendor app installed")?;
    std::process::Command::new(path).spawn().map(|_| ()).map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use windows::Win32::UI::WindowsAndMessaging::IDCANCEL;

    use super::*;

    fn update() -> Firmware {
        Firmware {
            entity_id: "dev1".into(),
            name: "PRO X2".into(),
            current: Some("42.1.14".into()),
            available: Some("42.2.3".into()),
            state: "STATE_READY".into(),
            receiver_entity_id: Some("rev0".into()),
            ..Default::default()
        }
    }

    /// `start_confirmed` with a flag of its own and G HUB's answers in order;
    /// gives the result, the questions asked and whether the start was reached.
    fn run(answers: Vec<Result<Firmware, String>>, yes: bool) -> (Result<(), String>, Vec<[String; 3]>, bool) {
        let answers = RefCell::new(answers.into_iter());
        let (mut asked, started) = (Vec::new(), Cell::new(false));
        let result = start_confirmed(
            &AtomicBool::new(false),
            || answers.borrow_mut().next().expect("one look before the question and one after"),
            |device, current, new| {
                asked.push([device.into(), current.into(), new.into()]);
                yes
            },
            |_| {
                started.set(true);
                Ok(())
            },
        );
        (result, asked, started.get())
    }

    #[test]
    fn a_refused_dialog_sends_nothing() {
        let (result, asked, started) = run(vec![Ok(update())], false);
        assert_eq!(result, Err("cancelled".into()));
        assert_eq!(asked, [["PRO X2", "42.1.14", "42.2.3"]], "the words are G HUB's own");
        assert!(!started);
    }

    #[test]
    fn a_yes_starts_the_update_that_was_shown() {
        let (result, asked, started) = run(vec![Ok(update()), Ok(update())], true);
        assert_eq!((result, asked.len(), started), (Ok(()), 1, true));
    }

    #[test]
    fn nothing_is_asked_without_an_update_to_name() {
        let (result, asked, started) = run(vec![Err("no update is ready (STATE_NONE)".into())], true);
        assert_eq!((result, asked.len(), started), (Err("no update is ready (STATE_NONE)".into()), 0, false));

        for nameless in [
            Firmware { name: "\u{202e}\n".into(), ..update() },
            Firmware { available: None, ..update() },
        ] {
            let (result, asked, started) = run(vec![Ok(nameless)], true);
            assert!(result.is_err() && asked.is_empty() && !started);
        }
    }

    #[test]
    fn a_yes_does_not_count_for_another_update() {
        let (result, asked, started) = run(vec![Ok(update()), Err("G HUB is not running".into())], true);
        assert_eq!((result, asked.len(), started), (Err("G HUB is not running".into()), 1, false));

        for other in [
            Firmware { entity_id: "dev2".into(), ..update() },
            Firmware { name: "G502".into(), ..update() },
            Firmware { current: None, ..update() },
            Firmware { available: Some("42.2.4".into()), ..update() },
            Firmware { receiver_entity_id: None, ..update() },
        ] {
            let shown = format!("{other:?}");
            let (result, asked, started) = run(vec![Ok(update()), Ok(other)], true);
            assert!(result.is_err() && asked.len() == 1 && !started, "{shown}");
        }
    }

    #[test]
    fn a_second_start_asks_nothing_while_a_question_is_open() {
        let asking = AtomicBool::new(false);
        let look = || Ok(update());
        let first = start_confirmed(
            &asking,
            look,
            |_, _, _| {
                let second = start_confirmed(&asking, look, |_, _, _| panic!("a second question"), |_| panic!("a start"));
                assert!(second.is_err_and(|why| why != "cancelled"));
                false
            },
            |_| Ok(()),
        );
        assert_eq!(first, Err("cancelled".into()));
        assert_eq!(start_confirmed(&asking, look, |_, _, _| true, |_| Ok(())), Ok(()), "the question is over");
    }

    #[test]
    fn the_question_shows_plain_short_text() {
        let odd = Firmware {
            name: format!("PRO\u{202e}\u{0} X2\r\n\u{2066}{}", "x".repeat(200)),
            current: None,
            available: Some("42.\u{200f}2".into()),
            ..update()
        };
        let (_, asked, _) = run(vec![Ok(odd)], false);
        let [device, current, new] = &asked[0];
        assert!(device.starts_with("PRO X2 xxx") && device.ends_with('…'), "{device}");
        assert_eq!(device.chars().count(), LONGEST);
        assert_eq!((current.as_str(), new.as_str()), ("—", "42.2"));
    }

    #[test]
    fn a_question_that_ends_by_itself_was_not_shown() {
        let none = MESSAGEBOX_RESULT(0);
        assert!(not_shown(none, true));
        assert!(!not_shown(none, false), "withdrawn");
        assert!(!not_shown(IDOK, true) && !not_shown(IDCANCEL, true));
    }

    #[test]
    fn only_ok_to_a_question_still_asked_counts() {
        assert!(accepted(IDOK, true));
        assert!(!accepted(IDOK, false), "the window closed or the app is quitting");
        assert!(!accepted(IDCANCEL, true) && !accepted(MESSAGEBOX_RESULT(0), true));
    }

    #[test]
    fn every_brand_has_one_app() {
        for (key, _, _) in VENDOR_APPS {
            assert_eq!(VENDOR_APPS.iter().filter(|(other, _, _)| key.contains(other)).count(), 1, "{key}");
        }
    }
}
