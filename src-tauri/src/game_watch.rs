// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Which program is in front, from the system's own event rather than a
//! scan: the thread sleeps in `GetMessage` until focus moves. A game is only
//! asked its image name, and only with the rights Task Manager uses
//! (`PROCESS_QUERY_LIMITED_INFORMATION`, `SYNCHRONIZE`) — no memory access,
//! nothing an anti-cheat has reason to mind.

use std::cell::RefCell;
use std::sync::mpsc::Sender;
use std::time::Duration;

use windows::core::PWSTR;
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, WAIT_OBJECT_0};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, WaitForSingleObject, INFINITE, PROCESS_NAME_WIN32,
    PROCESS_QUERY_LIMITED_INFORMATION, PROCESS_SYNCHRONIZE,
};
use windows::Win32::UI::Accessibility::{SetWinEventHook, UnhookWinEvent, HWINEVENTHOOK};
use windows::Win32::UI::WindowsAndMessaging::{
    DispatchMessageW, GetForegroundWindow, GetMessageW, GetWindowThreadProcessId, EVENT_SYSTEM_FOREGROUND, MSG, OBJID_WINDOW,
    WINEVENT_OUTOFCONTEXT, WINEVENT_SKIPOWNPROCESS,
};

use crate::game_profile::Signal;

/// When a protected game refuses even a wait handle, whether it is still
/// running is checked this often instead — for that game's life only.
const FALLBACK_CHECK: Duration = Duration::from_secs(15);

thread_local! {
    static SINK: RefCell<Option<Sender<Signal>>> = const { RefCell::new(None) };
}

pub(crate) fn spawn(sink: Sender<Signal>) {
    // SAFETY: the hook is set, pumped and removed on this one thread; `on_foreground` is an extern "system" fn of the expected signature.
    let started = std::thread::Builder::new().name("game-watch".into()).spawn(move || unsafe {
        SINK.with(|cell| *cell.borrow_mut() = Some(sink));
        let hook = SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS,
        );
        if hook.is_invalid() {
            crate::devices::diagnostics::emit_line("[game] foreground hook unavailable");
            return;
        }
        // The hook only tells of changes: a game may be in front already.
        on_foreground(hook, EVENT_SYSTEM_FOREGROUND, GetForegroundWindow(), OBJID_WINDOW.0, 0, 0, 0);
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        let _ = UnhookWinEvent(hook);
    });
    if let Err(err) = started {
        crate::devices::diagnostics::emit_line(&format!("[game] watcher not started: {err}"));
    }
}

unsafe extern "system" fn on_foreground(
    _hook: HWINEVENTHOOK,
    _event: u32,
    hwnd: HWND,
    object: i32,
    _child: i32,
    _thread: u32,
    _time: u32,
) {
    if object != OBJID_WINDOW.0 || hwnd.is_invalid() {
        return;
    }
    let mut pid = 0;
    GetWindowThreadProcessId(hwnd, Some(&mut pid));
    if pid == 0 || pid == std::process::id() {
        return;
    }
    // No path for a guarded game: it can still match a listed rule by name,
    // only not be told a game by its folder.
    let path = image_path(pid).unwrap_or_default();
    let exe = if path.is_empty() {
        let Some(name) = listed_name(pid) else { return };
        name
    } else {
        file_name(&path).to_string()
    };
    SINK.with(|sink| {
        if let Some(sink) = &*sink.borrow() {
            let _ = sink.send(Signal::Foreground { pid, exe, path });
        }
    });
}

fn file_name(path: &str) -> &str {
    path.rsplit('\\').next().unwrap_or(path)
}

/// The executable's file name, e.g. `TslGame.exe`. A game guarded by
/// anti-cheat (PUBG under BattlEye) refuses even the limited query, so its
/// name is then taken from the system's process list, which needs no access
/// to the process at all.
pub(crate) fn image_name(pid: u32) -> Option<String> {
    image_path(pid)
        .map(|path| file_name(&path).to_string())
        .or_else(|| listed_name(pid))
}

/// The name the process list gives `pid`.
fn listed_name(pid: u32) -> Option<String> {
    use windows::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
    };
    // SAFETY: the snapshot handle is checked and closed once; `entry.dwSize` is set as the API requires; `szExeFile` is read only up to its NUL.
    unsafe {
        let snapshot = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0).ok()?;
        let mut entry = PROCESSENTRY32W { dwSize: std::mem::size_of::<PROCESSENTRY32W>() as u32, ..Default::default() };
        let mut found = None;
        let mut more = Process32FirstW(snapshot, &mut entry).is_ok();
        while more {
            if entry.th32ProcessID == pid {
                let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(entry.szExeFile.len());
                found = Some(String::from_utf16_lossy(&entry.szExeFile[..len]));
                break;
            }
            more = Process32NextW(snapshot, &mut entry).is_ok();
        }
        let _ = CloseHandle(snapshot);
        found
    }
}

/// The executable's full path.
pub(crate) fn image_path(pid: u32) -> Option<String> {
    // SAFETY: `buf` and `len` describe the same stack buffer; the process handle is closed once.
    unsafe {
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = [0u16; 1024];
        let mut len = buf.len() as u32;
        let named = QueryFullProcessImageNameW(process, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len);
        let _ = CloseHandle(process);
        named.ok()?;
        Some(String::from_utf16_lossy(&buf[..len as usize]))
    }
}

/// Tell the worker when `pid` ends: one thread asleep on the process handle,
/// or, if that is refused, a slow check for that game's life only.
pub(crate) fn watch_exit(pid: u32, sink: Sender<Signal>) {
    // A game that hands over and back, or restarts, is entered again; one
    // waiting thread per process is enough.
    if !watched().lock().unwrap_or_else(|e| e.into_inner()).insert(pid) {
        return;
    }
    // SAFETY: no pointer arguments.
    let waitable = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, pid) }.ok();
    // A HANDLE is not Send; the raw value crosses to the thread instead.
    let raw = waitable.map(|handle| handle.0 as isize);
    let _ = std::thread::Builder::new().name("game-exit".into()).spawn(move || {
        match raw {
            // SAFETY: `raw` is the handle OpenProcess returned for this thread alone; it is waited on and closed once.
            Some(raw) => unsafe {
                let handle = HANDLE(raw as _);
                let ended = WaitForSingleObject(handle, INFINITE) == WAIT_OBJECT_0;
                let _ = CloseHandle(handle);
                if !ended {
                    return;
                }
            },
            None => {
                crate::devices::diagnostics::emit_line(&format!("[game] {pid} refused a wait handle; checking slowly"));
                // Same name, so a reused process id does not keep it alive.
                let name = image_name(pid);
                while name.is_some() && image_name(pid) == name {
                    std::thread::sleep(FALLBACK_CHECK);
                }
            }
        }
        watched().lock().unwrap_or_else(|e| e.into_inner()).remove(&pid);
        let _ = sink.send(Signal::Exited { pid });
    });
}

/// Processes a thread is already waiting on.
fn watched() -> &'static std::sync::Mutex<std::collections::HashSet<u32>> {
    static WATCHED: std::sync::OnceLock<std::sync::Mutex<std::collections::HashSet<u32>>> = std::sync::OnceLock::new();
    WATCHED.get_or_init(Default::default)
}

#[cfg(test)]
mod tests {
    /// `BH_PID=<pid> cargo test listed_name_live -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn listed_name_live() {
        let pid: u32 = std::env::var("BH_PID").ok().and_then(|p| p.parse().ok()).unwrap_or(0);
        println!("path={:?} listed={:?} name={:?}", super::image_path(pid), super::listed_name(pid), super::image_name(pid));
    }
}
