// Copyright (c) 2026 AxthrowA. All rights reserved.
//! What Battery Hub loads or starts that is not its own: a vendor's library
//! only with that vendor's signature, and Explorer only from the Windows folder.

use std::ffi::OsString;
use std::fs::{File, OpenOptions};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::process::Command;

use windows::core::{Error, HRESULT, HSTRING, PCWSTR};
use windows::Win32::Foundation::{HANDLE, HMODULE, HWND, INVALID_HANDLE_VALUE};
use windows::Win32::Security::Cryptography::{CertGetNameStringW, CERT_NAME_SIMPLE_DISPLAY_TYPE};
use windows::Win32::Security::WinTrust::{
    WTHelperGetProvCertFromChain, WTHelperGetProvSignerFromChain, WTHelperProvDataFromStateData,
    WinVerifyTrust, WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0,
    WINTRUST_FILE_INFO, WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOCATION_CHECK_NONE,
    WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE, WTD_STATEACTION_VERIFY, WTD_UI_NONE,
};
use windows::Win32::Storage::FileSystem::{GetFinalPathNameByHandleW, FILE_NAME_NORMALIZED, FILE_SHARE_READ};
use windows::Win32::System::LibraryLoader::{LoadLibraryExW, LOAD_LIBRARY_SEARCH_SYSTEM32};

/// A file whose signature was checked. While this lives, nobody can write,
/// rename or delete the file, nor rename the folders it is in.
#[derive(Debug)]
pub(crate) struct Signed(File);

/// Checks that the file carries a valid signature of its own and that the
/// signer's name contains `signer`. Works offline: nothing is fetched and
/// revocation is not checked.
pub(crate) fn signed_by(path: &Path, signer: &str) -> Result<Signed, String> {
    let file = OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ.0)
        .open(path)
        .map_err(|err| err.to_string())?;
    let name = verified_signer(&file, path)?;
    if !name.to_lowercase().contains(&signer.to_lowercase()) {
        return Err(format!("signed by {name}"));
    }
    Ok(Signed(file))
}

/// The name on the certificate of the signature Windows accepted.
fn verified_signer(file: &File, path: &Path) -> Result<String, String> {
    let path = HSTRING::from(path.as_os_str());
    let mut info = WINTRUST_FILE_INFO {
        cbStruct: std::mem::size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: PCWSTR(path.as_ptr()),
        hFile: HANDLE(file.as_raw_handle()),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut data = WINTRUST_DATA {
        cbStruct: std::mem::size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut info },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL | WTD_REVOCATION_CHECK_NONE,
        ..Default::default()
    };
    let mut action = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // No window to show anything in.
    let window = HWND(INVALID_HANDLE_VALUE.0);
    // SAFETY: `data` points to `info`, which points to `path` and the open
    // `file`; all four outlive both calls. The state the first call opens is
    // read before the second call closes it, whatever the first one returned.
    unsafe {
        let status = WinVerifyTrust(window, &mut action, (&raw mut data).cast());
        let name = if status == 0 {
            signer_name(data.hWVTStateData).ok_or_else(|| "the signer has no name".to_string())
        } else {
            Err(Error::from_hresult(HRESULT(status)).to_string())
        };
        data.dwStateAction = WTD_STATEACTION_CLOSE;
        WinVerifyTrust(window, &mut action, (&raw mut data).cast());
        name
    }
}

/// # Safety
/// `state` must be the open state of a `WinVerifyTrust` call that succeeded.
unsafe fn signer_name(state: HANDLE) -> Option<String> {
    let mut name = [0u16; 256];
    // SAFETY: the pointers belong to the open state, and each is checked
    // before it is used; the name is copied into our own buffer.
    let len = unsafe {
        let provider = WTHelperProvDataFromStateData(state);
        if provider.is_null() {
            return None;
        }
        let signer = WTHelperGetProvSignerFromChain(provider, 0, false, 0);
        if signer.is_null() {
            return None;
        }
        // The first certificate of the chain is the signer's own.
        let leaf = WTHelperGetProvCertFromChain(signer, 0).as_ref()?.pCert;
        if leaf.is_null() {
            return None;
        }
        CertGetNameStringW(leaf, CERT_NAME_SIMPLE_DISPLAY_TYPE, 0, None, Some(&mut name))
    };
    // The length counts the final NUL; 1 is an empty name.
    let name = name.get(..(len as usize).checked_sub(1)?)?;
    (!name.is_empty()).then(|| String::from_utf16_lossy(name))
}

impl Signed {
    /// Loads the checked file as a library. The libraries it needs come from
    /// System32 only: its own folder is not checked.
    pub(crate) fn load(self) -> Result<HMODULE, String> {
        // The path of the open file itself, with every link resolved, so a
        // link in the path it was opened by no longer matters.
        let mut path = vec![0u16; 32_768];
        // SAFETY: the handle is open and the buffer is passed with its length.
        let len = unsafe { GetFinalPathNameByHandleW(HANDLE(self.0.as_raw_handle()), &mut path, FILE_NAME_NORMALIZED) };
        if len == 0 {
            return Err(Error::from_win32().to_string());
        }
        if len as usize >= path.len() {
            return Err("the path is too long".into());
        }
        // SAFETY: `path` is NUL-terminated, as its length was just checked.
        // `self` keeps the checked file open until the call has returned.
        unsafe { LoadLibraryExW(PCWSTR(path.as_ptr()), None, LOAD_LIBRARY_SEARCH_SYSTEM32) }
            .map_err(|err| err.to_string())
    }
}

/// Windows' own Explorer, by its full path.
pub(crate) fn explorer() -> Command {
    Command::new(explorer_path(std::env::var_os("SystemRoot")))
}

fn explorer_path(system_root: Option<OsString>) -> PathBuf {
    system_root
        .map(PathBuf::from)
        .filter(|root| root.is_absolute())
        .unwrap_or_else(|| PathBuf::from(r"C:\Windows"))
        .join("explorer.exe")
}

#[cfg(test)]
mod tests {
    use super::*;

    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::GetModuleFileNameW;

    fn system32(name: &str) -> PathBuf {
        explorer_path(std::env::var_os("SystemRoot")).with_file_name("System32").join(name)
    }

    /// An empty folder of the test's own.
    fn temp_root(name: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("battery-hub-trust-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        root
    }

    /// Whether the PE file carries a signature itself (its certificate table
    /// is not empty); most Windows files are only listed in a catalog.
    fn has_embedded_signature(path: &Path) -> bool {
        let bytes = std::fs::read(path).unwrap();
        let u32_at = |at: usize| u32::from_le_bytes(bytes[at..at + 4].try_into().unwrap());
        let optional_header = u32_at(0x3C) as usize + 24;
        // PE32+: the data directories start 112 bytes in; the table is the fifth.
        u32_at(optional_header + 112 + 4 * 8 + 4) != 0
    }

    /// Small, harmless Windows DLLs of which a copy can be checked and loaded.
    fn signed_dll() -> Option<PathBuf> {
        let found = ["version.dll", "psapi.dll"].map(system32).into_iter().find(|path| has_embedded_signature(path));
        if found.is_none() {
            println!("skipped: no small DLL of this Windows carries its own signature");
        }
        found
    }

    #[test]
    fn an_unsigned_file_is_refused() {
        let root = temp_root("unsigned");
        let path = root.join("library.dll");
        std::fs::write(&path, b"not a library").unwrap();
        assert!(signed_by(&path, "Corsair").is_err());
        assert!(signed_by(&root.join("missing.dll"), "Corsair").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_windows_file_is_not_corsair() {
        let mut checked = 0;
        for path in ["kernel32.dll", "ntdll.dll", "version.dll", "psapi.dll", "cmd.exe"].map(system32) {
            assert!(signed_by(&path, "Corsair").is_err(), "{}", path.display());
            // A signature in a Windows catalog alone does not count.
            let embedded = has_embedded_signature(&path);
            let signed = signed_by(&path, "microsoft");
            assert_eq!(signed.is_ok(), embedded, "{}: {signed:?}", path.display());
            checked += usize::from(embedded);
        }
        if checked == 0 {
            println!("accepting a signer not tested: none of the files carries its own signature");
        }
    }

    #[test]
    fn a_changed_file_is_refused() {
        let Some(dll) = signed_dll() else { return };
        let root = temp_root("changed");
        let path = root.join("library.dll");
        let mut bytes = std::fs::read(dll).unwrap();
        std::fs::write(&path, &bytes).unwrap();
        assert!(signed_by(&path, "Microsoft").is_ok());
        let middle = bytes.len() / 2;
        bytes[middle] ^= 0xFF;
        std::fs::write(&path, &bytes).unwrap();
        assert!(signed_by(&path, "Microsoft").is_err());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn a_checked_file_stays_as_it_is_until_it_is_loaded() {
        let Some(dll) = signed_dll() else { return };
        let root = temp_root("held");
        let folder = root.join("app");
        std::fs::create_dir_all(folder.join("bin")).unwrap();
        let path = folder.join("bin").join("library.dll");
        std::fs::copy(dll, &path).unwrap();
        let signed = signed_by(&path, "Microsoft").unwrap();
        assert!(OpenOptions::new().write(true).open(&path).is_err());
        assert!(std::fs::rename(&path, path.with_file_name("other.dll")).is_err());
        assert!(std::fs::remove_file(&path).is_err());
        assert!(std::fs::rename(folder.join("bin"), folder.join("moved")).is_err());
        assert!(std::fs::rename(&folder, root.join("moved")).is_err());
        drop(signed);
        assert!(std::fs::rename(&folder, root.join("moved")).is_ok());
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn the_checked_file_is_the_one_loaded() {
        let Some(dll) = signed_dll() else { return };
        let root = temp_root("loaded");
        let (first, second, link) = (root.join("first"), root.join("second"), root.join("link"));
        std::fs::create_dir(&first).unwrap();
        std::fs::create_dir(&second).unwrap();
        std::fs::copy(&dll, first.join("library.dll")).unwrap();
        std::fs::copy(&dll, second.join("library.dll")).unwrap();
        let point_link_at = |folder: &Path| {
            let _ = std::fs::remove_dir(&link);
            let made = Command::new(system32("cmd.exe")).args(["/c", "mklink", "/J"]).arg(&link).arg(folder).output().unwrap();
            assert!(made.status.success(), "{made:?}");
        };

        point_link_at(&first);
        let signed = signed_by(&link.join("library.dll"), "Microsoft").unwrap();
        point_link_at(&second);
        let module = signed.load().unwrap();
        let mut name = [0u16; 1024];
        // SAFETY: `module` was just loaded and is freed once, with nothing of it in use.
        let len = unsafe {
            let len = GetModuleFileNameW(Some(module), &mut name) as usize;
            FreeLibrary(module).unwrap();
            len
        };
        let loaded = PathBuf::from(String::from_utf16(&name[..len]).unwrap());
        assert_eq!(loaded.canonicalize().unwrap(), first.join("library.dll").canonicalize().unwrap());
        let _ = std::fs::remove_dir(&link);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn explorer_is_the_system_one() {
        let command = explorer();
        let path = Path::new(command.get_program());
        assert!(path.is_absolute());
        assert!(path.ends_with("explorer.exe"));
        assert!(path.is_file());
        assert_eq!(explorer_path(Some(r"D:\Win".into())), Path::new(r"D:\Win\explorer.exe"));
        for unusable in [None, Some("".into()), Some("Windows".into()), Some(r"\Windows".into())] {
            assert_eq!(explorer_path(unusable), Path::new(r"C:\Windows\explorer.exe"));
        }
    }
}
