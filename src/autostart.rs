use std::path::PathBuf;

pub const BACKGROUND_ARG: &str = "--background";

fn exe() -> Option<PathBuf> {
    std::env::current_exe().ok().and_then(|p| p.canonicalize().ok().or(Some(p)))
}

fn exe_string() -> Option<String> {
    let s = exe()?.to_string_lossy().into_owned();
    Some(s.strip_prefix(r"\\?\").map(str::to_owned).unwrap_or(s))
}

pub fn is_enabled() -> bool {
    imp::current().is_some()
}

pub fn set(enabled: bool) -> bool {
    if enabled { imp::enable() } else { imp::disable() }
    is_enabled() == enabled
}

/// Re-registers the entry when it points at a different executable, as G-Helper's StartupCheck does.
pub fn check() {
    let (Some(entry), Some(exe)) = (imp::current(), exe_string()) else { return };
    if !entry.to_lowercase().contains(&exe.to_lowercase()) {
        imp::disable();
        imp::enable();
    }
}

#[cfg(windows)]
mod imp {
    use std::os::windows::process::CommandExt;
    use std::process::{Command, Stdio};

    use super::{BACKGROUND_ARG, exe_string};

    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const VALUE: &str = "ddc-panel";

    fn run(program: &str, args: &[&str]) -> Option<Vec<u8>> {
        let out = Command::new(program)
            .args(args)
            .stdin(Stdio::null())
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .ok()?;
        out.status.success().then_some(out.stdout)
    }

    fn text(bytes: Vec<u8>) -> String {
        let ascii: Vec<u8> = bytes.into_iter().filter(|b| *b != 0).collect();
        String::from_utf8_lossy(&ascii).into_owned()
    }

    fn task_name() -> String {
        format!("ddc-panel_{}", std::env::var("USERNAME").unwrap_or_default())
    }

    fn user() -> String {
        let name = std::env::var("USERNAME").unwrap_or_default();
        match std::env::var("USERDOMAIN") {
            Ok(domain) if !domain.is_empty() => format!("{domain}\\{name}"),
            _ => name,
        }
    }

    fn escape(s: &str) -> String {
        s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
    }

    pub fn current() -> Option<String> {
        run("schtasks", &["/Query", "/TN", &task_name(), "/XML"])
            .or_else(|| run("reg", &["query", RUN_KEY, "/v", VALUE]))
            .map(text)
    }

    pub fn enable() {
        let Some(exe) = exe_string() else { return };
        let user = escape(&user());
        let xml = format!(
            r#"<?xml version="1.0" encoding="UTF-16"?>
<Task version="1.2" xmlns="http://schemas.microsoft.com/windows/2004/02/mit/task">
  <RegistrationInfo><Description>ddc-panel</Description></RegistrationInfo>
  <Triggers>
    <LogonTrigger><Enabled>true</Enabled><UserId>{user}</UserId><Delay>PT5S</Delay></LogonTrigger>
  </Triggers>
  <Principals>
    <Principal id="Author"><UserId>{user}</UserId><LogonType>InteractiveToken</LogonType><RunLevel>LeastPrivilege</RunLevel></Principal>
  </Principals>
  <Settings>
    <MultipleInstancesPolicy>IgnoreNew</MultipleInstancesPolicy>
    <DisallowStartIfOnBatteries>false</DisallowStartIfOnBatteries>
    <StopIfGoingOnBatteries>false</StopIfGoingOnBatteries>
    <ExecutionTimeLimit>PT0S</ExecutionTimeLimit>
    <Priority>7</Priority>
  </Settings>
  <Actions Context="Author">
    <Exec><Command>{exe}</Command><Arguments>{BACKGROUND_ARG}</Arguments></Exec>
  </Actions>
</Task>
"#,
            exe = escape(&exe)
        );
        let mut bytes = vec![0xFF, 0xFE];
        bytes.extend(xml.encode_utf16().flat_map(u16::to_le_bytes));
        let file = std::env::temp_dir().join("ddc-panel-task.xml");
        let created = std::fs::write(&file, bytes).is_ok()
            && run("schtasks", &["/Create", "/TN", &task_name(), "/XML", &file.to_string_lossy(), "/F"]).is_some();
        let _ = std::fs::remove_file(&file);
        if !created {
            let data = format!("\"{exe}\" {BACKGROUND_ARG}");
            let _ = run("reg", &["add", RUN_KEY, "/v", VALUE, "/t", "REG_SZ", "/d", &data, "/f"]);
        }
    }

    pub fn disable() {
        let _ = run("schtasks", &["/Delete", "/TN", &task_name(), "/F"]);
        let _ = run("reg", &["delete", RUN_KEY, "/v", VALUE, "/f"]);
    }
}

#[cfg(target_os = "linux")]
mod imp {
    use super::{BACKGROUND_ARG, exe_string};
    use std::path::PathBuf;

    fn file() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("autostart").join("ddc-panel.desktop"))
    }

    pub fn current() -> Option<String> {
        std::fs::read_to_string(file()?).ok()
    }

    pub fn enable() {
        let (Some(file), Some(exe)) = (file(), exe_string()) else { return };
        let body = format!(
            "[Desktop Entry]\nType=Application\nName=ddc-panel\nExec=\"{exe}\" {BACKGROUND_ARG}\nTerminal=false\nX-GNOME-Autostart-enabled=true\n"
        );
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, body);
    }

    pub fn disable() {
        if let Some(file) = file() {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::{BACKGROUND_ARG, exe_string};
    use std::path::PathBuf;

    const LABEL: &str = "io.github.krashkanter.ddc-panel";

    fn file() -> Option<PathBuf> {
        dirs::home_dir().map(|d| d.join("Library/LaunchAgents").join(format!("{LABEL}.plist")))
    }

    pub fn current() -> Option<String> {
        std::fs::read_to_string(file()?).ok()
    }

    pub fn enable() {
        let (Some(file), Some(exe)) = (file(), exe_string()) else { return };
        let exe = exe.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let body = format!(
            r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>{LABEL}</string>
  <key>ProgramArguments</key>
  <array><string>{exe}</string><string>{BACKGROUND_ARG}</string></array>
  <key>RunAtLoad</key><true/>
  <key>ProcessType</key><string>Interactive</string>
</dict>
</plist>
"#
        );
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, body);
    }

    pub fn disable() {
        if let Some(file) = file() {
            let _ = std::fs::remove_file(file);
        }
    }
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
mod imp {
    pub fn current() -> Option<String> {
        None
    }
    pub fn enable() {}
    pub fn disable() {}
}
