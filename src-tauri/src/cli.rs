// Copyright (c) 2026 AxthrowA. All rights reserved.
//! `battery-hub.exe --json`: read every device once, print the local API's
//! JSON (see `api::public_state`) and exit, without starting the tray.
//!
//! The executable is built for the GUI subsystem, so a console that starts
//! it does not hand it one. When stdout goes nowhere it attaches to the
//! parent's console; when stdout is a pipe or a file (`> state.json`) that
//! is used as it is.

use std::io::Write;

use crate::api::public_state;
use crate::devices;

/// Point stdout at the parent console when there is no stdout to write to.
#[cfg(windows)]
fn attach_parent_console() {
    use windows::core::w;
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_ATTRIBUTE_NORMAL, FILE_SHARE_WRITE, OPEN_EXISTING,
    };
    use windows::Win32::System::Console::{
        AttachConsole, GetStdHandle, SetStdHandle, ATTACH_PARENT_PROCESS, STD_OUTPUT_HANDLE,
    };
    // SAFETY: no pointer arguments.
    let has_stdout = unsafe { GetStdHandle(STD_OUTPUT_HANDLE) }.is_ok_and(|handle| !handle.is_invalid() && !handle.0.is_null());
    if has_stdout {
        return;
    }
    // SAFETY: no pointer arguments.
    if unsafe { AttachConsole(ATTACH_PARENT_PROCESS) }.is_err() {
        return;
    }
    // SAFETY: the file name is a static NUL-terminated wide string; no other pointers.
    if let Ok(console) = unsafe {
        CreateFileW(w!("CONOUT$"), GENERIC_WRITE.0, FILE_SHARE_WRITE, None, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, None)
    } {
        // SAFETY: `console` is the handle CreateFileW just opened.
        let _ = unsafe { SetStdHandle(STD_OUTPUT_HANDLE, console) };
    }
}

#[cfg(not(windows))]
fn attach_parent_console() {}

/// Read, print, and return the process exit code.
pub(crate) fn print_json() -> i32 {
    attach_parent_console();
    let mut snapshot = devices::read_all_with_partial(false, |_| {});
    devices::keep_known_names(&mut snapshot);
    // No settings are loaded here, so the card is named in English.
    crate::poll::name_system_battery_in(crate::i18n::Lang::En, &mut snapshot);
    let state = public_state(&snapshot);
    let text = match serde_json::to_string_pretty(&state) {
        Ok(text) => text,
        Err(err) => {
            eprintln!("{err}");
            return 1;
        }
    };
    let mut out = std::io::stdout().lock();
    // A console prompt that printed before us left the cursor mid-line.
    if writeln!(out, "\n{text}").and_then(|()| out.flush()).is_err() {
        return 1;
    }
    0
}
