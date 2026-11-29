//! Everything that touches Windows itself: lock screen picture, desktop background, start-up
//! entry, "Installed apps" entry, video snapshots and shrinking uploaded videos.
//! These calls can be slow, so the app runs them on short-lived background threads.

use std::path::Path;

use windows::core::{Interface, Result, HSTRING, PCWSTR};
use windows::Media::MediaProperties::{MediaEncodingProfile, VideoEncodingQuality};
use windows::Media::Transcoding::MediaTranscoder;
use windows::Storage::Streams::DataReader;
use windows::Storage::{CreationCollisionOption, StorageFile, StorageFolder};
use windows::System::UserProfile::LockScreen;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::DeleteObject;
use windows::Win32::Graphics::Imaging::*;
use windows::Win32::System::Com::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;

use crate::logf;
use crate::settings::Settings;
use crate::util::*;

const RUN_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const UNINSTALL_KEY: &str = r"Software\Microsoft\Windows\CurrentVersion\Uninstall\LoopPaper";
/// The downloadable version's uninstall command, if that version is installed.
pub fn download_version_uninstall_command() -> Option<String> {
    reg_get_str(UNINSTALL_KEY, "UninstallString").filter(|s| !s.is_empty())
}

pub fn com_init_mta() {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
    }
}

// ---------------------------------------------------------------- start with Windows

pub fn set_autostart(on: bool, exe: &Path) {
    if on {
        reg_set_str(RUN_KEY, "LoopPaper", &format!("\"{}\" --autostart", path_str(exe)));
    } else {
        reg_delete_value(RUN_KEY, "LoopPaper");
    }
}

// ---------------------------------------------------------------- "Installed apps" + Start menu

fn start_menu_shortcut() -> Option<std::path::PathBuf> {
    std::env::var_os("APPDATA")
        .map(|a| Path::new(&a).join(r"Microsoft\Windows\Start Menu\Programs\LoopPaper.lnk"))
}

pub fn register_install(exe: &Path, data: &Path) {
    let exe_s = path_str(exe);
    reg_set_str(UNINSTALL_KEY, "DisplayName", "LoopPaper (video wallpaper)");
    reg_set_str(UNINSTALL_KEY, "DisplayIcon", &exe_s);
    reg_set_str(UNINSTALL_KEY, "DisplayVersion", env!("CARGO_PKG_VERSION"));
    reg_set_str(UNINSTALL_KEY, "Publisher", "LoopPaper");
    reg_set_str(UNINSTALL_KEY, "InstallLocation", &path_str(data));
    reg_set_str(UNINSTALL_KEY, "UninstallString", &format!("\"{exe_s}\" --uninstall"));
    reg_set_dword(UNINSTALL_KEY, "NoModify", 1);
    reg_set_dword(UNINSTALL_KEY, "NoRepair", 1);
    if let Ok(m) = std::fs::metadata(exe) {
        reg_set_dword(UNINSTALL_KEY, "EstimatedSize", (m.len() / 1024) as u32);
    }
    if let Some(lnk) = start_menu_shortcut() {
        if let Err(e) = create_shortcut(&lnk, exe, "--show", data) {
            logf!("Start menu shortcut failed: {e}");
        }
    }
}

fn create_shortcut(lnk: &Path, target: &Path, args: &str, workdir: &Path) -> Result<()> {
    unsafe {
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(path_str(target)))?;
        link.SetArguments(&HSTRING::from(args))?;
        link.SetWorkingDirectory(&HSTRING::from(path_str(workdir)))?;
        link.SetDescription(&HSTRING::from("Video wallpaper for the desktop and lock screen"))?;
        link.SetIconLocation(&HSTRING::from(path_str(target)), 0)?;
        let file: IPersistFile = link.cast()?;
        file.Save(&HSTRING::from(path_str(lnk)), TRUE)?;
    }
    Ok(())
}

pub fn unregister_install() {
    reg_delete_tree(UNINSTALL_KEY);
    reg_delete_value(RUN_KEY, "LoopPaper");
    if let Some(lnk) = start_menu_shortcut() {
        let _ = std::fs::remove_file(lnk);
    }
}

// ---------------------------------------------------------------- desktop background

pub fn get_wallpaper() -> String {
    let mut buf = [0u16; 1024];
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETDESKWALLPAPER,
            buf.len() as u32,
            Some(buf.as_mut_ptr() as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }
    from_wide(&buf)
}

/// Wallpaper positions (same numbers as DESKTOP_WALLPAPER_POSITION).
pub const POS_FILL: i32 = 4;

/// Sets the desktop background through the shell (works the same for the Store version,
/// whose registry writes Windows would otherwise redirect).
pub fn set_wallpaper(path: &str, position: i32) -> Result<()> {
    if path.is_empty() {
        // No picture (solid colour background).
        let w = W::new("");
        return unsafe {
            SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(w.p().0 as *mut _), SPIF_UPDATEINIFILE | SPIF_SENDWININICHANGE)
        };
    }
    unsafe {
        let dw: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        if position >= 0 {
            dw.SetPosition(DESKTOP_WALLPAPER_POSITION(position))?;
        }
        dw.SetWallpaper(PCWSTR::null(), &HSTRING::from(path))?;
    }
    Ok(())
}

fn current_position() -> i32 {
    unsafe {
        CoCreateInstance::<_, IDesktopWallpaper>(&DesktopWallpaper, None, CLSCTX_ALL)
            .and_then(|dw| dw.GetPosition())
            .map(|p| p.0)
            .unwrap_or(POS_FILL)
    }
}

/// Position saved in a backup. Older versions saved the registry WallpaperStyle/TileWallpaper values.
fn backup_position(s: &Settings) -> i32 {
    if let Some(p) = s.original_wallpaper_style.strip_prefix("pos:") {
        return p.parse().unwrap_or(POS_FILL);
    }
    if s.original_tile == "1" {
        return 1; // tile
    }
    match s.original_wallpaper_style.as_str() {
        "0" => 0,
        "2" => 2,
        "6" => 3,
        "22" => 5,
        _ => POS_FILL,
    }
}

/// Makes Explorer repaint its own wallpaper (clears the last video frame after we exit).
pub fn repaint_desktop() {
    let current = get_wallpaper();
    let w = W::new(&current);
    unsafe {
        let _ = SystemParametersInfoW(SPI_SETDESKWALLPAPER, 0, Some(w.p().0 as *mut _), SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0));
    }
}

pub struct WallpaperBackup {
    pub file: String,
    pub style: String,
    pub tile: String,
}

pub fn backup_wallpaper(dir: &Path) -> WallpaperBackup {
    let current = get_wallpaper();
    let mut file = String::new();
    if !current.is_empty() && Path::new(&current).exists() {
        let _ = std::fs::create_dir_all(dir);
        let ext = Path::new(&current)
            .extension()
            .map(|e| e.to_string_lossy().into_owned())
            .unwrap_or_else(|| "jpg".into()); // TranscodedWallpaper has no extension
        let dest = dir.join(format!("original_wallpaper.{ext}"));
        if std::fs::copy(&current, &dest).is_ok() {
            file = path_str(&dest);
        }
    }
    logf!("Backed up desktop wallpaper: {current}");
    WallpaperBackup { file, style: format!("pos:{}", current_position()), tile: String::new() }
}

pub fn restore_wallpaper(s: &Settings) {
    if !s.wallpaper_backed_up {
        return;
    }
    let mut file = s.original_wallpaper.clone();
    if !file.is_empty() && Path::new(&file).exists() && !crate::store::is_packaged() {
        // Keep a copy outside LoopPaper's folder: Windows needs the file to stay around.
        // (The Store version can't write there: Windows would redirect it into the package.
        // Windows keeps its own copy of the current wallpaper anyway.)
        if let Some(appdata) = std::env::var_os("APPDATA") {
            let themes = Path::new(&appdata).join(r"Microsoft\Windows\Themes");
            let _ = std::fs::create_dir_all(&themes);
            let ext = Path::new(&file).extension().map(|e| e.to_string_lossy().into_owned()).unwrap_or("jpg".into());
            let dest = themes.join(format!("LoopPaper_restored.{ext}"));
            if std::fs::copy(&file, &dest).is_ok() {
                file = path_str(&dest);
            }
        }
    }
    match set_wallpaper(&file, backup_position(s)) {
        Ok(()) => logf!("Restored original desktop wallpaper"),
        Err(e) => logf!("Restoring wallpaper failed: {e}"),
    }
}

// ---------------------------------------------------------------- Windows lock screen picture

pub fn set_lock_screen(path: &str) -> Result<()> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()?;
    LockScreen::SetImageFileAsync(&file)?.get()?;
    logf!("Lock screen picture set: {path}");
    Ok(())
}

/// Saves the current lock screen picture so it can be restored on uninstall.
pub fn backup_lock_screen(dir: &Path) -> Result<String> {
    let stream = LockScreen::GetImageStream()?;
    let size = stream.Size()? as u32;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut data = vec![0u8; size as usize];
    reader.ReadBytes(&mut data)?;
    let ext = if data.starts_with(&[0x89, 0x50, 0x4E, 0x47]) { "png" } else { "jpg" };
    let _ = std::fs::create_dir_all(dir);
    let dest = dir.join(format!("original_lockscreen.{ext}"));
    std::fs::write(&dest, &data).map_err(|e| windows::core::Error::new(E_FAIL, e.to_string()))?;
    logf!("Backed up lock screen picture ({} bytes)", data.len());
    Ok(path_str(&dest))
}

pub fn restore_lock_screen(s: &Settings) {
    if s.lock_backed_up && !s.original_lock.is_empty() && Path::new(&s.original_lock).exists() {
        if let Err(e) = set_lock_screen(&s.original_lock) {
            logf!("Restoring lock screen failed: {e}");
        }
    }
}

// ---------------------------------------------------------------- video snapshot (for the lock screen)

/// Grabs a frame of the video through Windows' own thumbnail system and saves it as PNG.
pub fn video_snapshot(video: &str, out_png: &Path) -> Result<()> {
    unsafe {
        let factory: IShellItemImageFactory = SHCreateItemFromParsingName(&HSTRING::from(video), None)?;
        let hbmp = factory.GetImage(SIZE { cx: 1920, cy: 1920 }, SIIGBF_RESIZETOFIT | SIIGBF_BIGGERSIZEOK)?;
        let wic: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let bitmap = wic.CreateBitmapFromHBITMAP(hbmp, None, WICBitmapIgnoreAlpha);
        let _ = DeleteObject(hbmp);
        let bitmap = bitmap?;
        save_png(&wic, &bitmap, out_png)
    }
}

unsafe fn save_png(wic: &IWICImagingFactory, src: &IWICBitmap, out: &Path) -> Result<()> {
    if let Some(d) = out.parent() {
        let _ = std::fs::create_dir_all(d);
    }
    let stream = wic.CreateStream()?;
    stream.InitializeFromFilename(&HSTRING::from(path_str(out)), GENERIC_WRITE.0)?;
    let enc = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
    enc.Initialize(&stream, WICBitmapEncoderNoCache)?;
    let mut frame = None;
    enc.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
    let frame = frame.ok_or_else(|| windows::core::Error::from(E_FAIL))?;
    frame.Initialize(None)?;
    frame.WriteSource(src, std::ptr::null())?;
    frame.Commit()?;
    enc.Commit()?;
    Ok(())
}

// ---------------------------------------------------------------- shrinking uploaded videos

pub struct VideoInfo {
    pub width: u32,
    pub height: u32,
    pub fps: f64,
    pub codec: String,
}

pub fn video_info(path: &str) -> Result<VideoInfo> {
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path))?.get()?;
    let profile = MediaEncodingProfile::CreateFromFileAsync(&file)?.get()?;
    let v = profile.Video()?;
    let fr = v.FrameRate()?;
    let fps = if fr.Denominator()? > 0 { fr.Numerator()? as f64 / fr.Denominator()? as f64 } else { 30.0 };
    Ok(VideoInfo { width: v.Width()?, height: v.Height()?, fps, codec: v.Subtype()?.to_string() })
}

/// Re-encodes `src` with the graphics card's H.264 encoder at (at most) the given size and 30 fps,
/// without audio. Smaller frames + fewer frames = less decoding work = less battery.
pub fn shrink_video(src: &str, dst_dir: &Path, dst_name: &str, w: u32, h: u32, fps: f64) -> Result<String> {
    let source = StorageFile::GetFileFromPathAsync(&HSTRING::from(src))?.get()?;
    let folder = StorageFolder::GetFolderFromPathAsync(&HSTRING::from(path_str(dst_dir)))?.get()?;
    let dest = folder
        .CreateFileAsync(&HSTRING::from(dst_name), CreationCollisionOption::ReplaceExisting)?
        .get()?;
    let profile = MediaEncodingProfile::CreateMp4(VideoEncodingQuality::HD1080p)?;
    profile.SetAudio(None)?;
    let v = profile.Video()?;
    v.SetWidth(w & !1)?;
    v.SetHeight(h & !1)?;
    let fps_out = if fps > 31.0 || fps <= 0.0 { 30 } else { fps.round() as u32 };
    v.FrameRate()?.SetNumerator(fps_out)?;
    v.FrameRate()?.SetDenominator(1)?;
    let bitrate = (w as f64 * h as f64 * fps_out as f64 * 0.11) as u32;
    v.SetBitrate(bitrate.clamp(2_000_000, 20_000_000))?;

    let tc = MediaTranscoder::new()?;
    tc.SetHardwareAccelerationEnabled(true)?;
    let prep = tc.PrepareFileTranscodeAsync(&source, &dest, &profile)?.get()?;
    if !prep.CanTranscode()? {
        let reason = prep.FailureReason()?;
        let _ = dest.DeleteAsyncOverloadDefaultOptions()?.get();
        return Err(windows::core::Error::new(E_FAIL, format!("cannot convert this video ({:?})", reason)));
    }
    prep.TranscodeAsync()?.get()?;
    logf!("Shrunk video to {}x{} @ {} fps", w & !1, h & !1, fps_out);
    Ok(path_str(&dst_dir.join(dst_name)))
}

// ---------------------------------------------------------------- misc

pub fn message_box(owner: HWND, text: &str, title: &str, flags: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    unsafe { MessageBoxW(owner, &HSTRING::from(text), &HSTRING::from(title), flags) }
}

/// Runs `cmd.exe /c ...` hidden (used to delete LoopPaper's folder after it has exited).
pub fn run_hidden(command_line: &str) {
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new("cmd.exe")
        .raw_arg(format!("/c {command_line}"))
        .current_dir(std::env::temp_dir())
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .creation_flags(0x0800_0000 | 0x0000_0008) // CREATE_NO_WINDOW | DETACHED_PROCESS
        .spawn();
}

#[allow(dead_code)]
fn _unused(_: PCWSTR) {}
