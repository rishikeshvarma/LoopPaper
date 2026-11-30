//! Ties everything together: tray icon, timers, power/lock events, the library and settings.

use std::path::{Path, PathBuf};

use windows::core::{w, Result, HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::Com::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Power::*;
use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
use windows::Win32::System::RemoteDesktop::*;
use windows::Win32::System::SystemServices::*;
use windows::Win32::System::Threading::{GetCurrentProcess, GetCurrentProcessId};
use windows::Win32::UI::Controls::{LoadIconMetric, LIM_SMALL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::desktop::{self, Desktop};
use crate::engine::{pause, Engine, EngineEvent, TIMER_HOLD, TIMER_OUTRO, WM_APP_MEDIA};
use crate::logf;
use crate::overlay::{self, Overlay, TIMER_OVERLAY_CLOCK, TIMER_OVERLAY_CLOSE, TIMER_OVERLAY_INPUT, WM_APP_OVERLAY_INPUT};
use crate::settings::{Item, Settings};
use crate::store;
use crate::system;
use crate::ui::{self, Ui};
use crate::util::*;

pub const WM_APP_TRAY: u32 = WM_APP + 2;
pub const WM_APP_JOB: u32 = WM_APP + 3;
pub const WM_APP_SHOW: u32 = WM_APP + 4;
pub const WM_APP_QUIT: u32 = WM_APP + 6;
pub const COPYDATA_ADD: usize = 0x4C50_4144;

const TIMER_HOUSEKEEP: usize = 1;
const TIMER_REATTACH: usize = 2;
const TIMER_TRIM: usize = 3;
const TIMER_UPDATE: usize = 4;
const NIN_BALLOONUSERCLICK: u32 = WM_USER + 5;
const HOTKEY_LOCK: i32 = 1;

const MENU_OPEN: u32 = 1;
const MENU_PAUSE: u32 = 2;
const MENU_LOCK: u32 = 3;
const MENU_EXIT: u32 = 4;
const MENU_UPDATE: u32 = 5;

/// What clicking the current tray notification does.
#[derive(Clone)]
enum BalloonAction {
    Nothing,
    InstallUpdate,
    OpenPage(String),
}

pub type Job = Box<dyn FnOnce(&mut App) + Send>;

static mut APP: *mut App = std::ptr::null_mut();

/// The single app object (only touched on the UI thread).
pub fn app() -> Option<&'static mut App> {
    unsafe {
        let p = APP;
        if p.is_null() {
            None
        } else {
            Some(&mut *p)
        }
    }
}

/// Runs `work` on a short-lived background thread, then `done` back on the UI thread.
pub fn run_bg<R: Send + 'static>(
    host: HWND,
    work: impl FnOnce() -> R + Send + 'static,
    done: impl FnOnce(&mut App, R) + Send + 'static,
) {
    let h = SendHwnd::of(host);
    let _ = std::thread::Builder::new().stack_size(1024 * 1024).spawn(move || {
        system::com_init_mta();
        let r = work();
        let job: Job = Box::new(move |app| done(app, r));
        let ptr = Box::into_raw(Box::new(job));
        h.post(WM_APP_JOB, 0, ptr as isize);
    });
}

pub struct Args {
    pub first_run: bool,
    pub show: bool,
    pub add: Option<(String, Option<String>)>,
    /// Run in place without registering anything (no start-up entry).
    pub portable: bool,
    /// Just updated itself (started by the new version's installer).
    pub updated: bool,
}

pub struct App {
    pub paths: Paths,
    pub settings: Settings,
    pub host: HWND,
    pub engine: Engine,
    desktop: Desktop,
    overlay: Overlay,
    ui: Option<Ui>,
    taskbar_created: u32,
    locked: bool,
    display_off: bool,
    on_battery: bool,
    battery_saver: bool,
    hotkey_ok: bool,
    busy: bool,
    snapshot_pending: bool,
    /// (newly added item, item to go back to if Windows can't play the new one)
    pending_new: Option<(String, String)>,
    attach_tries: u32,
    power_regs: Vec<HPOWERNOTIFY>,
    /// A newer version, downloaded and verified: (version, path of the new exe).
    staged_update: Option<(String, PathBuf)>,
    update_checking: bool,
    balloon: BalloonAction,
}

pub fn ui_hwnd() -> Option<HWND> {
    app().and_then(|a| a.ui.as_ref().map(|u| u.hwnd))
}

impl App {
    pub fn start(paths: Paths, args: &Args) -> Result<()> {
        let mut settings = Settings::load(&paths.settings);
        ensure_builtin(&paths, &mut settings);

        unsafe {
            let hinst = GetModuleHandleW(None)?;
            let class = HSTRING::from(paths.window_class());
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(host_proc),
                hInstance: hinst.into(),
                lpszClassName: PCWSTR(class.as_ptr()),
                ..Default::default()
            };
            RegisterClassExW(&wc);
            let host = CreateWindowExW(
                WS_EX_TOOLWINDOW,
                &class,
                w!("LoopPaper"),
                WS_POPUP,
                0,
                0,
                0,
                0,
                HWND::default(),
                HMENU::default(),
                hinst,
                None,
            )?;
            desktop::register_class();
            overlay::register_class(host);
            ui::register_class(Some(settings_proc));

            let engine = Engine::new(host)?;
            let app = Box::new(App {
                paths,
                settings,
                host,
                engine,
                desktop: Desktop::default(),
                overlay: Overlay::default(),
                ui: None,
                taskbar_created: RegisterWindowMessageW(w!("TaskbarCreated")),
                locked: false,
                display_off: false,
                on_battery: false,
                battery_saver: false,
                hotkey_ok: false,
                busy: false,
                snapshot_pending: false,
                pending_new: None,
                attach_tries: 0,
                power_regs: Vec::new(),
                staged_update: None,
                update_checking: false,
                balloon: BalloonAction::Nothing,
            });
            APP = Box::into_raw(app);
        }
        let a = app().unwrap();
        a.init(args);
        Ok(())
    }

    fn init(&mut self, args: &Args) {
        unsafe {
            self.hotkey_ok =
                RegisterHotKey(self.host, HOTKEY_LOCK, MOD_CONTROL | MOD_ALT | MOD_NOREPEAT, 'L' as u32).is_ok();
            let _ = WTSRegisterSessionNotification(self.host, NOTIFY_FOR_THIS_SESSION);
            for guid in [&GUID_CONSOLE_DISPLAY_STATE, &GUID_ACDC_POWER_SOURCE, &GUID_POWER_SAVING_STATUS] {
                if let Ok(h) = RegisterPowerSettingNotification(HANDLE(self.host.0), guid, DEVICE_NOTIFY_WINDOW_HANDLE) {
                    self.power_regs.push(h);
                }
            }
        }
        self.add_tray();
        let fresh = !self.settings.setup_asked;
        if self.paths.packaged {
            self.offer_move_from_download();
        }
        self.ask_setup_once();
        self.try_attach();
        self.load_current();
        self.housekeeping_timer(true);
        if !args.portable {
            self.apply_autostart(false);
        }
        if args.first_run || args.show {
            self.show_settings();
        }
        if args.first_run || (self.paths.packaged && fresh) {
            self.notify("LoopPaper is running", "Your video wallpaper lives here in the tray. Click the icon for settings.");
        }
        if let Some((video, image)) = &args.add {
            self.show_settings();
            self.add_videos(vec![video.clone()], image.clone());
        }
        if args.updated {
            self.notify("LoopPaper was updated", &format!("You're now on version {}.", env!("CARGO_PKG_VERSION")));
        }
        // First update check a minute after start-up (if the user turned it on).
        self.schedule_update_check(60_000);
    }

    // ------------------------------------------------------------ updates (downloaded version only)

    fn updates_enabled(&self) -> bool {
        self.settings.check_updates && !self.paths.packaged
    }

    /// Checks at most about once a day: waits `min_delay_ms`, or longer if the last check was recent.
    fn schedule_update_check(&self, min_delay_ms: u64) {
        unsafe {
            let _ = KillTimer(self.host, TIMER_UPDATE);
        }
        if !self.updates_enabled() {
            return;
        }
        let now = unix_now();
        let day = 24 * 3600;
        let since = now.saturating_sub(self.settings.last_update_check);
        let wait_ms = if since >= day { min_delay_ms } else { ((day - since) * 1000).max(min_delay_ms) };
        unsafe {
            // Generous tolerance: Windows can fold this wake-up into others.
            SetCoalescableTimer(self.host, TIMER_UPDATE, wait_ms.min(0x7FFF_FFFF) as u32, None, 60_000);
        }
    }

    fn check_for_updates(&mut self) {
        unsafe {
            let _ = KillTimer(self.host, TIMER_UPDATE);
        }
        if !self.updates_enabled() || self.update_checking {
            return;
        }
        self.update_checking = true;
        let dir = self.paths.data.join("Update");
        run_bg(
            self.host,
            move || -> std::result::Result<Option<(crate::update::Release, Option<PathBuf>, String)>, String> {
                let rel = crate::update::fetch_latest()?;
                if rel.version <= crate::update::current_version() {
                    return Ok(None);
                }
                let (path, why_not) = match crate::update::download_verified(&rel, &dir) {
                    Ok(p) => (Some(p), String::new()),
                    Err(e) => (None, e),
                };
                Ok(Some((rel, path, why_not)))
            },
            |app, r| {
                app.update_checking = false;
                app.settings.last_update_check = unix_now();
                match r {
                    Ok(None) => logf!("Update check: up to date ({})", crate::update::fmt(crate::update::current_version())),
                    Ok(Some((rel, path, why_not))) => {
                        let v = crate::update::fmt(rel.version);
                        let first_time = app.settings.update_notified != v;
                        app.settings.update_notified = v.clone();
                        match path {
                            Some(p) => {
                                logf!("Update {v} downloaded and verified: {}", p.display());
                                app.staged_update = Some((v.clone(), p));
                                if let Some(ui) = &app.ui {
                                    ui.set_update(Some(&v));
                                }
                                if first_time {
                                    app.notify_with(
                                        &format!("LoopPaper {v} is ready"),
                                        "Click here to update. It takes a few seconds and keeps your videos and settings.",
                                        BalloonAction::InstallUpdate,
                                    );
                                }
                            }
                            None => {
                                logf!("Update {v} found but not downloaded: {why_not}");
                                if first_time {
                                    app.notify_with(
                                        &format!("LoopPaper {v} is available"),
                                        "Click here to open the download page.",
                                        BalloonAction::OpenPage(rel.page),
                                    );
                                }
                            }
                        }
                    }
                    Err(e) => logf!("Update check failed: {e}"),
                }
                app.save();
                app.schedule_update_check(60_000);
            },
        );
    }

    /// Runs the downloaded new version; its installer closes this copy, replaces it and restarts.
    fn install_update(&mut self) {
        let Some((v, path)) = self.staged_update.clone() else { return };
        if self.paths.dev {
            logf!("Test mode: would install update {v} by running {} --update", path.display());
            system::message_box(ui_hwnd().unwrap_or_default(), &format!("Test mode: would now install {v}."), "LoopPaper", MB_OK);
            return;
        }
        logf!("Installing update {v}");
        if std::process::Command::new(&path).arg("--update").spawn().is_err() {
            self.notify("LoopPaper", "Couldn't start the update. Please download it from the LoopPaper website.");
        }
    }

    /// LoopPaper never changes Windows settings without telling the user first.
    fn ask_setup_once(&mut self) {
        if self.settings.setup_asked {
            return;
        }
        let answer = system::message_box(
            HWND::default(),
            "LoopPaper will start automatically when you sign in. You can turn this off in its settings.\n\n\
             Should LoopPaper also set your Windows lock screen picture and desktop background to match \
             your video wallpaper?\n\n\
             Your current pictures are saved first and put back if you uninstall LoopPaper.",
            "Welcome to LoopPaper",
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND | MB_TOPMOST,
        );
        let yes = answer == IDYES;
        self.settings.sync_lock_screen = yes;
        self.settings.sync_desktop_background = yes;
        self.settings.setup_asked = true;
        self.save();
        logf!("Setup answered: match lock screen and background = {yes}");
    }

    /// Start with Windows: the Store version uses its startup task, the download uses the Run key.
    fn apply_autostart(&mut self, user_asked: bool) {
        if self.paths.dev {
            return;
        }
        let on = self.settings.start_with_windows;
        if !self.paths.packaged {
            if let Ok(exe) = std::env::current_exe() {
                system::set_autostart(on, &exe);
            }
            return;
        }
        run_bg(self.host, move || store::set_startup(on), move |app, r| {
            let blocked = match r {
                Ok(store::StartupResult::BlockedByUser) => Some("You turned off LoopPaper's start-up in Windows. To turn it back on, open Settings > Apps > Startup and switch LoopPaper on."),
                Ok(store::StartupResult::BlockedByPolicy) => Some("Your organization's settings don't allow LoopPaper to start with Windows."),
                Ok(_) => None,
                Err(e) => {
                    logf!("Startup task: {e}");
                    None
                }
            };
            if let (true, Some(msg)) = (on, blocked) {
                app.settings.start_with_windows = false;
                app.save();
                app.refresh_ui();
                if user_asked {
                    let owner = ui_hwnd().unwrap_or_default();
                    system::message_box(owner, msg, "LoopPaper", MB_OK | MB_ICONINFORMATION);
                }
            }
        });
    }

    /// Store version: if the downloadable version is also installed, offer to bring its videos and
    /// settings over and remove it (otherwise both would run). Its own uninstaller puts the user's
    /// original pictures back, so this version then backs up the real originals.
    fn offer_move_from_download(&mut self) {
        if self.settings.move_asked {
            return;
        }
        let Some(cmd) = system::download_version_uninstall_command() else { return };
        let answer = system::message_box(
            HWND::default(),
            "The downloaded version of LoopPaper is also installed on this PC.\n\n\
             Move your videos and settings to this Microsoft Store version and remove the old one? \
             (Recommended: otherwise both versions would run.)",
            "LoopPaper",
            MB_YESNO | MB_ICONQUESTION | MB_SETFOREGROUND,
        );
        self.settings.move_asked = true;
        self.save();
        if answer != IDYES {
            return;
        }

        let old_dir = Paths::download_version_dir();
        let old = Settings::load(&old_dir.join("settings.ini"));
        let old_lib = old_dir.join("Library");
        let new_lib = self.paths.library.clone();
        let mut moved = 0;
        for item in &old.items {
            let Some(src_dir) = Path::new(&item.video).parent() else { continue };
            if !src_dir.starts_with(&old_lib) || !Path::new(&item.video).exists() {
                continue;
            }
            // The old built-in wallpaper becomes a normal library item next to the Store one.
            let id = if item.builtin { format!("download-{}", item.id) } else { item.id.clone() };
            let dest_dir = new_lib.join(&id);
            if copy_dir(src_dir, &dest_dir).is_err() {
                continue;
            }
            let remap = |p: &str| -> String {
                if p.is_empty() {
                    return String::new();
                }
                Path::new(p).file_name().map(|f| path_str(&dest_dir.join(f))).unwrap_or_default()
            };
            if self.settings.items.iter().any(|i| i.id == id) {
                continue;
            }
            self.settings.items.push(Item {
                id: id.clone(),
                name: item.name.clone(),
                video: remap(&item.video),
                image: remap(&item.image),
                snapshot: remap(&item.snapshot),
                builtin: false,
            });
            if old.current == item.id {
                self.settings.current = id;
            }
            moved += 1;
        }
        // Keep the old preferences (but not its backups: its uninstaller restores the originals).
        let s = &mut self.settings;
        s.fade_secs = old.fade_secs;
        s.hold_secs = old.hold_secs;
        s.idle_lock_minutes = old.idle_lock_minutes;
        s.require_password = old.require_password;
        s.start_with_windows = old.start_with_windows;
        s.pause_fullscreen = old.pause_fullscreen;
        s.pause_maximized = old.pause_maximized;
        s.pause_on_battery = old.pause_on_battery;
        s.pause_battery_saver = old.pause_battery_saver;
        s.optimize_uploads = old.optimize_uploads;
        if old.setup_asked {
            s.setup_asked = true;
            s.sync_lock_screen = old.sync_lock_screen;
            s.sync_desktop_background = old.sync_desktop_background;
        }
        self.save();
        logf!("Moved {moved} wallpaper(s) from the downloaded version");

        // Run the old version's uninstaller (it asks to confirm) and wait for it.
        let exe = cmd.trim().trim_start_matches('"').split('"').next().unwrap_or_default().to_string();
        if let Ok(mut child) = std::process::Command::new(&exe).arg("--uninstall").spawn() {
            let started = std::time::Instant::now();
            while started.elapsed().as_secs() < 600 {
                if let Ok(Some(_)) = child.try_wait() {
                    break;
                }
                pump_messages();
                std::thread::sleep(std::time::Duration::from_millis(50));
            }
        }
    }

    // ------------------------------------------------------------ desktop attach

    fn try_attach(&mut self) {
        match self.desktop.attach(&mut self.engine) {
            Ok(true) => self.attach_tries = 0,
            _ => {
                // Explorer may still be starting (right after sign-in): retry shortly.
                self.attach_tries += 1;
                let delay = if self.attach_tries < 20 { 500 } else { 5000 };
                unsafe {
                    SetTimer(self.host, TIMER_REATTACH, delay, None);
                }
            }
        }
    }

    fn schedule_reattach(&self, ms: u32) {
        unsafe {
            SetTimer(self.host, TIMER_REATTACH, ms, None);
        }
    }

    // ------------------------------------------------------------ playback

    pub fn load_current(&mut self) {
        let Some(item) = self.settings.current_item().cloned() else { return };
        self.engine.fade_secs = self.settings.fade_secs;
        self.engine.hold_secs = self.settings.hold_secs;
        let image = if item.has_image() { item.image.clone() } else { String::new() };
        if let Err(e) = self.engine.load(&item.video, &image) {
            logf!("Could not start video: {e}");
            self.notify("LoopPaper", &format!("Could not start the video: {e}"));
        }
    }

    fn on_media(&mut self, event: u32, packed: isize) {
        match self.engine.on_media_event(event, packed) {
            EngineEvent::Ready => {
                self.pending_new = None;
                self.apply_pause_rules();
                self.sync_stills();
                unsafe {
                    SetTimer(self.host, TIMER_TRIM, 8000, None);
                }
            }
            EngineEvent::Failed(msg) => {
                let cur = self.settings.current.clone();
                if let Some((new_id, prev)) = self.pending_new.take() {
                    if new_id == cur {
                        let owner = ui_hwnd().unwrap_or_default();
                        system::message_box(
                            owner,
                            "Windows can't play this video on this PC.\n\nTry an MP4 file (H.264). Videos from phones and \
                             most websites work.",
                            "LoopPaper",
                            MB_OK | MB_ICONWARNING,
                        );
                        self.delete_item(&new_id);
                        self.settings.current = prev;
                        self.save();
                        self.load_current();
                        self.refresh_ui();
                        return;
                    }
                }
                self.notify("LoopPaper", &msg);
            }
            EngineEvent::None => {}
        }
    }

    pub fn toggle_user_pause(&mut self) {
        let on = self.engine.pause_mask() & pause::USER == 0;
        self.engine.set_pause(pause::USER, on);
        if let Some(ui) = &self.ui {
            ui.set_paused(on);
        }
    }

    fn apply_pause_rules(&mut self) {
        let (full, maxed) = if self.overlay.is_shown() { (false, false) } else { foreground_state() };
        let s = &self.settings;
        let rules = [
            (pause::FULLSCREEN, s.pause_fullscreen && full),
            (pause::MAXIMIZED, s.pause_maximized && maxed),
            (pause::BATTERY, s.pause_on_battery && self.on_battery),
            (pause::BATTERY_SAVER, s.pause_battery_saver && self.battery_saver),
            (pause::DISPLAY_OFF, self.display_off),
            (pause::LOCKED, self.locked),
        ];
        for (reason, on) in rules {
            self.engine.set_pause(reason, on);
        }
    }

    fn housekeeping_timer(&self, on: bool) {
        unsafe {
            if on {
                SetCoalescableTimer(self.host, TIMER_HOUSEKEEP, 2000, None, 500);
            } else {
                let _ = KillTimer(self.host, TIMER_HOUSEKEEP);
            }
        }
    }

    /// Every 2 s (batched by Windows with other wake-ups): pause rules, desktop watchdog, idle lock.
    fn housekeeping(&mut self) {
        if self.locked {
            return;
        }
        if !self.desktop.healthy() {
            logf!("Desktop changed (Explorer restart or monitors); re-attaching");
            self.try_attach();
        } else {
            self.desktop.ensure_z_order();
        }
        self.apply_pause_rules();

        let minutes = self.settings.idle_lock_minutes;
        if minutes > 0 && !self.overlay.is_shown() && !self.display_off {
            let mut lii = LASTINPUTINFO { cbSize: std::mem::size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
            unsafe {
                let _ = GetLastInputInfo(&mut lii);
            }
            let idle = unsafe { windows::Win32::System::SystemInformation::GetTickCount() }.wrapping_sub(lii.dwTime);
            if idle >= minutes * 60_000 {
                let (full, _) = foreground_state();
                if !full && !someone_needs_display() {
                    self.show_lock_overlay();
                }
            }
        }
    }

    // ------------------------------------------------------------ video lock screen

    pub fn show_lock_overlay(&mut self) {
        if self.locked || self.overlay.is_shown() {
            return;
        }
        // Test mode never really locks the PC.
        let pw = self.settings.require_password && !self.paths.dev;
        self.overlay.show(&mut self.engine, self.host, pw);
        self.apply_pause_rules(); // never paused for "full screen" by our own lock screen
        if !self.engine.is_ready() {
            self.load_current();
        }
    }

    fn on_session(&mut self, code: u32) {
        match code {
            WTS_SESSION_LOCK => {
                logf!("Session locked");
                self.locked = true;
                self.overlay.close(&mut self.engine);
                self.apply_pause_rules();
                self.housekeeping_timer(false);
            }
            WTS_SESSION_UNLOCK => {
                logf!("Session unlocked");
                self.locked = false;
                // Start from the end image (= the lock screen picture) and fade into the video.
                self.engine.restart_from_image();
                self.apply_pause_rules();
                self.housekeeping_timer(true);
                if !self.desktop.healthy() {
                    self.try_attach();
                }
            }
            _ => {}
        }
    }

    fn on_power(&mut self, wp: WPARAM, lp: LPARAM) {
        if wp.0 as u32 == PBT_POWERSETTINGCHANGE && lp.0 != 0 {
            unsafe {
                let ps = &*(lp.0 as *const POWERBROADCAST_SETTING);
                let value = if ps.DataLength >= 4 { *(ps.Data.as_ptr() as *const u32) } else { 0 };
                if ps.PowerSetting == GUID_CONSOLE_DISPLAY_STATE {
                    self.display_off = value == 0;
                } else if ps.PowerSetting == GUID_ACDC_POWER_SOURCE {
                    self.on_battery = value != 0;
                } else if ps.PowerSetting == GUID_POWER_SAVING_STATUS {
                    self.battery_saver = value != 0;
                }
            }
            self.apply_pause_rules();
        } else if wp.0 as u32 == PBT_APMRESUMEAUTOMATIC {
            self.schedule_reattach(1500);
        }
    }

    // ------------------------------------------------------------ lock screen & desktop pictures

    /// Puts the current wallpaper's still picture on the Windows lock screen and desktop background.
    pub fn sync_stills(&mut self) {
        if self.paths.dev {
            logf!("Test mode: not changing the Windows lock screen or desktop background");
            return;
        }
        if !self.settings.sync_lock_screen && !self.settings.sync_desktop_background {
            return;
        }
        let Some(item) = self.settings.current_item().cloned() else { return };
        let Some(still) = item.still() else {
            // No end image: grab a frame of the video first.
            if self.snapshot_pending {
                return;
            }
            self.snapshot_pending = true;
            let id = item.id.clone();
            let video = item.video.clone();
            let out = Path::new(&item.video).with_file_name("snapshot.png");
            run_bg(
                self.host,
                move || system::video_snapshot(&video, &out).map(|_| path_str(&out)).map_err(|e| e.to_string()),
                move |app, r| {
                    app.snapshot_pending = false;
                    match r {
                        Ok(p) => {
                            if let Some(it) = app.settings.item_mut(&id) {
                                it.snapshot = p;
                            }
                            app.save();
                            app.sync_stills();
                        }
                        Err(e) => logf!("Snapshot failed: {e}"),
                    }
                },
            );
            return;
        };
        let mtime = std::fs::metadata(&still)
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let key = format!("{still}|{mtime}");
        let do_lock = self.settings.sync_lock_screen && self.settings.applied_lock_key != key;
        let do_desk = self.settings.sync_desktop_background && self.settings.applied_desktop_key != key;
        if !do_lock && !do_desk {
            return;
        }
        let backup_lock = do_lock && !self.settings.lock_backed_up;
        let backup_desk = do_desk && !self.settings.wallpaper_backed_up;
        let dir = self.paths.backup.clone();
        run_bg(
            self.host,
            move || {
                let lb = if backup_lock { Some(system::backup_lock_screen(&dir).unwrap_or_default()) } else { None };
                let wb = if backup_desk { Some(system::backup_wallpaper(&dir)) } else { None };
                let lr = if do_lock { system::set_lock_screen(&still).map_err(|e| e.to_string()) } else { Ok(()) };
                let dr = if do_desk { system::set_wallpaper(&still, system::POS_FILL).map_err(|e| e.to_string()) } else { Ok(()) };
                (lb, wb, lr, dr)
            },
            move |app, (lb, wb, lr, dr)| {
                let s = &mut app.settings;
                if let Some(p) = lb {
                    s.lock_backed_up = true;
                    s.original_lock = p;
                }
                if let Some(b) = wb {
                    s.wallpaper_backed_up = true;
                    s.original_wallpaper = b.file;
                    s.original_wallpaper_style = b.style;
                    s.original_tile = b.tile;
                }
                match lr {
                    Ok(()) if do_lock => s.applied_lock_key = key.clone(),
                    Err(e) => logf!("Lock screen picture failed: {e}"),
                    _ => {}
                }
                match dr {
                    Ok(()) if do_desk => s.applied_desktop_key = key.clone(),
                    Err(e) => logf!("Desktop background failed: {e}"),
                    _ => {}
                }
                app.save();
                app.desktop.ensure_z_order();
            },
        );
    }

    fn restore_lock_picture(&mut self) {
        if self.paths.dev || !self.settings.lock_backed_up {
            return;
        }
        let s = self.settings.clone();
        run_bg(self.host, move || system::restore_lock_screen(&s), |app, _| {
            app.settings.lock_backed_up = false;
            app.settings.applied_lock_key.clear();
            app.save();
        });
    }

    fn restore_desktop_picture(&mut self) {
        if self.paths.dev || !self.settings.wallpaper_backed_up {
            return;
        }
        let s = self.settings.clone();
        run_bg(self.host, move || system::restore_wallpaper(&s), |app, _| {
            app.settings.wallpaper_backed_up = false;
            app.settings.applied_desktop_key.clear();
            app.save();
        });
    }

    // ------------------------------------------------------------ library

    pub fn save(&self) {
        self.settings.save(&self.paths.settings);
    }

    fn refresh_ui(&self) {
        if let Some(ui) = &self.ui {
            ui.refresh(&self.settings, self.engine.pause_mask() & pause::USER != 0);
        }
    }

    fn status(&self, text: &str) {
        if let Some(ui) = &self.ui {
            ui.set_status(text);
        }
    }

    fn set_current(&mut self, id: &str) {
        if self.settings.current == id {
            return;
        }
        self.settings.current = id.to_string();
        self.save();
        self.load_current();
        self.refresh_ui();
    }

    fn delete_item(&mut self, id: &str) {
        if let Some(pos) = self.settings.items.iter().position(|i| i.id == id) {
            let item = self.settings.items.remove(pos);
            if let Some(dir) = Path::new(&item.video).parent() {
                if dir.starts_with(&self.paths.library) {
                    let _ = std::fs::remove_dir_all(dir);
                }
            }
        }
    }

    fn biggest_screen() -> (u32, u32) {
        let mut b = (1920u32, 1080u32);
        for m in desktop::monitors() {
            let (w, h) = (m.rect.right.abs_diff(m.rect.left), m.rect.bottom.abs_diff(m.rect.top));
            if w * h > b.0 * b.1 {
                b = (w, h);
            }
        }
        b
    }

    /// Copies (and if useful shrinks) new videos into LoopPaper's library, on a background thread.
    pub fn add_videos(&mut self, files: Vec<String>, image: Option<String>) {
        if files.is_empty() || self.busy {
            return;
        }
        self.busy = true;
        let optimize = self.settings.optimize_uploads;
        self.status(if optimize { "Adding video... (shrinking it to your screen size)" } else { "Adding video..." });
        let lib = self.paths.library.clone();
        let screen = Self::biggest_screen();
        run_bg(
            self.host,
            move || {
                let mut added = Vec::new();
                for (n, f) in files.iter().enumerate() {
                    let img = if n == 0 { image.clone() } else { None };
                    match import_video(&lib, f, img.as_deref(), optimize, screen) {
                        Ok(item) => added.push(item),
                        Err(e) => logf!("Import of {f} failed: {e}"),
                    }
                }
                added
            },
            |app, added: Vec<Item>| {
                app.busy = false;
                if added.is_empty() {
                    app.status("Could not add that file.");
                    return;
                }
                let prev = app.settings.current.clone();
                let first = added[0].id.clone();
                let count = added.len();
                app.settings.items.extend(added);
                app.pending_new = Some((first.clone(), prev));
                app.settings.current = first;
                app.save();
                app.load_current();
                app.refresh_ui();
                app.status(&format!("Added {count} video{}.", if count == 1 { "" } else { "s" }));
            },
        );
    }

    fn set_end_image(&mut self, id: String, image: Option<String>) {
        let Some(item) = self.settings.items.iter().find(|i| i.id == id).cloned() else { return };
        let dir = Path::new(&item.video).parent().map(Path::to_path_buf).unwrap_or_default();
        run_bg(
            self.host,
            move || -> std::result::Result<String, String> {
                // Remove the old picture (if it lives in our library folder).
                if !item.image.is_empty() && Path::new(&item.image).starts_with(&dir) {
                    let _ = std::fs::remove_file(&item.image);
                }
                match image {
                    None => Ok(String::new()),
                    Some(src) => {
                        let ext = Path::new(&src).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or("png".into());
                        let dest = dir.join(format!("image_{}.{ext}", unique_id()));
                        std::fs::copy(&src, &dest).map_err(|e| e.to_string())?;
                        Ok(path_str(&dest))
                    }
                }
            },
            move |app, r| match r {
                Ok(path) => {
                    if let Some(it) = app.settings.item_mut(&id) {
                        it.image = path;
                    }
                    app.save();
                    if app.settings.current == id {
                        app.load_current();
                    }
                    app.refresh_ui();
                    app.status("End image updated.");
                }
                Err(e) => app.status(&format!("Could not use that image: {e}")),
            },
        );
    }

    // ------------------------------------------------------------ settings window

    pub fn show_settings(&mut self) {
        if let Some(ui) = &self.ui {
            unsafe {
                let _ = ShowWindow(ui.hwnd, SW_RESTORE);
                let _ = SetForegroundWindow(ui.hwnd);
            }
            return;
        }
        match Ui::create(&self.settings, self.engine.pause_mask() & pause::USER != 0, self.paths.dev, self.paths.packaged) {
            Ok(ui) => {
                ui.set_update(self.staged_update.as_ref().map(|(v, _)| v.as_str()));
                self.ui = Some(ui);
            }
            Err(e) => logf!("Settings window failed: {e}"),
        }
    }

    fn close_settings(&mut self) {
        if let Some(mut ui) = self.ui.take() {
            ui.destroy();
        }
        self.trim_memory();
    }

    fn on_command(&mut self, id: i32, code: u32) {
        let Some(ui) = self.ui.as_ref() else { return };
        let owner = ui.hwnd;
        let selected_id = ui.selected().and_then(|i| self.settings.items.get(i)).map(|i| i.id.clone());
        match id {
            ui::ID_LIST if code == 2 => {
                // double-click
                if let Some(sid) = selected_id {
                    self.set_current(&sid);
                }
            }
            ui::ID_USE => {
                if let Some(sid) = selected_id {
                    self.set_current(&sid);
                }
            }
            ui::ID_ADD => {
                let files = pick_files(owner, "Choose video(s) for your wallpaper", &[("Videos", VIDEO_EXTS), ("All files", "*.*")], true);
                if files.is_empty() {
                    return;
                }
                let mut image = None;
                if files.len() == 1 {
                    let r = system::message_box(
                        owner,
                        "Add a picture that fades in at the end of every loop?\n\nIt is also used for the Windows lock screen. \
                         (You can add or change it later.)",
                        "End image",
                        MB_YESNO | MB_ICONQUESTION,
                    );
                    if r == IDYES {
                        image = pick_files(owner, "Choose the end image", &[("Pictures", IMAGE_EXTS)], false).into_iter().next();
                    }
                }
                self.add_videos(files, image);
            }
            ui::ID_DELETE => {
                let Some(sid) = selected_id else { return };
                if self.settings.items.len() <= 1 {
                    system::message_box(owner, "Keep at least one wallpaper.", "LoopPaper", MB_OK | MB_ICONINFORMATION);
                    return;
                }
                let name = self.settings.items.iter().find(|i| i.id == sid).map(|i| i.name.clone()).unwrap_or_default();
                if system::message_box(owner, &format!("Delete \"{name}\" from LoopPaper?"), "LoopPaper", MB_YESNO | MB_ICONQUESTION) != IDYES {
                    return;
                }
                let was_current = self.settings.current_item().map(|i| i.id == sid).unwrap_or(false);
                self.delete_item(&sid);
                if was_current {
                    self.settings.current = self.settings.items[0].id.clone();
                    self.load_current();
                }
                self.save();
                self.refresh_ui();
            }
            ui::ID_SETIMG => {
                let Some(sid) = selected_id else { return };
                if let Some(img) = pick_files(owner, "Choose the end image", &[("Pictures", IMAGE_EXTS)], false).into_iter().next() {
                    self.set_end_image(sid, Some(img));
                }
            }
            ui::ID_NOIMG => {
                if let Some(sid) = selected_id {
                    self.set_end_image(sid, None);
                }
            }
            ui::ID_IDLE if code == 1 => {
                self.settings.idle_lock_minutes = ui.idle_choice();
                self.save();
            }
            ui::ID_PASS | ui::ID_SYNCLOCK | ui::ID_SYNCDESK | ui::ID_AUTOSTART | ui::ID_OPTIMIZE | ui::ID_PFULL
            | ui::ID_PMAX | ui::ID_PBATT | ui::ID_PSAVER => {
                let on = ui.checked(id);
                let s = &mut self.settings;
                match id {
                    ui::ID_PASS => s.require_password = on,
                    ui::ID_SYNCLOCK => s.sync_lock_screen = on,
                    ui::ID_SYNCDESK => s.sync_desktop_background = on,
                    ui::ID_AUTOSTART => s.start_with_windows = on,
                    ui::ID_OPTIMIZE => s.optimize_uploads = on,
                    ui::ID_PFULL => s.pause_fullscreen = on,
                    ui::ID_PMAX => s.pause_maximized = on,
                    ui::ID_PBATT => s.pause_on_battery = on,
                    _ => s.pause_battery_saver = on,
                }
                self.save();
                match id {
                    ui::ID_SYNCLOCK if on => self.sync_stills(),
                    ui::ID_SYNCLOCK => self.restore_lock_picture(),
                    ui::ID_SYNCDESK if on => self.sync_stills(),
                    ui::ID_SYNCDESK => self.restore_desktop_picture(),
                    ui::ID_AUTOSTART => self.apply_autostart(true),
                    _ => self.apply_pause_rules(),
                }
            }
            ui::ID_UPDATES if !self.paths.packaged => {
                self.settings.check_updates = ui.checked(id);
                self.save();
                if self.settings.check_updates {
                    // Check right away the first time it's switched on.
                    self.settings.last_update_check = 0;
                    self.schedule_update_check(2_000);
                } else {
                    self.schedule_update_check(0); // cancels the timer
                }
            }
            ui::ID_INSTALL_UPDATE => self.install_update(),
            ui::ID_LOCKNOW => self.show_lock_overlay(),
            ui::ID_PAUSE => self.toggle_user_pause(),
            ui::ID_UNINSTALL => {
                if self.paths.dev {
                    system::message_box(owner, "Uninstall is not available in test mode.", "LoopPaper", MB_OK);
                    return;
                }
                if self.paths.packaged {
                    // Store apps are removed by Windows, which can't run LoopPaper's own clean-up,
                    // so offer to put the original pictures back first.
                    if self.settings.lock_backed_up || self.settings.wallpaper_backed_up {
                        let r = system::message_box(
                            owner,
                            "Before you uninstall: put your previous desktop background and lock screen picture back?",
                            "Uninstall LoopPaper",
                            MB_YESNOCANCEL | MB_ICONQUESTION,
                        );
                        if r == IDCANCEL {
                            return;
                        }
                        if r == IDYES {
                            self.settings.sync_lock_screen = false;
                            self.settings.sync_desktop_background = false;
                            self.save();
                            self.restore_lock_picture();
                            self.restore_desktop_picture();
                            self.refresh_ui();
                        }
                    }
                    system::message_box(
                        owner,
                        "Windows Settings will open on Installed apps. Find LoopPaper in the list, click the ... button next to it and choose Uninstall.",
                        "Uninstall LoopPaper",
                        MB_OK | MB_ICONINFORMATION,
                    );
                    store::open_installed_apps();
                    return;
                }
                if let Ok(exe) = std::env::current_exe() {
                    let _ = std::process::Command::new(exe).arg("--uninstall").spawn();
                }
            }
            ui::ID_CLOSE => self.close_settings(),
            _ => {}
        }
    }

    fn on_slider(&mut self) {
        let Some(ui) = &self.ui else { return };
        self.settings.fade_secs = ui.slider(ui::ID_FADE) as f64 / 10.0;
        self.settings.hold_secs = ui.slider(ui::ID_HOLD) as f64 / 10.0;
        ui.update_slider_labels(self.settings.fade_secs, self.settings.hold_secs);
        self.engine.fade_secs = self.settings.fade_secs;
        self.engine.hold_secs = self.settings.hold_secs;
        self.save();
    }

    fn on_drop(&mut self, drop: HDROP) {
        let mut videos = Vec::new();
        let mut images = Vec::new();
        unsafe {
            let n = DragQueryFileW(drop, u32::MAX, None);
            for i in 0..n {
                let mut buf = [0u16; 1024];
                let len = DragQueryFileW(drop, i, Some(&mut buf));
                let p = String::from_utf16_lossy(&buf[..len as usize]);
                let ext = Path::new(&p).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default();
                if IMAGE_EXTS.contains(&format!("*.{ext}")) {
                    images.push(p);
                } else {
                    videos.push(p);
                }
            }
            DragFinish(drop);
        }
        if !videos.is_empty() {
            self.add_videos(videos, images.into_iter().next());
        } else if let Some(img) = images.into_iter().next() {
            let sel = self.ui.as_ref().and_then(|u| u.selected()).and_then(|i| self.settings.items.get(i)).map(|i| i.id.clone());
            if let Some(sid) = sel {
                self.set_end_image(sid, Some(img));
            }
        }
    }

    // ------------------------------------------------------------ tray

    fn tray_data(&self) -> NOTIFYICONDATAW {
        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: self.host,
            uID: 1,
            uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP,
            uCallbackMessage: WM_APP_TRAY,
            ..Default::default()
        };
        unsafe {
            let hinst = GetModuleHandleW(None).unwrap_or_default();
            nid.hIcon = LoadIconMetric(hinst, PCWSTR(1 as _), LIM_SMALL).unwrap_or_default();
        }
        copy_str(&mut nid.szTip, "LoopPaper video wallpaper");
        nid
    }

    fn add_tray(&mut self) {
        let nid = self.tray_data();
        unsafe {
            let _ = Shell_NotifyIconW(NIM_ADD, &nid);
        }
    }

    pub fn notify(&mut self, title: &str, text: &str) {
        self.notify_with(title, text, BalloonAction::Nothing);
    }

    fn notify_with(&mut self, title: &str, text: &str, on_click: BalloonAction) {
        self.balloon = on_click;
        let mut nid = self.tray_data();
        nid.uFlags |= NIF_INFO;
        copy_str(&mut nid.szInfoTitle, title);
        copy_str(&mut nid.szInfo, text);
        nid.dwInfoFlags = NIIF_INFO;
        unsafe {
            let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
        }
    }

    fn tray_menu(&mut self) {
        unsafe {
            let Ok(menu) = CreatePopupMenu() else { return };
            let paused = self.engine.pause_mask() & pause::USER != 0;
            let _ = AppendMenuW(menu, MF_STRING, MENU_OPEN as usize, w!("Open LoopPaper"));
            let _ = AppendMenuW(
                menu,
                MF_STRING,
                MENU_PAUSE as usize,
                if paused { w!("Resume wallpaper") } else { w!("Pause wallpaper") },
            );
            let lock_text = if self.hotkey_ok { "Show video lock screen\tCtrl+Alt+L" } else { "Show video lock screen" };
            let _ = AppendMenuW(menu, MF_STRING, MENU_LOCK as usize, &HSTRING::from(lock_text));
            if let Some((v, _)) = &self.staged_update {
                let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
                let _ = AppendMenuW(menu, MF_STRING, MENU_UPDATE as usize, &HSTRING::from(format!("Update to {v}")));
            }
            let _ = AppendMenuW(menu, MF_SEPARATOR, 0, None);
            let _ = AppendMenuW(menu, MF_STRING, MENU_EXIT as usize, w!("Exit"));
            let _ = SetMenuDefaultItem(menu, MENU_OPEN, 0);
            let mut pt = POINT::default();
            let _ = GetCursorPos(&mut pt);
            let _ = SetForegroundWindow(self.host);
            let cmd = TrackPopupMenu(menu, TPM_RIGHTBUTTON | TPM_RETURNCMD | TPM_NONOTIFY, pt.x, pt.y, 0, self.host, None);
            let _ = PostMessageW(self.host, WM_NULL, WPARAM(0), LPARAM(0));
            let _ = DestroyMenu(menu);
            match cmd.0 as u32 {
                MENU_OPEN => self.show_settings(),
                MENU_PAUSE => self.toggle_user_pause(),
                MENU_LOCK => self.show_lock_overlay(),
                MENU_UPDATE => self.install_update(),
                MENU_EXIT => self.quit(),
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------ memory & exit

    /// Give back memory only needed during start-up (decoder set-up, the settings window, ...).
    fn trim_memory(&self) {
        unsafe {
            let _ = EmptyWorkingSet(GetCurrentProcess());
        }
    }

    pub fn quit(&mut self) {
        logf!("Exiting");
        self.close_settings();
        self.overlay.close(&mut self.engine);
        self.desktop.detach(&mut self.engine);
        self.engine.shutdown();
        system::repaint_desktop();
        unsafe {
            let nid = self.tray_data();
            let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
            let _ = UnregisterHotKey(self.host, HOTKEY_LOCK);
            let _ = WTSUnRegisterSessionNotification(self.host);
            for h in self.power_regs.drain(..) {
                let _ = UnregisterPowerSettingNotification(h);
            }
            let _ = DestroyWindow(self.host);
        }
    }

    fn on_timer(&mut self, id: usize) {
        match id {
            TIMER_HOLD | TIMER_OUTRO => self.engine.on_timer(id),
            TIMER_HOUSEKEEP => self.housekeeping(),
            TIMER_REATTACH => {
                unsafe {
                    let _ = KillTimer(self.host, TIMER_REATTACH);
                }
                self.try_attach();
            }
            TIMER_TRIM => {
                unsafe {
                    let _ = KillTimer(self.host, TIMER_TRIM);
                }
                self.trim_memory();
            }
            TIMER_UPDATE => {
                let day = 24 * 3600;
                if unix_now().saturating_sub(self.settings.last_update_check) >= day - 600 {
                    self.check_for_updates();
                } else {
                    self.schedule_update_check(60_000);
                }
            }
            TIMER_OVERLAY_INPUT => {
                if self.overlay.check_input() {
                    self.overlay.dismiss(&mut self.engine);
                    self.apply_pause_rules();
                }
            }
            TIMER_OVERLAY_CLOCK => self.overlay.redraw_clocks(&self.engine),
            TIMER_OVERLAY_CLOSE => {
                self.overlay.close(&mut self.engine);
                self.apply_pause_rules();
            }
            _ => {}
        }
    }
}

// ---------------------------------------------------------------- window procedures

unsafe extern "system" fn host_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(a) = app() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    match msg {
        WM_APP_MEDIA => a.on_media(wp.0 as u32, lp.0),
        WM_TIMER => a.on_timer(wp.0),
        WM_APP_JOB => {
            let job = Box::from_raw(lp.0 as *mut Job);
            (job)(a);
        }
        WM_APP_TRAY => match lp.0 as u32 {
            WM_LBUTTONUP => a.show_settings(),
            WM_RBUTTONUP | WM_CONTEXTMENU => a.tray_menu(),
            NIN_BALLOONUSERCLICK => match std::mem::replace(&mut a.balloon, BalloonAction::Nothing) {
                BalloonAction::InstallUpdate => a.install_update(),
                BalloonAction::OpenPage(url) => {
                    let _ = std::process::Command::new("explorer.exe").arg(url).spawn();
                }
                BalloonAction::Nothing => a.show_settings(),
            },
            _ => {}
        },
        WM_APP_SHOW => a.show_settings(),
        WM_APP_QUIT => a.quit(),
        WM_APP_OVERLAY_INPUT => {
            a.overlay.dismiss(&mut a.engine);
            a.apply_pause_rules();
        }
        WM_HOTKEY if wp.0 as i32 == HOTKEY_LOCK => a.show_lock_overlay(),
        WM_WTSSESSION_CHANGE => a.on_session(wp.0 as u32),
        WM_POWERBROADCAST => {
            a.on_power(wp, lp);
            return LRESULT(1);
        }
        WM_DISPLAYCHANGE => a.schedule_reattach(800),
        WM_COPYDATA => {
            // "LoopPaper.exe --add video.mp4 [--image pic.png]" sent from a second launch.
            let cds = &*(lp.0 as *const COPYDATASTRUCT);
            if cds.dwData == COPYDATA_ADD && !cds.lpData.is_null() {
                let words = std::slice::from_raw_parts(cds.lpData as *const u16, cds.cbData as usize / 2);
                let text = String::from_utf16_lossy(words);
                let mut parts = text.split('\n');
                let video = parts.next().unwrap_or_default().to_string();
                let image = parts.next().filter(|s| !s.is_empty()).map(str::to_string);
                if !video.is_empty() {
                    a.show_settings();
                    a.add_videos(vec![video], image);
                }
            }
            return LRESULT(1);
        }
        WM_DESTROY => PostQuitMessage(0),
        m if m == a.taskbar_created && m != 0 => {
            // Explorer restarted: the tray icon and the desktop layer must be recreated.
            a.add_tray();
            a.schedule_reattach(1500);
        }
        _ => return DefWindowProcW(hwnd, msg, wp, lp),
    }
    LRESULT(0)
}

unsafe extern "system" fn settings_proc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let Some(a) = app() else { return DefWindowProcW(hwnd, msg, wp, lp) };
    if a.ui.as_ref().map(|u| u.hwnd != hwnd).unwrap_or(true) {
        return DefWindowProcW(hwnd, msg, wp, lp);
    }
    match msg {
        WM_COMMAND => {
            a.on_command((wp.0 & 0xFFFF) as i32, ((wp.0 >> 16) & 0xFFFF) as u32);
            LRESULT(0)
        }
        WM_HSCROLL => {
            a.on_slider();
            LRESULT(0)
        }
        WM_CTLCOLORSTATIC => {
            let hdc = HDC(wp.0 as _);
            SetBkMode(hdc, TRANSPARENT);
            let id = GetDlgCtrlID(HWND(lp.0 as _));
            if id == ui::ID_STATUS || id == ui::ID_INFO || id == ui::ID_SUB {
                SetTextColor(hdc, COLORREF(0x0070_6B6B));
            }
            LRESULT(GetSysColorBrush(COLOR_WINDOW).0 as isize)
        }
        WM_DROPFILES => {
            a.on_drop(HDROP(wp.0 as _));
            LRESULT(0)
        }
        WM_DPICHANGED => {
            let r = &*(lp.0 as *const RECT);
            let _ = SetWindowPos(hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE);
            if let Some(ui) = a.ui.as_mut() {
                ui.dpi = ((wp.0 >> 16) & 0xFFFF) as u32;
                ui.build();
            }
            a.refresh_ui();
            LRESULT(0)
        }
        WM_CLOSE => {
            a.close_settings();
            LRESULT(0)
        }
        _ => DefWindowProcW(hwnd, msg, wp, lp),
    }
}

// ---------------------------------------------------------------- helpers

const VIDEO_EXTS: &str = "*.mp4;*.m4v;*.mov;*.wmv;*.avi;*.mkv;*.webm;*.mpg;*.mpeg;*.ts;*.m2ts";
const IMAGE_EXTS: &str = "*.png;*.jpg;*.jpeg;*.bmp;*.gif;*.tif;*.tiff;*.webp";

fn copy_str<const N: usize>(dst: &mut [u16; N], s: &str) {
    for (i, c) in s.encode_utf16().take(N - 1).enumerate() {
        dst[i] = c;
    }
}

/// Copies a folder (files only, one level of sub-folders is enough for the library).
fn copy_dir(src: &Path, dst: &Path) -> std::io::Result<()> {
    std::fs::create_dir_all(dst)?;
    for entry in std::fs::read_dir(src)? {
        let entry = entry?;
        let target = dst.join(entry.file_name());
        if entry.file_type()?.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if !target.exists() {
            std::fs::copy(entry.path(), &target)?;
        }
    }
    Ok(())
}

/// Keeps windows responsive while waiting on something (e.g. another process).
fn pump_messages() {
    unsafe {
        let mut msg = MSG::default();
        while PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

fn unix_now() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn unique_id() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default();
    format!("{:x}", t.as_nanos() & 0xFFFF_FFFF_FFFF)
}

fn someone_needs_display() -> bool {
    let mut state: u32 = 0;
    let r = unsafe {
        CallNtPowerInformation(
            SystemExecutionState,
            None,
            0,
            Some(&mut state as *mut u32 as *mut _),
            4,
        )
    };
    r.is_ok() && state & ES_DISPLAY_REQUIRED.0 != 0
}

/// (a full-screen app is in front, the front window is maximized)
fn foreground_state() -> (bool, bool) {
    unsafe {
        let fg = GetForegroundWindow();
        if fg.is_invalid() {
            return (false, false);
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(fg, Some(&mut pid));
        if pid == GetCurrentProcessId() {
            return (false, false);
        }
        let mut buf = [0u16; 64];
        let n = GetClassNameW(fg, &mut buf);
        let class = String::from_utf16_lossy(&buf[..n.max(0) as usize]);
        if matches!(class.as_str(), "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd") {
            return (false, false);
        }
        let mut full = matches!(
            SHQueryUserNotificationState(),
            Ok(QUNS_BUSY) | Ok(QUNS_RUNNING_D3D_FULL_SCREEN) | Ok(QUNS_PRESENTATION_MODE)
        );
        if !full {
            let mut r = RECT::default();
            if GetWindowRect(fg, &mut r).is_ok() {
                let mon = MonitorFromWindow(fg, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO { cbSize: std::mem::size_of::<MONITORINFO>() as u32, ..Default::default() };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let m = mi.rcMonitor;
                    full = r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
                }
            }
        }
        (full, IsZoomed(fg).as_bool())
    }
}

fn pick_files(owner: HWND, title: &str, filters: &[(&str, &str)], multi: bool) -> Vec<String> {
    let mut out = Vec::new();
    unsafe {
        let Ok(dlg) = CoCreateInstance::<_, IFileOpenDialog>(&FileOpenDialog, None, CLSCTX_INPROC_SERVER) else { return out };
        let names: Vec<HSTRING> = filters.iter().map(|f| HSTRING::from(f.0)).collect();
        let specs_s: Vec<HSTRING> = filters.iter().map(|f| HSTRING::from(f.1)).collect();
        let specs: Vec<windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC> = names
            .iter()
            .zip(specs_s.iter())
            .map(|(n, s)| windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC { pszName: PCWSTR(n.as_ptr()), pszSpec: PCWSTR(s.as_ptr()) })
            .collect();
        let _ = dlg.SetFileTypes(&specs);
        let _ = dlg.SetTitle(&HSTRING::from(title));
        if let Ok(mut opts) = dlg.GetOptions() {
            opts |= FOS_FORCEFILESYSTEM | FOS_FILEMUSTEXIST | FOS_PATHMUSTEXIST;
            if multi {
                opts |= FOS_ALLOWMULTISELECT;
            }
            let _ = dlg.SetOptions(opts);
        }
        if dlg.Show(owner).is_err() {
            return out; // cancelled
        }
        if let Ok(items) = dlg.GetResults() {
            for i in 0..items.GetCount().unwrap_or(0) {
                if let Ok(item) = items.GetItemAt(i) {
                    if let Ok(p) = item.GetDisplayName(SIGDN_FILESYSPATH) {
                        if let Ok(s) = p.to_string() {
                            out.push(s);
                        }
                        CoTaskMemFree(Some(p.0 as _));
                    }
                }
            }
        }
    }
    out
}

/// Copies (or shrinks) one video into the library. Runs on a background thread.
fn import_video(lib: &Path, src: &str, image: Option<&str>, optimize: bool, screen: (u32, u32)) -> std::result::Result<Item, String> {
    let id = unique_id();
    let dir = lib.join(&id);
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let name: String = Path::new(src)
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Video".into())
        .chars()
        .take(60)
        .collect();

    let mut video: Option<String> = None;
    if optimize {
        if let Ok(info) = system::video_info(src) {
            let (sw, sh) = (info.width.max(1), info.height.max(1));
            let s = (screen.0 as f64 / sw as f64).max(screen.1 as f64 / sh as f64).min(1.0);
            let (tw, th) = (((sw as f64 * s) as u32) & !1, ((sh as f64 * s) as u32) & !1);
            let codec_ok = info.codec.eq_ignore_ascii_case("H264");
            let too_big = sw > tw + 16 || sh > th + 16;
            logf!("Import {name}: {}x{} {:.1} fps {} -> target {}x{}", sw, sh, info.fps, info.codec, tw, th);
            if too_big || info.fps > 31.0 || !codec_ok {
                match system::shrink_video(src, &dir, "video.mp4", tw.max(2), th.max(2), info.fps) {
                    Ok(p) => video = Some(p),
                    Err(e) => logf!("Shrinking failed ({e}); keeping the original file"),
                }
            }
        }
    }
    let video = match video {
        Some(v) => v,
        None => {
            let ext = Path::new(src).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or("mp4".into());
            let dest = dir.join(format!("video.{ext}"));
            std::fs::copy(src, &dest).map_err(|e| e.to_string())?;
            path_str(&dest)
        }
    };
    let image = match image {
        Some(img) => {
            let ext = Path::new(img).extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or("png".into());
            let dest = dir.join(format!("image.{ext}"));
            std::fs::copy(img, &dest).map(|_| path_str(&dest)).unwrap_or_default()
        }
        None => String::new(),
    };
    Ok(Item { id, name, video, image, snapshot: String::new(), builtin: false })
}

/// First run: unpack the built-in wallpaper (video + logo) that ships inside the exe.
fn ensure_builtin(paths: &Paths, s: &mut Settings) {
    let dir = paths.library.join("builtin");
    let video = dir.join("video.mp4");
    let image = dir.join("image.png");
    let has_item = s.items.iter().any(|i| i.builtin);
    if s.builtin_extracted && !has_item {
        return; // the user deleted it on purpose
    }
    let mut name = "Built-in wallpaper".to_string();
    if !video.exists() || !image.exists() {
        let _ = std::fs::create_dir_all(&dir);
        match crate::payload::extract(&video, &image) {
            Some(n) => name = n,
            None => {
                // Test builds: use the files from the source tree (app\assets\builtin).
                if let Ok(exe) = std::env::current_exe() {
                    let up2 = exe.parent().and_then(|p| p.parent()).and_then(|p| p.parent());
                    for base in [exe.parent().map(|p| p.join("assets")), up2.map(|p| p.join("assets"))].into_iter().flatten() {
                        let (v, i): (PathBuf, PathBuf) = (base.join("builtin").join("video.mp4"), base.join("builtin").join("image.png"));
                        if v.exists() {
                            let _ = std::fs::copy(&v, &video);
                            let _ = std::fs::copy(&i, &image);
                            break;
                        }
                    }
                }
            }
        }
    }
    if !video.exists() {
        logf!("Built-in wallpaper missing");
        return;
    }
    if !has_item {
        s.items.insert(
            0,
            Item {
                id: "builtin".into(),
                name,
                video: path_str(&video),
                image: if image.exists() { path_str(&image) } else { String::new() },
                snapshot: String::new(),
                builtin: true,
            },
        );
    }
    if s.current.is_empty() {
        s.current = "builtin".into();
    }
    s.builtin_extracted = true;
    s.save(&paths.settings);
}
