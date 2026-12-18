use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::Duration;

pub const REPO: &str = "krashkanter/ddc-panel";
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
pub const INTERVAL: Duration = Duration::from_secs(12 * 60 * 60);

#[derive(Clone, Debug)]
pub struct Release {
    pub tag: String,
    pub page: String,
    pub asset: Option<String>,
}

fn curl() -> Command {
    let mut c = Command::new("curl");
    c.stdin(Stdio::null()).stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        c.creation_flags(0x0800_0000);
    }
    c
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

pub fn check() -> Option<Release> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let out = curl()
        .args(["-fsSL", "--max-time", "20"])
        .args(["-H", "Accept: application/vnd.github+json", "-H", "User-Agent: ddc-panel"])
        .arg(url)
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).ok()?;
    let tag = v["tag_name"].as_str()?.to_owned();
    if !is_newer(&tag, VERSION) {
        return None;
    }
    let name = asset_name();
    let asset = v["assets"]
        .as_array()
        .and_then(|a| a.iter().find(|x| x["name"].as_str() == Some(name.as_str())))
        .and_then(|x| x["browser_download_url"].as_str())
        .map(str::to_owned);
    let page = v["html_url"]
        .as_str()
        .map(str::to_owned)
        .unwrap_or_else(|| format!("https://github.com/{REPO}/releases/latest"));
    Some(Release { tag, page, asset })
}

fn sibling(exe: &PathBuf, suffix: &str) -> Option<PathBuf> {
    let name = exe.file_name()?.to_string_lossy();
    Some(exe.with_file_name(format!("{name}.{suffix}")))
}

/// Downloads the release binary, swaps it with the running one and starts it.
pub fn install(url: &str) -> Result<(), String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let new = sibling(&exe, "new").ok_or("path")?;
    let old = sibling(&exe, "old").ok_or("path")?;

    let ok = curl()
        .args(["-fsSL", "--max-time", "600", "-H", "User-Agent: ddc-panel", "-o"])
        .arg(&new)
        .arg(url)
        .status()
        .map(|s| s.success())
        .unwrap_or(false);
    let size = std::fs::metadata(&new).map(|m| m.len()).unwrap_or(0);
    if !ok || size == 0 {
        let _ = std::fs::remove_file(&new);
        return Err("download failed".into());
    }

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&new, std::fs::Permissions::from_mode(0o755));
    }

    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| e.to_string())?;
    if let Err(e) = std::fs::rename(&new, &exe) {
        let _ = std::fs::rename(&old, &exe);
        return Err(e.to_string());
    }
    Command::new(&exe)
        .arg(UPDATED_ARG)
        .spawn()
        .map_err(|e| e.to_string())?;
    Ok(())
}

pub const UPDATED_ARG: &str = "--updated";

/// Removes the binary left behind by the last update.
pub fn cleanup() {
    let Some(old) = std::env::current_exe().ok().and_then(|e| sibling(&e, "old")) else { return };
    if !old.exists() {
        return;
    }
    std::thread::spawn(move || {
        for _ in 0..20 {
            if std::fs::remove_file(&old).is_ok() || !old.exists() {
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
