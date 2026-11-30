//! The settings window, built from plain Win32 controls (tiny, and fully freed when closed).

use std::collections::HashMap;

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::EnableWindow;
use windows::Win32::UI::Shell::DragAcceptFiles;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::settings::Settings;

pub const ID_LIST: i32 = 100;
pub const ID_ADD: i32 = 101;
pub const ID_USE: i32 = 102;
pub const ID_DELETE: i32 = 103;
pub const ID_SETIMG: i32 = 104;
pub const ID_NOIMG: i32 = 105;
pub const ID_FADE: i32 = 110;
pub const ID_HOLD: i32 = 111;
pub const ID_IDLE: i32 = 112;
pub const ID_PASS: i32 = 113;
pub const ID_SYNCLOCK: i32 = 114;
pub const ID_SYNCDESK: i32 = 115;
pub const ID_AUTOSTART: i32 = 116;
pub const ID_PFULL: i32 = 117;
pub const ID_PMAX: i32 = 118;
pub const ID_PBATT: i32 = 119;
pub const ID_PSAVER: i32 = 120;
pub const ID_OPTIMIZE: i32 = 121;
pub const ID_UPDATES: i32 = 122;
pub const ID_INSTALL_UPDATE: i32 = 134;
pub const ID_LOCKNOW: i32 = 130;
pub const ID_PAUSE: i32 = 131;
pub const ID_UNINSTALL: i32 = 132;
pub const ID_CLOSE: i32 = 133;
pub const ID_STATUS: i32 = 140;
pub const ID_FADE_LBL: i32 = 141;
pub const ID_HOLD_LBL: i32 = 142;
pub const ID_INFO: i32 = 143;
pub const ID_SUB: i32 = 144;

pub const IDLE_CHOICES: [(u32, &str); 8] = [
    (0, "Never"),
    (1, "1 minute"),
    (2, "2 minutes"),
    (3, "3 minutes"),
    (5, "5 minutes"),
    (10, "10 minutes"),
    (15, "15 minutes"),
    (30, "30 minutes"),
];

// Raw Win32 style / message numbers (kept numeric to stay independent of binding versions).
const WS_CHILD_: u32 = 0x4000_0000;
const WS_VISIBLE_: u32 = 0x1000_0000;
const WS_TABSTOP_: u32 = 0x0001_0000;
const WS_VSCROLL_: u32 = 0x0020_0000;
const BS_PUSHBUTTON: u32 = 0;
const BS_AUTOCHECKBOX: u32 = 3;
const LBS_NOTIFY: u32 = 1;
const LBS_NOINTEGRALHEIGHT: u32 = 0x100;
const CBS_DROPDOWNLIST: u32 = 3;
const SS_NOPREFIX: u32 = 0x80;
const TBS_NOTICKS: u32 = 0x10;
const TBS_BOTH: u32 = 0x8;
const WS_EX_CLIENTEDGE_: u32 = 0x200;

const BM_GETCHECK: u32 = 0xF0;
const BM_SETCHECK: u32 = 0xF1;
const LB_ADDSTRING: u32 = 0x180;
const LB_RESETCONTENT: u32 = 0x184;
const LB_SETCURSEL: u32 = 0x186;
const LB_GETCURSEL: u32 = 0x188;
const CB_ADDSTRING: u32 = 0x143;
const CB_GETCURSEL: u32 = 0x147;
const CB_SETCURSEL: u32 = 0x14E;
const TBM_GETPOS: u32 = 0x400;
const TBM_SETPOS: u32 = 0x405;
const TBM_SETRANGE: u32 = 0x406;

pub struct Ui {
    pub hwnd: HWND,
    ctl: HashMap<i32, HWND>,
    fonts: Vec<HFONT>,
    pub dpi: u32,
    pub dev: bool,
    pub packaged: bool,
}

pub fn register_class(proc_: WNDPROC) {
    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let icon = LoadIconW(hinst, PCWSTR(1 as _)).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: proc_,
            hInstance: hinst.into(),
            lpszClassName: w!("LoopPaperSettings"),
            hbrBackground: GetSysColorBrush(COLOR_WINDOW),
            hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
            hIcon: icon,
            hIconSm: icon,
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

fn font(name: &str, pt: i32, weight: i32, dpi: u32) -> HFONT {
    unsafe {
        CreateFontW(
            -(pt * dpi as i32 / 72),
            0,
            0,
            0,
            weight,
            0,
            0,
            0,
            DEFAULT_CHARSET.0 as u32,
            OUT_DEFAULT_PRECIS.0 as u32,
            CLIP_DEFAULT_PRECIS.0 as u32,
            CLEARTYPE_QUALITY.0 as u32,
            0,
            &HSTRING::from(name),
        )
    }
}

impl Ui {
    pub fn create(s: &Settings, paused: bool, dev: bool, packaged: bool) -> Result<Ui> {
        unsafe {
            let dpi = GetDpiForSystem().max(96);
            let sc = |v: i32| v * dpi as i32 / 96;
            let mut rc = RECT { left: 0, top: 0, right: sc(780), bottom: sc(640) };
            let style = WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_MINIMIZEBOX | WS_CLIPCHILDREN;
            let ex = WS_EX_CONTROLPARENT | WS_EX_ACCEPTFILES;
            let _ = AdjustWindowRectExForDpi(&mut rc, style, FALSE, ex, dpi);
            let (ww, wh) = (rc.right - rc.left, rc.bottom - rc.top);
            let mut work = RECT::default();
            let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut work as *mut _ as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
            let x = work.left + ((work.right - work.left) - ww).max(0) / 2;
            let y = work.top + ((work.bottom - work.top) - wh).max(0) / 2;
            let title = if dev { "LoopPaper (test mode: Windows settings are not changed)" } else { "LoopPaper" };
            let hwnd = CreateWindowExW(
                ex,
                w!("LoopPaperSettings"),
                &HSTRING::from(title),
                style,
                x,
                y,
                ww,
                wh,
                HWND::default(),
                HMENU::default(),
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            )?;
            DragAcceptFiles(hwnd, TRUE);
            let mut ui = Ui { hwnd, ctl: HashMap::new(), fonts: Vec::new(), dpi: GetDpiForWindow(hwnd).max(96), dev, packaged };
            ui.build();
            ui.refresh(s, paused);
            let _ = ShowWindow(hwnd, SW_SHOW);
            let _ = SetForegroundWindow(hwnd);
            Ok(ui)
        }
    }

    /// Creates all controls at the current DPI (called again when the DPI changes).
    pub fn build(&mut self) {
        unsafe {
            for (_, h) in self.ctl.drain() {
                let _ = DestroyWindow(h);
            }
            for f in self.fonts.drain(..) {
                let _ = DeleteObject(f);
            }
        }
        let dpi = self.dpi;
        let normal = font("Segoe UI", 9, 400, dpi);
        let bold = font("Segoe UI Semibold", 10, 600, dpi);
        let title = font("Segoe UI Semibold", 18, 600, dpi);
        self.fonts = vec![normal, bold, title];

        let st = SS_NOPREFIX;
        let btn = BS_PUSHBUTTON | WS_TABSTOP_;
        let chk = BS_AUTOCHECKBOX | WS_TABSTOP_;

        // Left column: the wallpaper library
        self.add(w!("STATIC"), "LoopPaper", st, 0, 24, 14, 360, 40, 0, title);
        self.add(w!("STATIC"), "Video wallpaper for your desktop and lock screen", st, 0, 26, 56, 360, 20, ID_SUB, normal);
        self.add(w!("STATIC"), "Your wallpapers", st, 0, 24, 94, 360, 22, 0, bold);
        self.add(
            w!("LISTBOX"),
            "",
            LBS_NOTIFY | LBS_NOINTEGRALHEIGHT | WS_VSCROLL_ | WS_TABSTOP_,
            WS_EX_CLIENTEDGE_,
            24,
            120,
            360,
            228,
            ID_LIST,
            normal,
        );
        self.add(w!("BUTTON"), "Add video...", btn, 0, 24, 358, 116, 30, ID_ADD, normal);
        self.add(w!("BUTTON"), "Use selected", btn, 0, 146, 358, 116, 30, ID_USE, normal);
        self.add(w!("BUTTON"), "Delete", btn, 0, 268, 358, 116, 30, ID_DELETE, normal);
        self.add(w!("BUTTON"), "Set end image...", btn, 0, 24, 394, 177, 30, ID_SETIMG, normal);
        self.add(w!("BUTTON"), "Remove end image", btn, 0, 207, 394, 177, 30, ID_NOIMG, normal);
        self.add(w!("STATIC"), "Tip: you can also drag video files onto this window.", st, 0, 24, 434, 360, 40, ID_STATUS, normal);
        self.add(
            w!("STATIC"),
            "Windows only allows a still picture on its own lock and sign-in screen, so LoopPaper \
             puts your end image there and shows the moving version (with a clock) just before it.",
            st,
            0,
            24,
            480,
            360,
            64,
            ID_INFO,
            normal,
        );

        // Right column: options
        let x = 408;
        self.add(w!("STATIC"), "Loop and fade", st, 0, x, 94, 348, 22, 0, bold);
        self.add(w!("STATIC"), "", st, 0, x, 120, 348, 20, ID_FADE_LBL, normal);
        self.add(w!("msctls_trackbar32"), "", TBS_NOTICKS | TBS_BOTH | WS_TABSTOP_, 0, x - 4, 140, 356, 28, ID_FADE, normal);
        self.add(w!("STATIC"), "", st, 0, x, 172, 348, 20, ID_HOLD_LBL, normal);
        self.add(w!("msctls_trackbar32"), "", TBS_NOTICKS | TBS_BOTH | WS_TABSTOP_, 0, x - 4, 192, 356, 28, ID_HOLD, normal);

        self.add(w!("STATIC"), "Lock screen", st, 0, x, 232, 348, 22, 0, bold);
        self.add(w!("STATIC"), "Video lock screen after I'm away for", st, 0, x, 261, 200, 20, 0, normal);
        self.add(w!("COMBOBOX"), "", CBS_DROPDOWNLIST | WS_VSCROLL_ | WS_TABSTOP_, 0, x + 206, 257, 142, 240, ID_IDLE, normal);
        self.add(w!("BUTTON"), "Ask for my Windows password afterwards", chk, 0, x, 286, 348, 22, ID_PASS, normal);
        self.add(w!("BUTTON"), "Use the end image as the Windows lock screen picture", chk, 0, x, 310, 348, 22, ID_SYNCLOCK, normal);

        self.add(w!("STATIC"), "Desktop, power and battery", st, 0, x, 344, 348, 22, 0, bold);
        self.add(w!("BUTTON"), "Also use the end image as the desktop background", chk, 0, x, 370, 348, 22, ID_SYNCDESK, normal);
        self.add(w!("BUTTON"), "Start LoopPaper when I sign in", chk, 0, x, 394, 348, 22, ID_AUTOSTART, normal);
        self.add(w!("BUTTON"), "Shrink added videos to my screen size (saves battery)", chk, 0, x, 418, 348, 22, ID_OPTIMIZE, normal);
        self.add(w!("BUTTON"), "Pause when a game or video is full screen", chk, 0, x, 442, 348, 22, ID_PFULL, normal);
        self.add(w!("BUTTON"), "Pause when a window is maximized", chk, 0, x, 466, 348, 22, ID_PMAX, normal);
        self.add(w!("BUTTON"), "Pause on battery power", chk, 0, x, 490, 348, 22, ID_PBATT, normal);
        self.add(w!("BUTTON"), "Pause when battery saver is on", chk, 0, x, 514, 348, 22, ID_PSAVER, normal);
        self.add(w!("BUTTON"), "Tell me about new versions (checks GitHub daily)", chk, 0, x, 538, 348, 22, ID_UPDATES, normal);

        // Bottom row ("Update to x.y.z" only shows when an update is downloaded and verified)
        self.add(w!("BUTTON"), "Show video lock screen  (Ctrl+Alt+L)", btn, 0, 24, 590, 250, 32, ID_LOCKNOW, normal);
        self.add(w!("BUTTON"), "Pause wallpaper", btn, 0, 282, 590, 150, 32, ID_PAUSE, normal);
        self.add(w!("BUTTON"), "Update", btn, 0, 438, 590, 100, 32, ID_INSTALL_UPDATE, normal);
        self.add(w!("BUTTON"), "Uninstall...", btn, 0, 544, 590, 104, 32, ID_UNINSTALL, normal);
        self.add(w!("BUTTON"), "Close", btn | 1, 0, 656, 590, 100, 32, ID_CLOSE, normal);
        unsafe {
            let _ = ShowWindow(self.get(ID_INSTALL_UPDATE), SW_HIDE);
        }

        unsafe {
            for (_, label) in IDLE_CHOICES {
                SendMessageW(self.get(ID_IDLE), CB_ADDSTRING, WPARAM(0), LPARAM(HSTRING::from(label).as_ptr() as isize));
            }
            SendMessageW(self.get(ID_FADE), TBM_SETRANGE, WPARAM(1), LPARAM(((40 << 16) | 2) as isize));
            SendMessageW(self.get(ID_HOLD), TBM_SETRANGE, WPARAM(1), LPARAM((100 << 16) as isize));
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn add(&mut self, class: PCWSTR, text: &str, style: u32, ex: u32, x: i32, y: i32, w: i32, h: i32, id: i32, font: HFONT) {
        let sc = |v: i32| v * self.dpi as i32 / 96;
        unsafe {
            if let Ok(hwnd) = CreateWindowExW(
                WINDOW_EX_STYLE(ex),
                class,
                &HSTRING::from(text),
                WINDOW_STYLE(WS_CHILD_ | WS_VISIBLE_ | style),
                sc(x),
                sc(y),
                sc(w),
                sc(h),
                self.hwnd,
                HMENU(id as isize as _),
                GetModuleHandleW(None).unwrap_or_default(),
                None,
            ) {
                SendMessageW(hwnd, WM_SETFONT, WPARAM(font.0 as usize), LPARAM(1));
                let key = if id == 0 { -(self.ctl.len() as i32) - 1000 } else { id };
                self.ctl.insert(key, hwnd);
            }
        }
    }

    pub fn get(&self, id: i32) -> HWND {
        self.ctl.get(&id).copied().unwrap_or_default()
    }

    fn check(&self, id: i32, on: bool) {
        unsafe {
            SendMessageW(self.get(id), BM_SETCHECK, WPARAM(on as usize), LPARAM(0));
        }
    }

    pub fn checked(&self, id: i32) -> bool {
        unsafe { SendMessageW(self.get(id), BM_GETCHECK, WPARAM(0), LPARAM(0)).0 == 1 }
    }

    pub fn set_text(&self, id: i32, text: &str) {
        unsafe {
            let _ = SetWindowTextW(self.get(id), &HSTRING::from(text));
        }
    }

    pub fn set_status(&self, text: &str) {
        self.set_text(ID_STATUS, text);
    }

    pub fn enable(&self, id: i32, on: bool) {
        unsafe {
            let _ = EnableWindow(self.get(id), BOOL::from(on));
        }
    }

    pub fn selected(&self) -> Option<usize> {
        let r = unsafe { SendMessageW(self.get(ID_LIST), LB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        if r >= 0 {
            Some(r as usize)
        } else {
            None
        }
    }

    pub fn slider(&self, id: i32) -> i32 {
        unsafe { SendMessageW(self.get(id), TBM_GETPOS, WPARAM(0), LPARAM(0)).0 as i32 }
    }

    pub fn idle_choice(&self) -> u32 {
        let i = unsafe { SendMessageW(self.get(ID_IDLE), CB_GETCURSEL, WPARAM(0), LPARAM(0)).0 };
        IDLE_CHOICES.get(i.max(0) as usize).map(|c| c.0).unwrap_or(5)
    }

    pub fn update_slider_labels(&self, fade: f64, hold: f64) {
        self.set_text(ID_FADE_LBL, &format!("Image fade:  {fade:.1} s"));
        self.set_text(ID_HOLD_LBL, &format!("Image stays on screen:  {hold:.1} s"));
    }

    pub fn set_paused(&self, paused: bool) {
        self.set_text(ID_PAUSE, if paused { "Resume wallpaper" } else { "Pause wallpaper" });
    }

    /// Fill every control from the settings.
    pub fn refresh(&self, s: &Settings, paused: bool) {
        unsafe {
            let list = self.get(ID_LIST);
            let keep = self.selected();
            SendMessageW(list, LB_RESETCONTENT, WPARAM(0), LPARAM(0));
            let cur = s.current_item().map(|i| i.id.clone()).unwrap_or_default();
            let mut cur_idx = 0usize;
            for (i, item) in s.items.iter().enumerate() {
                let active = item.id == cur;
                if active {
                    cur_idx = i;
                }
                let text = format!(
                    "{}{}{}",
                    if active { "\u{25B6}  " } else { "     " },
                    item.name,
                    if item.has_image() { "   (fades to image)" } else { "" }
                );
                SendMessageW(list, LB_ADDSTRING, WPARAM(0), LPARAM(HSTRING::from(text).as_ptr() as isize));
            }
            let sel = keep.filter(|&k| k < s.items.len()).unwrap_or(cur_idx);
            SendMessageW(list, LB_SETCURSEL, WPARAM(sel), LPARAM(0));

            SendMessageW(self.get(ID_FADE), TBM_SETPOS, WPARAM(1), LPARAM((s.fade_secs * 10.0).round() as isize));
            SendMessageW(self.get(ID_HOLD), TBM_SETPOS, WPARAM(1), LPARAM((s.hold_secs * 10.0).round() as isize));
            let idle_idx = IDLE_CHOICES.iter().position(|c| c.0 == s.idle_lock_minutes).unwrap_or(4);
            SendMessageW(self.get(ID_IDLE), CB_SETCURSEL, WPARAM(idle_idx), LPARAM(0));
        }
        self.update_slider_labels(s.fade_secs, s.hold_secs);
        self.check(ID_PASS, s.require_password);
        self.check(ID_SYNCLOCK, s.sync_lock_screen);
        self.check(ID_SYNCDESK, s.sync_desktop_background);
        self.check(ID_AUTOSTART, s.start_with_windows);
        self.check(ID_OPTIMIZE, s.optimize_uploads);
        self.check(ID_PFULL, s.pause_fullscreen);
        self.check(ID_PMAX, s.pause_maximized);
        self.check(ID_PBATT, s.pause_on_battery);
        self.check(ID_PSAVER, s.pause_battery_saver);
        if self.packaged {
            // The Microsoft Store updates the Store version itself.
            self.set_text(ID_UPDATES, "Updates come automatically from the Microsoft Store");
            self.check(ID_UPDATES, true);
            self.enable(ID_UPDATES, false);
        } else {
            self.check(ID_UPDATES, s.check_updates);
        }
        self.set_paused(paused);
    }

    /// Shows "Update to x.y.z" when an update is downloaded and verified.
    pub fn set_update(&self, version: Option<&str>) {
        let b = self.get(ID_INSTALL_UPDATE);
        unsafe {
            match version {
                Some(v) => {
                    let _ = SetWindowTextW(b, &HSTRING::from(format!("Update to {v}")));
                    let _ = ShowWindow(b, SW_SHOW);
                }
                None => {
                    let _ = ShowWindow(b, SW_HIDE);
                }
            }
        }
    }

    pub fn destroy(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.hwnd);
            for f in self.fonts.drain(..) {
                let _ = DeleteObject(f);
            }
        }
        self.ctl.clear();
    }
}
