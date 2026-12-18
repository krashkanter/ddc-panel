//! Embeds the app icon and version info in the Windows exe.
//! gpui loads icon resource 1 for the window and taskbar, so this also sets those.

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

#[path = "src/icon.rs"]
mod icon;

const SIZES: [u32; 8] = [16, 20, 24, 32, 40, 48, 64, 256];

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=src/icon.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows")
        || env::var("CARGO_CFG_TARGET_ENV").as_deref() != Ok("msvc")
    {
        return;
    }

    let out = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    fs::write(out.join("app.ico"), ico()).expect("write app.ico");
    fs::write(out.join("app.rc"), rc_script()).expect("write app.rc");

    let Some(rc) = find_rc() else {
        println!("cargo:warning=rc.exe not found, so the exe has no icon");
        return;
    };
    let ok = Command::new(rc)
        .current_dir(&out)
        .args(["/nologo", "/fo", "app.res", "app.rc"])
        .status()
        .is_ok_and(|s| s.success());
    if ok {
        println!("cargo:rustc-link-arg-bins={}", out.join("app.res").display());
    } else {
        println!("cargo:warning=rc.exe failed, so the exe has no icon");
    }
}

/// Multi-size .ico with 32-bit BGRA bitmaps.
fn ico() -> Vec<u8> {
    let images: Vec<Vec<u8>> = SIZES.iter().map(|&s| bitmap(s)).collect();
    let mut data = Vec::new();
    data.extend(0u16.to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend((SIZES.len() as u16).to_le_bytes());
    let mut offset = 6 + 16 * SIZES.len() as u32;
    for (&size, image) in SIZES.iter().zip(&images) {
        let dim = if size >= 256 { 0 } else { size as u8 };
        data.extend([dim, dim, 0, 0]);
        data.extend(1u16.to_le_bytes());
        data.extend(32u16.to_le_bytes());
        data.extend((image.len() as u32).to_le_bytes());
        data.extend(offset.to_le_bytes());
        offset += image.len() as u32;
    }
    for image in images {
        data.extend(image);
    }
    data
}

fn bitmap(size: u32) -> Vec<u8> {
    let rgba = icon::rgba(size);
    let mask_row = size.div_ceil(32) * 4;
    let mut data = Vec::new();
    data.extend(40u32.to_le_bytes());
    data.extend((size as i32).to_le_bytes());
    data.extend((size as i32 * 2).to_le_bytes());
    data.extend(1u16.to_le_bytes());
    data.extend(32u16.to_le_bytes());
    data.extend(0u32.to_le_bytes());
    data.extend((size * size * 4 + mask_row * size).to_le_bytes());
    data.extend([0u8; 16]);
    for y in (0..size).rev() {
        for x in 0..size {
            let i = ((y * size + x) * 4) as usize;
            data.extend([rgba[i + 2], rgba[i + 1], rgba[i], rgba[i + 3]]);
        }
    }
    data.extend(vec![0u8; (mask_row * size) as usize]);
    data
}

fn rc_script() -> String {
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let mut parts: Vec<u16> = version.split('.').map(|p| p.parse().unwrap_or(0)).collect();
    parts.resize(4, 0);
    let numeric = parts.iter().map(u16::to_string).collect::<Vec<_>>().join(",");
    format!(
        r#"1 ICON "app.ico"
1 VERSIONINFO
FILEVERSION {numeric}
PRODUCTVERSION {numeric}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904B0"
    BEGIN
      VALUE "FileDescription", "ddc-panel"
      VALUE "ProductName", "ddc-panel"
      VALUE "FileVersion", "{version}"
      VALUE "ProductVersion", "{version}"
      VALUE "OriginalFilename", "ddc-panel.exe"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#
    )
}

/// Finds rc.exe from the Windows SDK, preferring the host architecture.
fn find_rc() -> Option<PathBuf> {
    if let Some(rc) = env::var_os("RC").map(PathBuf::from).filter(|p| p.is_file()) {
        return Some(rc);
    }
    let host = env::var("HOST").unwrap_or_default();
    let arches: &[&str] = if host.starts_with("aarch64") { &["arm64", "x64", "x86"] } else { &["x64", "x86", "arm64"] };
    let kits = env::var_os("ProgramFiles(x86)")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(r"C:\Program Files (x86)"))
        .join(r"Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(&kits)
        .ok()?
        .filter_map(|e| e.ok().map(|e| e.path()))
        .filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| n.starts_with("10.")))
        .collect();
    versions.sort_by_key(|p| version_key(p));
    for dir in versions.iter().rev().map(PathBuf::as_path).chain([kits.as_path()]) {
        for arch in arches {
            let rc = dir.join(arch).join("rc.exe");
            if rc.is_file() {
                return Some(rc);
            }
        }
    }
    None
}

fn version_key(path: &Path) -> Vec<u32> {
    path.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .split('.')
        .map(|p| p.parse().unwrap_or(0))
        .collect()
}
