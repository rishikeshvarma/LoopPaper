//! Small helpers: UTF-16 strings, app folders, logging, registry.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::{ERROR_SUCCESS, HWND, LPARAM, WPARAM};
use windows::Win32::System::Registry::*;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

/// NUL-terminated UTF-16 buffer; keep it alive while the PCWSTR is used.
pub struct W(Vec<u16>);
impl W {
    pub fn new(s: &str) -> Self {
        W(s.encode_utf16().chain(std::iter::once(0)).collect())
    }
    pub fn p(&self) -> PCWSTR {
        PCWSTR(self.0.as_ptr())
    }
}

pub fn h(s: &str) -> HSTRING {
    HSTRING::from(s)
}

pub fn from_wide(buf: &[u16]) -> String {
    let n = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..n])
}

/// HWNDs are raw pointers (not Send); pass them between threads as integers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SendHwnd(pub isize);
impl SendHwnd {
    pub fn of(h: HWND) -> Self {
        SendHwnd(h.0 as isize)
    }
    pub fn get(self) -> HWND {
        HWND(self.0 as _)
    }
    pub fn post(self, msg: u32, w: usize, l: isize) {
        unsafe {
            let _ = PostMessageW(self.get(), msg, WPARAM(w), LPARAM(l));
        }
    }
}

// ---------------------------------------------------------------- folders

pub struct Paths {
    pub dev: bool,
    /// Running from the Microsoft Store package.
    pub packaged: bool,
    pub data: PathBuf,
    pub library: PathBuf,
    pub backup: PathBuf,
    pub settings: PathBuf,
    pub installed_exe: PathBuf,
    pub log: PathBuf,
}

impl Paths {
    pub fn new(dev: bool) -> Self {
        let packaged = !dev && crate::store::is_packaged();
        let data = match packaged.then(crate::store::local_state_dir).flatten() {
            Some(local_state) => local_state,
            None => {
                let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
                base.join(if dev { "LoopPaper-dev" } else { "LoopPaper" })
            }
        };
        Paths {
            dev,
            packaged,
            library: data.join("Library"),
            backup: data.join("Backup"),
            settings: data.join("settings.ini"),
            installed_exe: data.join("LoopPaper.exe"),
            log: data.join("log.txt"),
            data,
        }
    }

    /// Folder of the downloadable (non-Store) version, used to offer moving over from it.
    pub fn download_version_dir() -> PathBuf {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_default().join("LoopPaper")
    }

    pub fn window_class(&self) -> &'static str {
        // The Store and downloadable versions get different names so they can't confuse each other.
        if self.dev {
            "LoopPaperHost-dev"
        } else if self.packaged {
            "LoopPaperStoreHost"
        } else {
            "LoopPaperHost"
        }
    }

    pub fn mutex_name(&self) -> &'static str {
        if self.dev {
            "Local\\LoopPaper-dev_Instance"
        } else if self.packaged {
            "Local\\LoopPaperStore_Instance"
        } else {
            "Local\\LoopPaper_Instance"
        }
    }
}

pub fn same_path(a: &Path, b: &Path) -> bool {
    let ca = std::fs::canonicalize(a).unwrap_or_else(|_| a.to_path_buf());
    let cb = std::fs::canonicalize(b).unwrap_or_else(|_| b.to_path_buf());
    ca.to_string_lossy().to_lowercase() == cb.to_string_lossy().to_lowercase()
}

pub fn path_str(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

// ---------------------------------------------------------------- logging

static LOG_FILE: OnceLock<PathBuf> = OnceLock::new();

pub fn init_log(path: &Path) {
    let _ = LOG_FILE.set(path.to_path_buf());
}

pub fn log(msg: &str) {
    let Some(path) = LOG_FILE.get() else { return };
    let t = unsafe { GetLocalTime() };
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    if std::fs::metadata(path).map(|m| m.len() > 256 * 1024).unwrap_or(false) {
        let _ = std::fs::remove_file(path);
    }
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(path) {
        let _ = writeln!(
            f,
            "{:04}-{:02}-{:02} {:02}:{:02}:{:02}.{:03}  {}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond, t.wMilliseconds, msg
        );
    }
}

#[macro_export]
macro_rules! logf {
    ($($t:tt)*) => { $crate::util::log(&format!($($t)*)) };
}

// ---------------------------------------------------------------- registry (HKCU)

pub fn reg_set_str(subkey: &str, name: &str, value: &str) -> bool {
    let data: Vec<u16> = value.encode_utf16().chain(std::iter::once(0)).collect();
    let bytes = unsafe { std::slice::from_raw_parts(data.as_ptr() as *const u8, data.len() * 2) };
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            W::new(subkey).p(),
            W::new(name).p(),
            REG_SZ.0,
            Some(bytes.as_ptr() as *const _),
            bytes.len() as u32,
        ) == ERROR_SUCCESS
    }
}

pub fn reg_set_dword(subkey: &str, name: &str, value: u32) -> bool {
    unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            W::new(subkey).p(),
            W::new(name).p(),
            REG_DWORD.0,
            Some(&value as *const u32 as *const _),
            4,
        ) == ERROR_SUCCESS
    }
}

pub fn reg_get_str(subkey: &str, name: &str) -> Option<String> {
    let mut buf = vec![0u16; 2048];
    let mut size = (buf.len() * 2) as u32;
    let r = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            W::new(subkey).p(),
            W::new(name).p(),
            RRF_RT_REG_SZ,
            None,
            Some(buf.as_mut_ptr() as *mut _),
            Some(&mut size),
        )
    };
    if r == ERROR_SUCCESS {
        Some(from_wide(&buf))
    } else {
        None
    }
}

pub fn reg_delete_value(subkey: &str, name: &str) {
    unsafe {
        let _ = RegDeleteKeyValueW(HKEY_CURRENT_USER, W::new(subkey).p(), W::new(name).p());
    }
}

pub fn reg_delete_tree(subkey: &str) {
    unsafe {
        let _ = RegDeleteTreeW(HKEY_CURRENT_USER, W::new(subkey).p());
        let _ = RegDeleteKeyW(HKEY_CURRENT_USER, W::new(subkey).p());
    }
}
