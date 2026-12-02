//! Checking for a newer Glyphbind: asks GitHub for the newest published release (only when
//! the user asks, or turned on "Check at start"; never in offline mode) and downloads the
//! installer for this computer. Nothing about the user is sent.
//! Author: Kishan Tiwari <kishantiwari@iitkgp.ac.in>

use std::io::Read;
use std::path::Path;

use serde_json::Value;

use crate::error::{GlyphbindError, Result};

const LATEST: &str = "https://api.github.com/repos/kishangeo/glyphbind/releases/latest";

fn bad(m: impl Into<String>) -> GlyphbindError {
    GlyphbindError::InvalidArgument(m.into())
}

/// The newest published release.
#[derive(Debug, Clone)]
pub struct Release {
    /// "0.2.1" (without the "v").
    pub version: String,
    /// Its page on GitHub (release notes and every download).
    pub page: String,
    /// The download for this computer, when Glyphbind can install it itself.
    pub download: Option<String>,
}

/// The release file that updates this build in place: the Windows installer or the Android APK.
/// Elsewhere (macOS, Linux packages) the release page is opened instead.
pub fn installer_name() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("windows", "x86_64") => Some("Glyphbind-windows-x64-setup.exe"),
        ("windows", "aarch64") => Some("Glyphbind-windows-arm64-setup.exe"),
        ("android", _) => Some("Glyphbind-android.apk"),
        _ => None,
    }
}

/// True when version `a` ("0.2.10") is newer than `b` ("0.2.9").
pub fn newer(a: &str, b: &str) -> bool {
    let parts = |v: &str| v.trim_start_matches('v').split('.').map(|p| p.trim().parse::<u64>().unwrap_or(0)).collect::<Vec<_>>();
    parts(a) > parts(b)
}

fn parse(body: &str) -> Result<Release> {
    let v: Value = serde_json::from_str(body).map_err(|e| bad(format!("GitHub reply: {e}")))?;
    let version = v["tag_name"].as_str().ok_or_else(|| bad("GitHub reply has no version"))?.trim_start_matches('v').to_string();
    let page = v["html_url"].as_str().unwrap_or("https://github.com/kishangeo/glyphbind/releases/latest").to_string();
    let download = installer_name().and_then(|want| {
        v["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(want)).and_then(|a| a["browser_download_url"].as_str()).map(str::to_string)
    });
    Ok(Release { version, page, download })
}

/// Asks GitHub for the newest published release (needs internet).
pub fn latest() -> Result<Release> {
    crate::net::allowed("checking for updates")?;
    let body = ureq::get(LATEST)
        .header("User-Agent", "Glyphbind")
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| bad(format!("Could not reach GitHub: {e}")))?
        .body_mut()
        .read_to_string()
        .map_err(|e| bad(format!("GitHub reply: {e}")))?;
    parse(&body)
}

/// Downloads `url` to `dest` (written under a temporary name first, so a broken download
/// never looks complete).
pub fn download(url: &str, dest: &Path) -> Result<()> {
    crate::net::allowed("downloading the update")?;
    let mut reply = ureq::get(url).header("User-Agent", "Glyphbind").call().map_err(|e| bad(format!("Could not download the update: {e}")))?;
    let mut bytes = Vec::new();
    reply
        .body_mut()
        .with_config()
        .limit(1 << 30)
        .reader()
        .read_to_end(&mut bytes)
        .map_err(|e| bad(format!("Could not download the update: {e}")))?;
    let part = dest.with_extension("part");
    std::fs::write(&part, &bytes)?;
    std::fs::rename(&part, dest)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert!(newer("0.2.10", "0.2.9"));
        assert!(newer("v1.0.0", "0.9.9"));
        assert!(newer("0.2.1", "0.2"));
        assert!(!newer("0.2.1", "0.2.1"));
        assert!(!newer("0.2.0", "0.2.1"));
    }

    #[test]
    fn reply() {
        let r = parse(r#"{"tag_name":"v9.9.9","html_url":"https://x/r","assets":[{"name":"Glyphbind-windows-x64-setup.exe","browser_download_url":"https://x/w"},{"name":"Glyphbind-android.apk","browser_download_url":"https://x/a"}]}"#).unwrap();
        assert_eq!(r.version, "9.9.9");
        assert_eq!(r.page, "https://x/r");
        assert_eq!(r.download.is_some(), installer_name().is_some_and(|n| n.contains("x64") || n.ends_with(".apk")));
    }

}
