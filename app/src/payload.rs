//! The built-in wallpaper (video, end image, name) lives in the exe's resources
//! (RCDATA 101/102/103, see build.rs). It is streamed to disk once on first run.
//! Resources are mapped from the exe file on demand, so they don't use memory otherwise.

use std::io::Write;
use std::path::Path;

use windows::core::PCWSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::System::LibraryLoader::{FindResourceW, LoadResource, LockResource, SizeofResource};

const RT_RCDATA: PCWSTR = PCWSTR(10 as _);

fn resource(id: u16) -> Option<&'static [u8]> {
    unsafe {
        let module = HMODULE::default(); // this exe
        let res = FindResourceW(module, PCWSTR(id as usize as _), RT_RCDATA);
        if res.is_invalid() {
            return None;
        }
        let size = SizeofResource(module, res) as usize;
        let handle = LoadResource(module, res).ok()?;
        let ptr = LockResource(handle) as *const u8;
        if ptr.is_null() || size == 0 {
            return None;
        }
        Some(std::slice::from_raw_parts(ptr, size))
    }
}

fn write(dest: &Path, data: &[u8]) -> bool {
    std::fs::File::create(dest).and_then(|mut f| f.write_all(data)).is_ok()
}

/// Unpacks the built-in wallpaper; returns its display name.
pub fn extract(video_out: &Path, image_out: &Path) -> Option<String> {
    let video = resource(101)?;
    let image = resource(102)?;
    if !write(video_out, video) || !write(image_out, image) {
        return None;
    }
    let name = resource(103).map(|n| String::from_utf8_lossy(n).trim().to_string()).unwrap_or_default();
    Some(if name.is_empty() { "Built-in wallpaper".into() } else { name })
}
