//! Puts one window per monitor *behind the desktop icons* and gives it to the engine.
//!
//! Two desktop layouts exist:
//!  * Windows 11 24H2 and newer: Progman → [SHELLDLL_DefView (icons), WorkerW (wallpaper)].
//!    Our windows become children of Progman, placed between the icons and Explorer's wallpaper.
//!  * Windows 10 / older 11: message 0x052C makes Explorer split off a WorkerW behind the icons;
//!    our windows become children of that WorkerW.

use windows::core::{w, Result};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::engine::Engine;
use crate::logf;

#[derive(Clone, Copy, Debug)]
pub struct Monitor {
    pub rect: RECT,
    pub primary: bool,
}

pub fn monitors() -> Vec<Monitor> {
    unsafe extern "system" fn cb(hmon: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        let list = &mut *(data.0 as *mut Vec<Monitor>);
        let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
        if GetMonitorInfoW(hmon, &mut mi).as_bool() {
            list.push(Monitor { rect: mi.rcMonitor, primary: mi.dwFlags & 1 != 0 });
        }
        TRUE
    }
    let mut list: Vec<Monitor> = Vec::new();
    unsafe {
        let _ = EnumDisplayMonitors(HDC::default(), None, Some(cb), LPARAM(&mut list as *mut _ as isize));
    }
    list.sort_by_key(|m| !m.primary);
    list
}

pub fn monitors_signature() -> String {
    monitors()
        .iter()
        .map(|m| format!("{},{},{},{}", m.rect.left, m.rect.top, m.rect.right, m.rect.bottom))
        .collect::<Vec<_>>()
        .join(";")
}

unsafe extern "system" fn wall_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_ERASEBKGND => LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            BeginPaint(hwnd, &mut ps);
            let _ = EndPaint(hwnd, &ps);
            LRESULT(0)
        }
        WM_MOUSEACTIVATE => LRESULT(MA_NOACTIVATE as isize),
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn register_class() {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(wall_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("LoopPaperWall"),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

#[derive(Default)]
pub struct Desktop {
    windows: Vec<HWND>,
    progman: HWND,
    parent: HWND,
    defview: HWND,
    workerw: HWND,
    raised: bool,
    signature: String,
}

impl Desktop {
    pub fn is_attached(&self) -> bool {
        !self.windows.is_empty()
    }

    pub fn attach(&mut self, engine: &mut Engine) -> Result<bool> {
        self.detach(engine);
        if !self.find_targets() {
            return Ok(false);
        }
        self.signature = monitors_signature();
        let mons = monitors();
        let (mut bw, mut bh) = (0u32, 0u32);
        for m in &mons {
            bw = bw.max(m.rect.right.abs_diff(m.rect.left));
            bh = bh.max(m.rect.bottom.abs_diff(m.rect.top));
        }
        engine.set_biggest_screen(bw, bh);

        let layered = self.raised && std::env::var("LOOPPAPER_LAYERED").map(|v| v == "1").unwrap_or(false);
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            for m in &mons {
                let mut pts = [
                    POINT { x: m.rect.left, y: m.rect.top },
                    POINT { x: m.rect.right, y: m.rect.bottom },
                ];
                MapWindowPoints(HWND::default(), self.parent, &mut pts);
                let (x, y) = (pts[0].x, pts[0].y);
                let (w, h) = (pts[1].x - pts[0].x, pts[1].y - pts[0].y);
                let mut ex = WS_EX_NOACTIVATE;
                if layered {
                    ex |= WS_EX_LAYERED;
                }
                let hwnd = CreateWindowExW(
                    ex,
                    w!("LoopPaperWall"),
                    w!("LoopPaper"),
                    WS_CHILD | WS_VISIBLE | WS_CLIPSIBLINGS,
                    x,
                    y,
                    w,
                    h,
                    self.parent,
                    HMENU::default(),
                    hinst,
                    None,
                )?;
                if layered {
                    let _ = SetLayeredWindowAttributes(hwnd, COLORREF(0), 255, LWA_ALPHA);
                }
                let after = if self.parent == self.progman { self.defview } else { HWND_TOP };
                let _ = SetWindowPos(hwnd, after, x, y, w, h, SWP_NOACTIVATE);
                if let Err(e) = engine.add_scene(hwnd, w, h) {
                    logf!("Could not set up composition on desktop window: {e}");
                    let _ = DestroyWindow(hwnd);
                    continue;
                }
                self.windows.push(hwnd);
            }
        }
        self.ensure_z_order();
        logf!(
            "Attached behind desktop icons ({}), {} screen(s): {}",
            if self.raised { "24H2+ layout" } else { "classic layout" },
            self.windows.len(),
            self.signature
        );
        Ok(!self.windows.is_empty())
    }

    pub fn detach(&mut self, engine: &mut Engine) {
        for hwnd in self.windows.drain(..) {
            engine.remove_scene(hwnd);
            unsafe {
                if IsWindow(hwnd).as_bool() {
                    let _ = DestroyWindow(hwnd);
                }
            }
        }
    }

    /// False after Explorer restarted, monitors changed, or our windows vanished.
    pub fn healthy(&self) -> bool {
        if self.windows.is_empty() {
            return false;
        }
        unsafe {
            let progman = FindWindowW(w!("Progman"), None).unwrap_or_default();
            if progman != self.progman {
                return false;
            }
            for &h in &self.windows {
                if !IsWindow(h).as_bool() || GetParent(h).unwrap_or_default() != self.parent {
                    return false;
                }
            }
        }
        monitors_signature() == self.signature
    }

    /// Keep our windows below the icons and above Explorer's own wallpaper layer.
    pub fn ensure_z_order(&self) {
        if self.parent != self.progman || self.windows.is_empty() {
            return;
        }
        unsafe {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let mut after = self.defview;
            for &h in &self.windows {
                if GetWindow(after, GW_HWNDNEXT).unwrap_or_default() != h {
                    let _ = SetWindowPos(h, after, 0, 0, 0, 0, flags);
                }
                after = h;
            }
            if !self.workerw.is_invalid()
                && IsWindow(self.workerw).as_bool()
                && GetWindow(after, GW_HWNDNEXT).unwrap_or_default() != self.workerw
            {
                let _ = SetWindowPos(self.workerw, after, 0, 0, 0, 0, flags);
            }
        }
    }

    fn find_targets(&mut self) -> bool {
        unsafe {
            let Ok(progman) = FindWindowW(w!("Progman"), None) else { return false };
            self.progman = progman;
            // Ask Explorer to create the wallpaper layer behind the icons.
            let mut res = 0usize;
            SendMessageTimeoutW(progman, 0x052C, WPARAM(0xD), LPARAM(1), SMTO_NORMAL, 1000, Some(&mut res));
            SendMessageTimeoutW(progman, 0x052C, WPARAM(0), LPARAM(0), SMTO_NORMAL, 1000, Some(&mut res));

            let defview = FindWindowExW(progman, HWND::default(), w!("SHELLDLL_DefView"), None).unwrap_or_default();
            if !defview.is_invalid() {
                self.raised = true;
                self.parent = progman;
                self.defview = defview;
                self.workerw = FindWindowExW(progman, HWND::default(), w!("WorkerW"), None).unwrap_or_default();
                return true;
            }

            self.raised = false;
            struct Found {
                defview: HWND,
                worker: HWND,
            }
            unsafe extern "system" fn cb(h: HWND, data: LPARAM) -> BOOL {
                let f = &mut *(data.0 as *mut Found);
                if let Ok(dv) = FindWindowExW(h, HWND::default(), w!("SHELLDLL_DefView"), None) {
                    if !dv.is_invalid() {
                        f.defview = dv;
                        f.worker = FindWindowExW(HWND::default(), h, w!("WorkerW"), None).unwrap_or_default();
                    }
                }
                TRUE
            }
            let mut found = Found { defview: HWND::default(), worker: HWND::default() };
            let _ = EnumWindows(Some(cb), LPARAM(&mut found as *mut _ as isize));
            if found.defview.is_invalid() {
                return false; // Explorer still starting
            }
            self.defview = found.defview;
            self.workerw = found.worker;
            self.parent = if found.worker.is_invalid() { progman } else { found.worker };
            true
        }
    }
}
