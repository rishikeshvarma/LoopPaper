//! Microsoft Store (MSIX) support.
//!
//! When LoopPaper runs from its Store package:
//!  * Windows installs, updates and uninstalls it, so the self-install / "Installed apps"
//!    registration of the downloadable exe is skipped;
//!  * start-up uses the package's StartupTask (declared in AppxManifest.xml) instead of the Run key;
//!  * data lives in the package's LocalState folder (a real folder Explorer can read, which matters
//!    for the desktop background picture).

use std::path::PathBuf;

use windows::core::{HSTRING, PWSTR};
use windows::ApplicationModel::{AppInstance, StartupTask, StartupTaskState};
use windows::Storage::ApplicationData;
use windows::Win32::Foundation::ERROR_INSUFFICIENT_BUFFER;
use windows::Win32::Storage::Packaging::Appx::GetCurrentPackageFullName;

pub const STARTUP_TASK_ID: &str = "LoopPaperStartup";
const ACTIVATION_KIND_STARTUP_TASK: i32 = 1020;

/// True when running from an installed MSIX package (the Store version).
pub fn is_packaged() -> bool {
    let mut len = 0u32;
    unsafe { GetCurrentPackageFullName(&mut len, PWSTR::null()) == ERROR_INSUFFICIENT_BUFFER }
}

/// The package's LocalState folder.
pub fn local_state_dir() -> Option<PathBuf> {
    let path = ApplicationData::Current().ok()?.LocalFolder().ok()?.Path().ok()?;
    Some(PathBuf::from(path.to_string_lossy()))
}

/// True when Windows started us at sign-in through the startup task.
pub fn launched_by_startup_task() -> bool {
    AppInstance::GetActivatedEventArgs()
        .and_then(|args| args.Kind())
        .map(|kind| kind.0 == ACTIVATION_KIND_STARTUP_TASK)
        .unwrap_or(false)
}

pub enum StartupResult {
    On,
    Off,
    /// The user turned start-up off in Windows Settings / Task Manager; only they can turn it back on.
    BlockedByUser,
    /// A policy (e.g. work PC) controls it.
    BlockedByPolicy,
}

/// Turns the start-up task on or off. Blocking: call from a background thread.
pub fn set_startup(on: bool) -> Result<StartupResult, String> {
    let task = StartupTask::GetAsync(&HSTRING::from(STARTUP_TASK_ID))
        .and_then(|op| op.get())
        .map_err(|e| e.to_string())?;
    let state = task.State().map_err(|e| e.to_string())?;
    let result = |s: StartupTaskState| match s {
        StartupTaskState::Enabled | StartupTaskState::EnabledByPolicy => StartupResult::On,
        StartupTaskState::DisabledByUser => StartupResult::BlockedByUser,
        StartupTaskState::DisabledByPolicy => StartupResult::BlockedByPolicy,
        _ => StartupResult::Off,
    };
    if on {
        if state == StartupTaskState::Disabled {
            let new_state = task.RequestEnableAsync().and_then(|op| op.get()).map_err(|e| e.to_string())?;
            return Ok(result(new_state));
        }
        Ok(result(state))
    } else {
        if state == StartupTaskState::Enabled {
            task.Disable().map_err(|e| e.to_string())?;
            return Ok(StartupResult::Off);
        }
        Ok(result(state))
    }
}

/// Opens Windows Settings > Apps > Installed apps.
pub fn open_installed_apps() {
    let _ = std::process::Command::new("explorer.exe").arg("ms-settings:appsfeatures").spawn();
}
