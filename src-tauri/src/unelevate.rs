// Copyright (c) 2026 AxthrowA. All rights reserved.
//! Battery Hub never needs administrator rights, but it inherits them from
//! whatever starts it: an elevated terminal, or the updater relaunching an
//! elevated copy. Elevated, every update and every window stays elevated, and
//! other programs cannot reach it. So an elevated start hands over to a copy
//! running with the desktop shell's own rights, and exits.

/// Starts this program again, with the same arguments, under the user's
/// desktop shell token, when this process is elevated and the shell is not.
/// Returns true when the new copy has started and this one should exit.
#[cfg(windows)]
pub fn relaunch_as_user() -> bool {
    use windows::core::PWSTR;
    use windows::Win32::Foundation::{CloseHandle, HANDLE};
    use windows::Win32::Security::{
        DuplicateTokenEx, SecurityImpersonation, TokenPrimary, TOKEN_ADJUST_DEFAULT,
        TOKEN_ADJUST_SESSIONID, TOKEN_ASSIGN_PRIMARY, TOKEN_DUPLICATE, TOKEN_QUERY,
    };
    use windows::Win32::System::Threading::{
        CreateProcessWithTokenW, GetCurrentProcess, OpenProcess, OpenProcessToken,
        CREATE_UNICODE_ENVIRONMENT, LOGON_WITH_PROFILE,
        PROCESS_INFORMATION, PROCESS_QUERY_INFORMATION, STARTUPINFOW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{GetShellWindow, GetWindowThreadProcessId};

    // SAFETY: each handle is checked before use and closed once; the buffers
    // passed to Windows live until the calls return.
    unsafe {
        let mut own = HANDLE::default();
        if OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut own).is_err() {
            return false;
        }
        let own_elevated = is_elevated(own);
        let _ = CloseHandle(own);
        if !own_elevated {
            return false;
        }

        // No shell (a service, a remote command line): nothing to hand over to.
        let shell = GetShellWindow();
        if shell.is_invalid() {
            return false;
        }
        let mut shell_pid = 0u32;
        GetWindowThreadProcessId(shell, Some(&mut shell_pid));
        let Ok(shell_process) = OpenProcess(PROCESS_QUERY_INFORMATION, false, shell_pid) else {
            return false;
        };
        let mut shell_token = HANDLE::default();
        let opened = OpenProcessToken(shell_process, TOKEN_DUPLICATE | TOKEN_QUERY, &mut shell_token);
        let _ = CloseHandle(shell_process);
        if opened.is_err() {
            return false;
        }
        // UAC off: the shell is elevated too, and a relaunch would loop.
        if is_elevated(shell_token) {
            let _ = CloseHandle(shell_token);
            return false;
        }

        let mut primary = HANDLE::default();
        let duplicated = DuplicateTokenEx(
            shell_token,
            TOKEN_QUERY | TOKEN_DUPLICATE | TOKEN_ASSIGN_PRIMARY | TOKEN_ADJUST_DEFAULT | TOKEN_ADJUST_SESSIONID,
            None,
            SecurityImpersonation,
            TokenPrimary,
            &mut primary,
        );
        let _ = CloseHandle(shell_token);
        if duplicated.is_err() {
            return false;
        }

        let mut command: Vec<u16> = command_line().encode_utf16().chain(Some(0)).collect();
        let startup = STARTUPINFOW {
            cb: u32::try_from(std::mem::size_of::<STARTUPINFOW>()).unwrap_or(0),
            ..Default::default()
        };
        let mut process = PROCESS_INFORMATION::default();
        let started = CreateProcessWithTokenW(
            primary,
            LOGON_WITH_PROFILE,
            None,
            Some(PWSTR(command.as_mut_ptr())),
            CREATE_UNICODE_ENVIRONMENT,
            None,
            None,
            &startup,
            &mut process,
        );
        let _ = CloseHandle(primary);
        if started.is_err() {
            return false;
        }
        let _ = CloseHandle(process.hProcess);
        let _ = CloseHandle(process.hThread);
        true
    }
}

#[cfg(not(windows))]
pub fn relaunch_as_user() -> bool {
    false
}

#[cfg(windows)]
unsafe fn is_elevated(token: windows::Win32::Foundation::HANDLE) -> bool {
    use windows::Win32::Security::{GetTokenInformation, TokenElevation, TOKEN_ELEVATION};
    let mut elevation = TOKEN_ELEVATION::default();
    let mut written = 0u32;
    let size = u32::try_from(std::mem::size_of::<TOKEN_ELEVATION>()).unwrap_or(0);
    // SAFETY: the buffer is a TOKEN_ELEVATION of the size given.
    let ok = unsafe {
        GetTokenInformation(
            token,
            TokenElevation,
            Some(std::ptr::from_mut(&mut elevation).cast()),
            size,
            &mut written,
        )
    };
    ok.is_ok() && elevation.TokenIsElevated != 0
}

/// This program and its arguments, quoted for CreateProcess.
#[cfg(windows)]
fn command_line() -> String {
    let exe = std::env::current_exe().map(|path| path.display().to_string()).unwrap_or_default();
    std::iter::once(exe)
        .chain(std::env::args().skip(1))
        .map(|arg| quote(&arg))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Quotes one argument the way CommandLineToArgvW reads it back.
#[cfg(windows)]
fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '"']) {
        return arg.to_owned();
    }
    let mut out = String::from('"');
    let mut slashes = 0;
    for c in arg.chars() {
        match c {
            '\\' => slashes += 1,
            '"' => {
                out.push_str(&"\\".repeat(slashes * 2 + 1));
                out.push('"');
                slashes = 0;
            }
            _ => {
                out.push_str(&"\\".repeat(slashes));
                out.push(c);
                slashes = 0;
            }
        }
    }
    out.push_str(&"\\".repeat(slashes * 2));
    out.push('"');
    out
}

#[cfg(all(test, windows))]
mod tests {
    use super::quote;

    #[test]
    fn arguments_are_quoted_as_windows_reads_them() {
        assert_eq!(quote("--minimized"), "--minimized");
        assert_eq!(quote(r"C:\Program Files\Battery Hub\battery-hub.exe"), r#""C:\Program Files\Battery Hub\battery-hub.exe""#);
        assert_eq!(quote(r#"say "hi""#), r#""say \"hi\"""#);
        assert_eq!(quote(r"ends in \"), r#""ends in \\""#);
        assert_eq!(quote(""), r#""""#);
    }
}
