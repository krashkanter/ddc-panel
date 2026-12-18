use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

pub const REPO: &str = "krashkanter/ddc-panel";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);
const USER_AGENT: &str = concat!("ddc-panel/", env!("CARGO_PKG_VERSION"));
const MAX_DOWNLOAD: u64 = 256 * 1024 * 1024;

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub page: String,
    pub asset: Option<String>,
    /// Size of the asset in bytes, as listed by GitHub.
    pub size: Option<u64>,
}

fn agent(timeout: Duration) -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(timeout))
        // Split across a host's addresses, so one unreachable address costs a few
        // seconds instead of the OS connect timeout (about 21 s on Windows).
        .timeout_connect(Some(Duration::from_secs(8)))
        .user_agent(USER_AGENT)
        .build()
        .into()
}

pub fn asset_name() -> String {
    use std::env::consts::{ARCH, EXE_SUFFIX, OS};
    format!("ddc-panel-{OS}-{ARCH}{EXE_SUFFIX}")
}

fn parse(v: &str) -> Option<Vec<u64>> {
    v.trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()?
        .split('.')
        .map(|p| p.parse().ok())
        .collect()
}

pub fn is_newer(tag: &str, current: &str) -> bool {
    match (parse(tag), parse(current)) {
        (Some(a), Some(b)) => a > b,
        _ => false,
    }
}

/// Same endpoint G-Helper's AutoUpdateControl polls, pointed at this repository.
pub fn check() -> Option<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let v: serde_json::Value = agent(Duration::from_secs(20))
        .get(&url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .ok()?
        .body_mut()
        .read_json()
        .ok()?;
    let tag = v["tag_name"].as_str()?.to_owned();
    if !is_newer(&tag, VERSION) {
        return None;
    }
    let name = asset_name();
    let entry = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(name.as_str())));
    let asset = entry.and_then(|x| x["browser_download_url"].as_str()).map(str::to_owned);
    let size = entry.and_then(|x| x["size"].as_u64()).filter(|s| *s > 0);
    let page = v["html_url"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    Some(Release { tag, page, asset, size })
}

fn sibling(exe: &Path, suffix: &str) -> Option<PathBuf> {
    let name = exe.file_name()?.to_string_lossy();
    Some(exe.with_file_name(format!("{name}.{suffix}")))
}

/// Folder in the system temp directory that holds downloads until they are swapped in.
fn staging() -> PathBuf {
    std::env::temp_dir().join("ddc-panel-update")
}

fn download(url: &str, to: &Path, size: Option<u64>, progress: &AtomicU64) -> Result<(), String> {
    let mut response = agent(Duration::from_secs(600))
        .get(url)
        .header("Accept", "application/octet-stream")
        .call()
        .map_err(|e| e.to_string())?;
    let mut reader = response.body_mut().with_config().limit(MAX_DOWNLOAD).reader();
    let mut file = fs::File::create(to).map_err(|e| e.to_string())?;
    let mut buf = vec![0u8; 256 * 1024];
    let mut total = 0u64;
    loop {
        let n = reader.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        total += n as u64;
        progress.store(total, Ordering::Relaxed);
    }
    file.sync_all().map_err(|e| e.to_string())?;
    match size {
        _ if total == 0 => Err("empty download".into()),
        Some(expected) if expected != total => Err(format!("got {total} of {expected} bytes")),
        _ => Ok(()),
    }
}

/// Downloads the release binary to the temp folder, swaps it in for the running one and
/// starts it. The running file is renamed to `.old` (allowed while it runs on Windows and
/// Unix) and the download is copied to its place, so the temp folder may be on another drive.
pub fn install(url: &str, size: Option<u64>, progress: &AtomicU64) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = sibling(&exe, "old").ok_or("path")?;
    let dir = staging();
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let staged = dir.join(format!("{}.{}", asset_name(), std::process::id()));

    if let Err(e) = download(url, &staged, size, progress) {
        let _ = fs::remove_file(&staged);
        return Err(e);
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&staged, fs::Permissions::from_mode(0o755));
    }

    let _ = fs::remove_file(&old);
    if let Err(e) = fs::rename(&exe, &old) {
        let _ = fs::remove_file(&staged);
        return Err(e.to_string());
    }
    if let Err(e) = fs::copy(&staged, &exe) {
        let _ = fs::remove_file(&exe);
        let _ = fs::rename(&old, &exe);
        let _ = fs::remove_file(&staged);
        return Err(e.to_string());
    }
    let _ = fs::remove_file(&staged);
    Command::new(&exe)
        .arg(UPDATED_ARG)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub const UPDATED_ARG: &str = "--updated";

/// Removes what earlier updates left behind: the previous binary, stale downloads in the
/// temp folder and `.new` files from versions that downloaded next to the exe.
pub fn cleanup() {
    let exe = std::env::current_exe().ok();
    if let Some(new) = exe.as_ref().and_then(|e| sibling(e, "new")) {
        let _ = fs::remove_file(new);
    }
    if let Ok(entries) = fs::read_dir(staging()) {
        for entry in entries.flatten() {
            let _ = fs::remove_file(entry.path());
        }
    }
    let Some(old) = exe.and_then(|e| sibling(&e, "old")) else { return };
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..20 {
            if fs::remove_file(&old).is_ok() || !old.exists() {
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::is_newer;

    #[test]
    fn versions() {
        assert!(is_newer("v0.3.0", "0.2.0"));
        assert!(is_newer("v0.10.0", "0.9.5"));
        assert!(is_newer("1.0", "0.9.9"));
        assert!(!is_newer("v0.2.0", "0.2.0"));
        assert!(!is_newer("v0.1.9", "0.2.0"));
        assert!(!is_newer("nightly", "0.2.0"));
    }
}
