//! Updates of the desktop app itself, from the project's GitHub releases.
//!
//! The app asks GitHub for the latest release and offers it when it is newer. Installing
//! downloads the installer for this system: on Linux the AppImage replaces the running one (the
//! `APPIMAGE` file), on Windows the setup program runs in passive mode. Other installs (a .deb,
//! an .rpm, a build from source) are told where to download the new version.

use serde_json::{json, Value};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

/// Where releases are published.
const REPO: &str = "RedSoftCode/LumiFlow";
/// Current version, the same as the app's (tauri.conf.json and Cargo.toml).
pub const CURRENT: &str = env!("CARGO_PKG_VERSION");

/// Download progress of the running install, in percent.
pub static PROGRESS: AtomicU32 = AtomicU32::new(0);

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(10))
        .timeout_read(Duration::from_secs(60))
        .user_agent(concat!("Lumiflow/", env!("CARGO_PKG_VERSION")))
        .build()
}

/// The installer this copy of Lumiflow can replace itself with, by its file name.
fn wanted_asset(name: &str) -> bool {
    if cfg!(target_os = "windows") {
        name.ends_with("-setup.exe")
    } else if cfg!(target_os = "linux") {
        std::env::var_os("APPIMAGE").is_some() && name.ends_with(".AppImage")
    } else {
        false
    }
}

/// Picks what matters from GitHub's answer for the latest release.
fn read_release(r: &Value) -> Value {
    let tag = r["tag_name"].as_str().unwrap_or("");
    let latest = tag.trim_start_matches('v').to_string();
    let available = !latest.is_empty() && lumiflow_core::lamp::newer(&latest, CURRENT);
    let asset = r["assets"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|a| a["name"].as_str().is_some_and(wanted_asset))
        .map(|a| json!({"url": a["browser_download_url"], "name": a["name"], "size": a["size"]}));
    json!({
        "current": CURRENT,
        "latest": latest,
        "available": available,
        "notes": r["body"].as_str().unwrap_or(""),
        "page": r["html_url"].as_str().unwrap_or(""),
        "can_install": available && asset.is_some(),
        "asset": asset,
    })
}

/// Asks GitHub for the latest published version.
pub fn check() -> Result<Value, String> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let resp = agent()
        .get(&url)
        .set("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| match e {
            ureq::Error::Status(404, _) => "no published version yet".to_string(),
            e => format!("GitHub is not reachable: {e}"),
        })?;
    let text = resp.into_string().map_err(|e| e.to_string())?;
    let body: Value = serde_json::from_str(&text).map_err(|e| e.to_string())?;
    Ok(read_release(&body))
}

/// Downloads `url` into `path`, reporting progress in [`PROGRESS`].
fn download(url: &str, size: u64, path: &std::path::Path) -> Result<(), String> {
    PROGRESS.store(0, Ordering::Relaxed);
    let resp = agent().get(url).call().map_err(|e| format!("download failed: {e}"))?;
    let total = resp
        .header("Content-Length")
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(size)
        .max(1);
    let mut reader = resp.into_reader();
    let mut file = std::fs::File::create(path).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 64 * 1024];
    let mut done: u64 = 0;
    loop {
        let n = reader.read(&mut buf).map_err(|e| format!("download failed: {e}"))?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        done += n as u64;
        PROGRESS.store(((done * 100) / total).min(100) as u32, Ordering::Relaxed);
    }
    file.sync_all().map_err(|e| e.to_string())?;
    if size > 0 && done != size {
        return Err("the download is incomplete, try again".into());
    }
    Ok(())
}

/// Downloads the new version and starts it. The caller quits the app once this returns.
pub fn install(url: &str, size: u64) -> Result<(), String> {
    if !url.starts_with(&format!("https://github.com/{REPO}/releases/download/")) {
        return Err("unexpected download address".into());
    }
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::fs::PermissionsExt;
        let target = std::env::var_os("APPIMAGE")
            .map(std::path::PathBuf::from)
            .ok_or("this copy of Lumiflow is not an AppImage")?;
        // the new file is written next to the running one, then swapped in a single step
        let mut tmp = target.clone().into_os_string();
        tmp.push(".new");
        let tmp = std::path::PathBuf::from(tmp);
        download(url, size, &tmp)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))
            .map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &target).map_err(|e| {
            let _ = std::fs::remove_file(&tmp);
            format!("cannot replace {}: {e}", target.display())
        })?;
        // start the new version a moment after this one has quit and freed the USB port
        std::process::Command::new("sh")
            .arg("-c")
            .arg("sleep 1; exec \"$0\"")
            .arg(&target)
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(target_os = "windows")]
    {
        let path = std::env::temp_dir().join("Lumiflow-update-setup.exe");
        download(url, size, &path)?;
        // passive: progress bar only, no questions; the installer restarts Lumiflow
        std::process::Command::new(&path)
            .arg("/P")
            .spawn()
            .map_err(|e| e.to_string())?;
        Ok(())
    }
    #[cfg(not(any(target_os = "linux", target_os = "windows")))]
    {
        let _ = (url, size);
        Err("updates are not supported on this system".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_newer_release_is_offered() {
        let r = json!({
            "tag_name": "v99.0.0", "body": "notes", "html_url": "https://github.com/x",
            "assets": [{"name": "Lumiflow_99.0.0_amd64.deb", "browser_download_url": "u1", "size": 1}]
        });
        let v = read_release(&r);
        assert_eq!(v["latest"], "99.0.0");
        assert_eq!(v["available"], true);
        assert_eq!(v["notes"], "notes");
        // a .deb is never installed by the app itself
        assert_eq!(v["can_install"], false);
    }

    #[test]
    fn the_same_or_an_older_release_is_not_offered() {
        for tag in [format!("v{CURRENT}"), "v0.0.1".to_string(), String::new()] {
            let v = read_release(&json!({"tag_name": tag, "assets": []}));
            assert_eq!(v["available"], false, "{tag}");
        }
    }
}
