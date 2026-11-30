//! LoopPaper: a lightweight video wallpaper for the Windows desktop and lock screen.
//!
//! Command line:
//!   (none)        install to %LOCALAPPDATA%\LoopPaper (first time) and run
//!   --show        open the settings window (also used by the Start menu shortcut)
//!   --autostart   started by Windows at sign-in
//!   --uninstall   remove LoopPaper and put the original wallpaper / lock screen back
//!   --dev         test mode: separate data folder, never changes Windows settings

#![windows_subsystem = "windows"]

mod app;
mod desktop;
mod engine;
mod overlay;
mod payload;
mod settings;
mod store;
mod system;
mod ui;
mod update;
mod util;

use std::path::Path;
use std::time::{Duration, Instant};

use windows::core::{HSTRING, PCWSTR};
use windows::Win32::Foundation::*;
use windows::Win32::Media::MediaFoundation::{MFShutdown, MFStartup, MFSTARTUP_FULL};
use windows::Win32::System::Com::{CoInitializeEx, COINIT_APARTMENTTHREADED};
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Controls::{InitCommonControlsEx, ICC_BAR_CLASSES, ICC_STANDARD_CLASSES, INITCOMMONCONTROLSEX};
use windows::Win32::UI::WindowsAndMessaging::*;

use util::{same_path, Paths};

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let has = |a: &str| args.iter().any(|x| x.eq_ignore_ascii_case(a));
    let dev = has("--dev");
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
    }
    let paths = Paths::new(dev);
    util::init_log(&paths.log);
    logf!(
        "LoopPaper {} starting {:?}{}",
        env!("CARGO_PKG_VERSION"),
        args,
        if paths.packaged { " (Microsoft Store package)" } else { "" }
    );

    if has("--uninstall") && !paths.packaged {
        uninstall(&paths);
        return;
    }
    if dev && has("--selftest") {
        selftest(&paths);
        return;
    }
    let value_of = |flag: &str| {
        args.iter().position(|a| a.eq_ignore_ascii_case(flag)).and_then(|i| args.get(i + 1)).cloned()
    };
    let add = value_of("--add").map(|v| (v, value_of("--image")));

    // First launch from Downloads etc.: copy into %LOCALAPPDATA%\LoopPaper and run from there,
    // so "start with Windows" keeps working even if the downloaded file is deleted.
    // (The Store version is installed by Windows, so it never copies itself.)
    if !dev && !paths.packaged && !has("--portable") {
        if let Ok(exe) = std::env::current_exe() {
            // "--update": started by the previous version's updater, so say "updated" afterwards.
            let next = if has("--update") { "--updated" } else { "--first-run" };
            if !same_path(&exe, &paths.installed_exe) && install_and_relaunch(&paths, &exe, next) {
                return;
            }
        }
    }

    // One copy at a time: a second launch just opens the settings of the running one.
    unsafe {
        let _mutex = CreateMutexW(None, TRUE, &HSTRING::from(paths.mutex_name()));
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if !has("--autostart") {
                if let Ok(h) = FindWindowW(&HSTRING::from(paths.window_class()), PCWSTR::null()) {
                    if let Some((video, image)) = &add {
                        let text: Vec<u16> =
                            format!("{video}\n{}", image.clone().unwrap_or_default()).encode_utf16().collect();
                        let cds = COPYDATASTRUCT {
                            dwData: app::COPYDATA_ADD,
                            cbData: (text.len() * 2) as u32,
                            lpData: text.as_ptr() as *mut _,
                        };
                        SendMessageW(h, WM_COPYDATA, WPARAM(0), LPARAM(&cds as *const _ as isize));
                    } else {
                        let _ = PostMessageW(h, app::WM_APP_SHOW, WPARAM(0), LPARAM(0));
                    }
                }
            }
            return;
        }
        std::mem::forget(_mutex);

        let icc = INITCOMMONCONTROLSEX {
            dwSize: std::mem::size_of::<INITCOMMONCONTROLSEX>() as u32,
            dwICC: ICC_BAR_CLASSES | ICC_STANDARD_CLASSES,
        };
        let _ = InitCommonControlsEx(&icc);
        if let Err(e) = MFStartup(0x0002_0070, MFSTARTUP_FULL) {
            logf!("Media Foundation unavailable: {e}");
            system::message_box(
                HWND::default(),
                "This PC is missing Windows Media features, so LoopPaper can't play videos.\n\n\
                 (Windows N editions: install the \"Media Feature Pack\" from Settings > Apps > Optional features.)",
                "LoopPaper",
                MB_OK | MB_ICONERROR,
            );
            return;
        }
    }

    // Store version: opening it from the Start menu shows the settings; starting at sign-in doesn't.
    let store_show = paths.packaged && !store::launched_by_startup_task();
    let app_args = app::Args {
        first_run: has("--first-run"),
        show: has("--show") || (dev && !has("--autostart")) || store_show,
        add,
        portable: has("--portable"),
        updated: has("--updated"),
    };
    if let Err(e) = app::App::start(paths, &app_args) {
        logf!("Start failed: {e}");
        system::message_box(HWND::default(), &format!("LoopPaper could not start:\n{e}"), "LoopPaper", MB_OK | MB_ICONERROR);
        return;
    }

    unsafe {
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            if let Some(h) = app::ui_hwnd() {
                if IsDialogMessageW(h, &msg).as_bool() {
                    continue;
                }
            }
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        logf!("Message loop ended");
        let _ = MFShutdown();
    }
    logf!("Stopped");
    // Don't wait for driver / Media Foundation worker threads to wind down.
    std::process::exit(0);
}

/// Asks a running copy to exit and waits for it.
fn stop_running(paths: &Paths) {
    unsafe {
        if let Ok(h) = FindWindowW(&HSTRING::from(paths.window_class()), PCWSTR::null()) {
            let _ = PostMessageW(h, app::WM_APP_QUIT, WPARAM(0), LPARAM(0));
            let t = Instant::now();
            while IsWindow(h).as_bool() && t.elapsed() < Duration::from_secs(6) {
                std::thread::sleep(Duration::from_millis(100));
            }
            std::thread::sleep(Duration::from_millis(300));
        }
    }
}

fn install_and_relaunch(paths: &Paths, exe: &Path, relaunch_arg: &str) -> bool {
    let _ = std::fs::create_dir_all(&paths.data);
    stop_running(paths);
    let mut copied = false;
    for _ in 0..10 {
        if std::fs::copy(exe, &paths.installed_exe).is_ok() {
            copied = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(300));
    }
    if !copied {
        logf!("Could not copy into {}; running from the current location", paths.data.display());
        return false;
    }
    system::register_install(&paths.installed_exe, &paths.data);
    logf!("Installed to {}", paths.installed_exe.display());
    std::process::Command::new(&paths.installed_exe).arg(relaunch_arg).spawn().is_ok()
}

/// Test mode only: checks the Windows integrations without changing anything visible
/// (re-applies the *current* lock screen picture and desktop background).
fn selftest(paths: &Paths) {
    let dir = paths.data.join("selftest");
    let _ = std::fs::create_dir_all(&dir);
    let dir2 = dir.clone();
    let _ = std::thread::spawn(move || {
        system::com_init_mta();
        match system::backup_lock_screen(&dir2) {
            Ok(p) => logf!("SELFTEST lock screen backup OK -> {p}; re-apply same picture: {:?}", system::set_lock_screen(&p)),
            Err(e) => logf!("SELFTEST lock screen backup FAILED: {e}"),
        }
        let wp = system::get_wallpaper();
        let backup = system::backup_wallpaper(&dir2);
        let pos: i32 = backup.style.trim_start_matches("pos:").parse().unwrap_or(system::POS_FILL);
        logf!("SELFTEST wallpaper is '{wp}' position {pos}; re-apply: {:?}", system::set_wallpaper(&wp, pos));
        let video = paths_builtin_video();
        logf!("SELFTEST snapshot: {:?}", system::video_snapshot(&video, &dir2.join("snap.png")));
        match system::video_info(&video) {
            Ok(i) => logf!("SELFTEST video info: {}x{} {:.2} fps {}", i.width, i.height, i.fps, i.codec),
            Err(e) => logf!("SELFTEST video info FAILED: {e}"),
        }
    })
    .join();
}

fn paths_builtin_video() -> String {
    util::path_str(&Paths::new(true).library.join("builtin").join("video.mp4"))
}

fn uninstall(paths: &Paths) {
    let answer = system::message_box(
        HWND::default(),
        "Remove LoopPaper from this PC?\n\nYour previous desktop background and lock screen picture will be put back.",
        "Uninstall LoopPaper",
        MB_YESNO | MB_ICONQUESTION,
    );
    if answer != IDYES {
        return;
    }
    stop_running(paths);
    let s = settings::Settings::load(&paths.settings);
    if !paths.dev {
        // WinRT calls need a multi-threaded COM thread.
        let _ = std::thread::spawn(move || {
            system::com_init_mta();
            system::restore_lock_screen(&s);
            system::restore_wallpaper(&s);
        })
        .join();
        system::unregister_install();
    }
    system::message_box(HWND::default(), "LoopPaper has been removed.", "LoopPaper", MB_OK | MB_ICONINFORMATION);
    // This exe lives in the folder being deleted, so remove it just after we exit (retry for ~30 s).
    let data = util::path_str(&paths.data);
    system::run_hidden(&format!(
        "for /l %i in (1,1,15) do (ping -n 3 127.0.0.1 >nul & rmdir /s /q \"{data}\" 2>nul & if not exist \"{data}\" exit /b 0)"
    ));
}
