//! Optional update check for the downloaded (non-Store) version.
//!
//! Off by default. When the user turns it on, LoopPaper asks GitHub about once a day for the
//! latest release. If it's newer, the new LoopPaper.exe is downloaded in the background and
//! checked against the SHA-256 published in the release notes before it is offered for install.
//! (The Microsoft Store version never does this: the Store updates it.)
//!
//! These functions block, so the app runs them on a background thread.

use std::path::{Path, PathBuf};

use windows::core::HSTRING;
use windows::Foundation::Uri;
use windows::Security::Cryptography::Core::{HashAlgorithmNames, HashAlgorithmProvider};
use windows::Security::Cryptography::CryptographicBuffer;
use windows::Storage::Streams::DataReader;
use windows::Web::Http::HttpClient;

const REPO: &str = "rishikeshvarma/LoopPaper";

pub type Version = (u32, u32, u32);

pub fn parse_version(s: &str) -> Option<Version> {
    let mut parts = s.trim().trim_start_matches(['v', 'V']).split('.').map(|p| p.trim().parse::<u32>());
    Some((parts.next()?.ok()?, parts.next().unwrap_or(Ok(0)).ok()?, parts.next().unwrap_or(Ok(0)).ok()?))
}

/// The running version (LOOPPAPER_PRETEND_VERSION overrides it, for testing the update path).
pub fn current_version() -> Version {
    std::env::var("LOOPPAPER_PRETEND_VERSION")
        .ok()
        .and_then(|v| parse_version(&v))
        .unwrap_or_else(|| parse_version(env!("CARGO_PKG_VERSION")).unwrap_or((0, 0, 0)))
}

pub fn fmt(v: Version) -> String {
    format!("{}.{}.{}", v.0, v.1, v.2)
}

pub struct Release {
    pub version: Version,
    pub tag: String,
    /// SHA-256 of LoopPaper.exe from the release notes (lower-case hex), if listed.
    pub sha256: Option<String>,
    pub page: String,
}

fn client() -> Result<HttpClient, String> {
    let c = HttpClient::new().map_err(|e| e.to_string())?;
    let headers = c.DefaultRequestHeaders().map_err(|e| e.to_string())?;
    // GitHub's API requires a User-Agent.
    let _ = headers.UserAgent().and_then(|ua| ua.TryParseAdd(&HSTRING::from(format!("LoopPaper/{}", env!("CARGO_PKG_VERSION")))));
    let _ = headers.Accept().and_then(|a| a.TryParseAdd(&HSTRING::from("application/vnd.github+json")));
    Ok(c)
}

fn uri(s: &str) -> Result<Uri, String> {
    Uri::CreateUri(&HSTRING::from(s)).map_err(|e| e.to_string())
}

/// Asks GitHub for the latest release.
pub fn fetch_latest() -> Result<Release, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let json = client()?
        .GetStringAsync(&uri(&url)?)
        .and_then(|op| op.get())
        .map_err(|e| format!("could not reach GitHub ({e})"))?
        .to_string_lossy();
    let tag = json_string(&json, "tag_name").ok_or("unexpected reply from GitHub (no tag_name)")?;
    let version = parse_version(&tag).ok_or_else(|| format!("unexpected version tag '{tag}'"))?;
    let body = json_string(&json, "body").unwrap_or_default();
    let page = json_string(&json, "html_url").unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    Ok(Release { version, tag, sha256: find_sha256(&body), page })
}

/// Downloads the release's LoopPaper.exe into `dir` and checks its SHA-256.
pub fn download_verified(rel: &Release, dir: &Path) -> Result<PathBuf, String> {
    let expected = rel.sha256.as_deref().ok_or("the release notes list no checksum")?;
    let url = format!("https://github.com/{REPO}/releases/download/{}/LoopPaper.exe", rel.tag);
    let buffer = client()?
        .GetBufferAsync(&uri(&url)?)
        .and_then(|op| op.get())
        .map_err(|e| format!("download failed ({e})"))?;

    let algorithm = HashAlgorithmNames::Sha256().map_err(|e| e.to_string())?;
    let hash = HashAlgorithmProvider::OpenAlgorithm(&algorithm)
        .and_then(|p| p.HashData(&buffer))
        .and_then(|h| CryptographicBuffer::EncodeToHexString(&h))
        .map_err(|e| e.to_string())?
        .to_string_lossy()
        .to_lowercase();
    if hash != expected {
        return Err(format!("checksum mismatch (got {hash}, release notes say {expected}); not installing"));
    }

    let len = buffer.Length().map_err(|e| e.to_string())? as usize;
    let mut bytes = vec![0u8; len];
    DataReader::FromBuffer(&buffer)
        .and_then(|r| r.ReadBytes(&mut bytes))
        .map_err(|e| e.to_string())?;
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("LoopPaper-{}.exe", fmt(rel.version)));
    std::fs::write(&path, &bytes).map_err(|e| e.to_string())?;
    Ok(path)
}

/// "SHA-256 of LoopPaper.exe: `ABC...`" in the release notes.
fn find_sha256(body: &str) -> Option<String> {
    let start = body.find("SHA-256 of LoopPaper.exe")?;
    let hex: String = body[start..]
        .chars()
        .skip_while(|c| *c != '`')
        .skip(1)
        .take_while(|c| c.is_ascii_hexdigit())
        .collect();
    (hex.len() == 64).then(|| hex.to_lowercase())
}

/// Minimal JSON string lookup (`"key": "value"`), enough for GitHub's release object.
fn json_string(json: &str, key: &str) -> Option<String> {
    let pat = format!("\"{key}\"");
    let mut from = 0;
    while let Some(pos) = json[from..].find(&pat) {
        let after = from + pos + pat.len();
        let rest = json[after..].trim_start();
        if let Some(rest) = rest.strip_prefix(':') {
            let rest = rest.trim_start();
            if let Some(rest) = rest.strip_prefix('"') {
                let mut out = String::new();
                let mut chars = rest.chars();
                while let Some(c) = chars.next() {
                    match c {
                        '"' => return Some(out),
                        '\\' => match chars.next()? {
                            'n' => out.push('\n'),
                            'r' => out.push('\r'),
                            't' => out.push('\t'),
                            'u' => {
                                let code: String = chars.by_ref().take(4).collect();
                                if let Some(ch) = u32::from_str_radix(&code, 16).ok().and_then(char::from_u32) {
                                    out.push(ch);
                                }
                            }
                            other => out.push(other),
                        },
                        c => out.push(c),
                    }
                }
                return None;
            }
        }
        from = after;
    }
    None
}
