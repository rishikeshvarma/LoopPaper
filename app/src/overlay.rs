//! The moving "lock screen": a full-screen clock over the same live video as the desktop.
//!
//! Windows does not let apps draw on its real lock / sign-in screen (that runs on a protected
//! desktop), so this shows first. On any key or mouse movement it hands over to the real Windows
//! lock screen, which shows the matching still picture and asks for the password.

use std::time::Instant;

use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectComposition::IDCompositionSurface;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::*;
use windows::core::Interface;
use windows::Win32::Globalization::{GetLocaleInfoEx, LOCALE_STIMEFORMAT};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::desktop::monitors;
use crate::engine::Engine;
use crate::logf;

pub const WM_APP_OVERLAY_INPUT: u32 = WM_APP + 5;
pub const TIMER_OVERLAY_INPUT: usize = 201;
pub const TIMER_OVERLAY_CLOCK: usize = 202;
pub const TIMER_OVERLAY_CLOSE: usize = 203;

static mut HOST: isize = 0;

unsafe extern "system" fn lock_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_SETCURSOR => {
            SetCursor(HCURSOR::default());
            LRESULT(1)
        }
        WM_ERASEBKGND => LRESULT(1),
        WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN | WM_MOUSEWHEEL
        | WM_XBUTTONDOWN => {
            let _ = PostMessageW(HWND(HOST as _), WM_APP_OVERLAY_INPUT, WPARAM(0), LPARAM(0));
            LRESULT(0)
        }
        WM_CLOSE => LRESULT(0), // only LoopPaper closes it
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

pub fn register_class(host: HWND) {
    unsafe {
        HOST = host.0 as isize;
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let wc = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            lpfnWndProc: Some(lock_proc),
            hInstance: hinst.into(),
            lpszClassName: w!("LoopPaperLock"),
            hbrBackground: HBRUSH(GetStockObject(BLACK_BRUSH).0),
            ..Default::default()
        };
        RegisterClassExW(&wc);
    }
}

struct Screen {
    hwnd: HWND,
    clock: IDCompositionSurface,
    w: i32,
    h: i32,
}

#[derive(Default)]
pub struct Overlay {
    screens: Vec<Screen>,
    shown_at: Option<Instant>,
    baseline_input: u32,
    baseline_cursor: POINT,
    handing_over: bool,
    require_password: bool,
    host: HWND,
}

fn last_input() -> u32 {
    let mut lii = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    unsafe {
        let _ = GetLastInputInfo(&mut lii);
    }
    lii.dwTime
}

impl Overlay {
    pub fn is_shown(&self) -> bool {
        !self.screens.is_empty()
    }

    pub fn show(&mut self, engine: &mut Engine, host: HWND, require_password: bool) {
        if self.is_shown() {
            return;
        }
        self.host = host;
        self.require_password = require_password;
        self.handing_over = false;
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            for m in monitors() {
                let r = m.rect;
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                let Ok(hwnd) = CreateWindowExW(
                    WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOREDIRECTIONBITMAP,
                    w!("LoopPaperLock"),
                    w!("LoopPaper lock screen"),
                    WS_POPUP,
                    r.left,
                    r.top,
                    w,
                    h,
                    HWND::default(),
                    HMENU::default(),
                    hinst,
                    None,
                ) else {
                    continue;
                };
                if let Err(e) = engine.add_scene(hwnd, w, h) {
                    logf!("Lock screen composition failed: {e}");
                    let _ = DestroyWindow(hwnd);
                    continue;
                }
                let clock = match engine.gfx.dcomp.CreateSurface(
                    w as u32,
                    h as u32,
                    DXGI_FORMAT_B8G8R8A8_UNORM,
                    DXGI_ALPHA_MODE_PREMULTIPLIED,
                ) {
                    Ok(s) => s,
                    Err(_) => {
                        engine.remove_scene(hwnd);
                        let _ = DestroyWindow(hwnd);
                        continue;
                    }
                };
                let _ = engine.add_layer(hwnd, &clock, None);
                if let Ok(hint) = draw_hint(engine, w, h, require_password) {
                    let _ = engine.add_layer(hwnd, &hint, Some(4.0));
                }
                self.screens.push(Screen { hwnd, clock, w, h });
                let _ = ShowWindow(hwnd, if m.primary { SW_SHOW } else { SW_SHOWNOACTIVATE });
            }
            if let Some(first) = self.screens.first() {
                let _ = SetForegroundWindow(first.hwnd);
            }
            self.redraw_clocks(engine);
            self.shown_at = Some(Instant::now());
            self.reset_baseline();
            SetTimer(host, TIMER_OVERLAY_INPUT, 100, None);
        }
        logf!("Video lock screen shown on {} screen(s)", self.screens.len());
    }

    pub fn close(&mut self, engine: &mut Engine) {
        unsafe {
            let _ = KillTimer(self.host, TIMER_OVERLAY_INPUT);
            let _ = KillTimer(self.host, TIMER_OVERLAY_CLOCK);
            let _ = KillTimer(self.host, TIMER_OVERLAY_CLOSE);
        }
        for s in self.screens.drain(..) {
            engine.remove_scene(s.hwnd);
            unsafe {
                let _ = DestroyWindow(s.hwnd);
            }
        }
        self.shown_at = None;
        self.handing_over = false;
    }

    fn reset_baseline(&mut self) {
        self.baseline_input = last_input();
        unsafe {
            let _ = GetCursorPos(&mut self.baseline_cursor);
        }
    }

    fn in_grace(&self) -> bool {
        self.shown_at.map(|t| t.elapsed().as_millis() < 1200).unwrap_or(true)
    }

    /// Polled every 100 ms while shown. Returns true when the user came back.
    pub fn check_input(&mut self) -> bool {
        if self.handing_over || !self.is_shown() {
            return false;
        }
        if self.in_grace() {
            self.reset_baseline(); // ignore releasing the shortcut keys
            return false;
        }
        if last_input() == self.baseline_input {
            return false;
        }
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p);
        }
        let (dx, dy) = ((p.x - self.baseline_cursor.x).abs(), (p.y - self.baseline_cursor.y).abs());
        if (dx == 0 && dy == 0) || dx > 12 || dy > 12 {
            true // key press / click, or a real mouse move
        } else {
            self.reset_baseline(); // tiny mouse jitter
            false
        }
    }

    /// The user is back: hand over to the real Windows lock screen (or just close).
    pub fn dismiss(&mut self, engine: &mut Engine) {
        if self.handing_over || !self.is_shown() || self.in_grace() {
            return;
        }
        if self.require_password {
            self.handing_over = true;
            logf!("Handing over to the Windows lock screen");
            unsafe {
                // Lock first and close afterwards, so the desktop never flashes in between.
                let _ = LockWorkStation();
                SetTimer(self.host, TIMER_OVERLAY_CLOSE, 1500, None);
            }
        } else {
            self.close(engine);
        }
    }

    pub fn redraw_clocks(&mut self, engine: &Engine) {
        let t = unsafe { GetLocalTime() };
        let hour12 = !uses_24h();
        let (hh, suffix) = if hour12 {
            let h = if t.wHour % 12 == 0 { 12 } else { t.wHour % 12 };
            (h, "")
        } else {
            (t.wHour, "")
        };
        let time = format!("{}:{:02}{}", hh, t.wMinute, suffix);
        let date = format!(
            "{}, {} {}",
            ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"][t.wDayOfWeek as usize % 7],
            t.wDay,
            [
                "January", "February", "March", "April", "May", "June", "July", "August", "September",
                "October", "November", "December"
            ][(t.wMonth as usize + 11) % 12]
        );
        for s in &self.screens {
            if let Err(e) = draw_clock(engine, &s.clock, s.w, s.h, &time, &date) {
                logf!("Clock draw failed: {e}");
            }
        }
        engine.commit();
        // Wake up again exactly when the minute changes (one wake-up per minute).
        let ms = ((60 - t.wSecond as u32) * 1000).saturating_sub(t.wMilliseconds as u32).max(200);
        unsafe {
            SetTimer(self.host, TIMER_OVERLAY_CLOCK, ms + 30, None);
        }
    }
}

fn uses_24h() -> bool {
    let mut buf = [0u16; 32];
    let n = unsafe { GetLocaleInfoEx(windows::core::PCWSTR::null(), LOCALE_STIMEFORMAT, Some(&mut buf)) };
    let fmt = String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1).min(buf.len())]);
    fmt.contains('H')
}

fn text_format(engine: &Engine, size: f32, weight: DWRITE_FONT_WEIGHT) -> Result<IDWriteTextFormat> {
    unsafe {
        let f = engine.gfx.dwrite.CreateTextFormat(
            &HSTRING::from("Segoe UI Variable Display"),
            None,
            weight,
            DWRITE_FONT_STYLE_NORMAL,
            DWRITE_FONT_STRETCH_NORMAL,
            size,
            &HSTRING::from("en-us"),
        )?;
        Ok(f)
    }
}

fn shadowed_text(dc: &ID2D1DeviceContext, text: &str, fmt: &IDWriteTextFormat, rect: D2D_RECT_F, shadow: f32) -> Result<()> {
    unsafe {
        let wtext: Vec<u16> = text.encode_utf16().collect();
        let dark = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.35 }, None)?;
        let white = dc.CreateSolidColorBrush(&D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 }, None)?;
        let r2 = D2D_RECT_F { left: rect.left, top: rect.top + shadow, right: rect.right, bottom: rect.bottom + shadow };
        dc.DrawText(&wtext, fmt, &r2, &dark, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
        dc.DrawText(&wtext, fmt, &rect, &white, D2D1_DRAW_TEXT_OPTIONS_NONE, DWRITE_MEASURING_MODE_NATURAL);
    }
    Ok(())
}

fn draw_clock(engine: &Engine, surface: &IDCompositionSurface, w: i32, h: i32, time: &str, date: &str) -> Result<()> {
    let (wf, hf) = (w as f32, h as f32);
    let time_fmt = text_format(engine, hf * 0.12, DWRITE_FONT_WEIGHT_SEMI_BOLD)?;
    let date_fmt = text_format(engine, hf * 0.032, DWRITE_FONT_WEIGHT_NORMAL)?;
    engine.gfx.draw(surface, |dc| unsafe {
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        // Soft shade at the bottom so the clock stays readable on bright frames.
        let stops = [
            D2D1_GRADIENT_STOP { position: 0.0, color: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 } },
            D2D1_GRADIENT_STOP { position: 1.0, color: D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.55 } },
        ];
        let rt: ID2D1RenderTarget = dc.cast()?;
        let coll = rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)?;
        let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: D2D_POINT_2F { x: 0.0, y: hf * 0.45 },
            endPoint: D2D_POINT_2F { x: 0.0, y: hf },
        };
        let grad = rt.CreateLinearGradientBrush(&props, None, &coll)?;
        dc.FillRectangle(&D2D_RECT_F { left: 0.0, top: hf * 0.45, right: wf, bottom: hf }, &grad);

        let left = hf * 0.07;
        let date_top = hf - hf * 0.075 - hf * 0.045;
        let time_top = date_top - hf * 0.155;
        shadowed_text(dc, time, &time_fmt, D2D_RECT_F { left, top: time_top, right: wf, bottom: date_top + hf * 0.02 }, hf * 0.003)?;
        shadowed_text(dc, date, &date_fmt, D2D_RECT_F { left: left + hf * 0.004, top: date_top, right: wf, bottom: hf }, hf * 0.002)?;
        Ok(())
    })
}

fn draw_hint(engine: &Engine, w: i32, h: i32, password: bool) -> Result<IDCompositionSurface> {
    let (wf, hf) = (w as f32, h as f32);
    let fmt = text_format(engine, (hf * 0.017).max(12.0), DWRITE_FONT_WEIGHT_NORMAL)?;
    unsafe {
        fmt.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
    }
    let surface = unsafe {
        engine.gfx.dcomp.CreateSurface(w as u32, h as u32, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_ALPHA_MODE_PREMULTIPLIED)?
    };
    let text = if password {
        "Press any key or move the mouse to sign in"
    } else {
        "Press any key or move the mouse"
    };
    engine.gfx.draw(&surface, |dc| unsafe {
        dc.Clear(Some(&D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 }));
        shadowed_text(dc, text, &fmt, D2D_RECT_F { left: 0.0, top: hf * 0.93, right: wf, bottom: hf }, 1.5)
    })?;
    Ok(surface)
}
