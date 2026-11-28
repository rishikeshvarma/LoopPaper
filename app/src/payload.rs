//! The built-in video and image are appended to the end of LoopPaper.exe by the packaging
//! script (so they are never loaded into memory; they are just streamed to disk once).
//!
//! Layout at the end of the exe:
//!   [video bytes][image bytes][name (UTF-8)][b"LOOPPAPR"][video len u64][image len u64][name len u64]

use std::fs::File;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: &[u8; 8] = b"LOOPPAPR";

/// Unpacks the built-in wallpaper; returns its display name.
pub fn extract(video_out: &Path, image_out: &Path) -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    let mut f = File::open(exe).ok()?;
    let len = f.seek(SeekFrom::End(0)).ok()?;
    if len < 32 {
        return None;
    }
    let mut footer = [0u8; 32];
    f.seek(SeekFrom::End(-32)).ok()?;
    f.read_exact(&mut footer).ok()?;
    if &footer[..8] != MAGIC {
        return None;
    }
    let vlen = u64::from_le_bytes(footer[8..16].try_into().unwrap());
    let ilen = u64::from_le_bytes(footer[16..24].try_into().unwrap());
    let nlen = u64::from_le_bytes(footer[24..32].try_into().unwrap()).min(1024);
    let start = len.checked_sub(32 + vlen + ilen + nlen)?;
    f.seek(SeekFrom::Start(start)).ok()?;
    if !(copy_n(&mut f, video_out, vlen) && copy_n(&mut f, image_out, ilen)) {
        return None;
    }
    let mut name = vec![0u8; nlen as usize];
    f.read_exact(&mut name).ok()?;
    let name = String::from_utf8_lossy(&name).trim().to_string();
    Some(if name.is_empty() { "Built-in wallpaper".into() } else { name })
}

fn copy_n(src: &mut File, dest: &Path, n: u64) -> bool {
    let Ok(mut out) = File::create(dest) else { return false };
    let mut left = n;
    let mut buf = vec![0u8; 1 << 20];
    while left > 0 {
        let want = left.min(buf.len() as u64) as usize;
        if src.read_exact(&mut buf[..want]).is_err() || out.write_all(&buf[..want]).is_err() {
            return false;
        }
        left -= want as u64;
    }
    true
}
