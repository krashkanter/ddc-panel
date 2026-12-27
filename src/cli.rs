//! Terminal commands. Any argument other than the app's own launch flags lands here,
//! and the process exits without opening a window or a tray icon.

use std::collections::BTreeMap;

use crate::config::Config;
use crate::ddc::{self, AUTO_INPUT, Feature, INPUT, Kind, Monitor};
use crate::{autostart, instance, update};

const HELP: &str = "\
Monitor control over DDC/CI.

Usage: ddc-panel [OPTIONS]

Without options the panel opens.

  --list                 Show monitors, settings, allowed values and profiles
  --get NAME             Print one setting
  --set NAME=VALUE       Change a setting; +N and -N step sliders
  --profile NAME         Apply a saved profile
  --monitor NAME|NUMBER  Monitor to use (default: the first one)
  --background           Start the app without opening its window
  -h, --help             Show this help
  -V, --version          Show the version

--set, --profile and --get can be repeated and combined. Changes are made first.

Examples:
  ddc-panel --set brightness=40 --set contrast=50
  ddc-panel --set brightness=-10
  ddc-panel --set input=hdmi
  ddc-panel --profile Night
";

#[derive(Debug, PartialEq)]
enum Change {
    Set(String, String),
    Profile(String),
}

#[derive(Debug, Default, PartialEq)]
struct Request {
    help: bool,
    version: bool,
    list: bool,
    monitor: Option<String>,
    changes: Vec<Change>,
    gets: Vec<String>,
}

/// Runs the command line and returns the exit code, or `None` when the app should start.
pub fn run(args: &[String]) -> Option<i32> {
    // Finder may pass -psn_... to apps it launches.
    let launch = |a: &String| a == autostart::BACKGROUND_ARG || a == update::UPDATED_ARG || a.starts_with("-psn");
    if args.iter().all(launch) {
        return None;
    }
    attach_console();
    let request = match parse(args) {
        Ok(r) => r,
        Err(e) => {
            eprintln!("ddc-panel: {e}\nTry 'ddc-panel --help'.");
            return Some(2);
        }
    };
    Some(match execute(&request) {
        Ok(()) => 0,
        Err(e) => {
            eprintln!("ddc-panel: {e}");
            1
        }
    })
}

/// Release builds on Windows have no console of their own, so borrow the caller's.
fn attach_console() {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        unsafe extern "system" {
            fn AttachConsole(process: u32) -> i32;
        }
        const PARENT: u32 = u32::MAX;
        unsafe { AttachConsole(PARENT) };
    }
}

fn parse(args: &[String]) -> Result<Request, String> {
    let mut r = Request::default();
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((f, v)) => (f, Some(v.to_owned())),
            None => (arg.as_str(), None),
        };
        if matches!(flag, "--get" | "--set" | "--profile" | "--monitor") {
            let value = inline
                .or_else(|| args.next().cloned())
                .filter(|v| !v.is_empty())
                .ok_or_else(|| format!("{flag} needs a value"))?;
            match flag {
                "--get" => r.gets.push(value),
                "--profile" => r.changes.push(Change::Profile(value)),
                "--monitor" => r.monitor = Some(value),
                _ => {
                    let (name, value) = value
                        .split_once('=')
                        .ok_or_else(|| format!("--set needs NAME=VALUE, got '{value}'"))?;
                    r.changes.push(Change::Set(name.to_owned(), value.to_owned()));
                }
            }
            continue;
        }
        match arg.as_str() {
            "--list" => r.list = true,
            "--help" | "-h" => r.help = true,
            "--version" | "-V" => r.version = true,
            _ => return Err(format!("unknown option '{arg}'")),
        }
    }
    if !(r.help || r.version || r.list) && r.changes.is_empty() && r.gets.is_empty() {
        return Err("nothing to do; add --list, --get, --set or --profile".into());
    }
    Ok(r)
}

fn execute(r: &Request) -> Result<(), String> {
    if r.help {
        print!("{HELP}");
        return Ok(());
    }
    if r.version {
        println!("ddc-panel {}", update::VERSION);
        return Ok(());
    }

    let mut found = ddc::scan();
    if found.is_empty() {
        return Err("no monitor answered over DDC/CI".into());
    }
    let config = Config::load();
    let names: Vec<String> = found.iter().map(|(m, _)| m.name.clone()).collect();
    let chosen = r.monitor.as_deref().map(|want| select(&names, want)).transpose()?;

    if !r.changes.is_empty() || !r.gets.is_empty() {
        let (monitor, display) = &mut found[chosen.unwrap_or(0)];
        // Resolve everything before writing, so a typo changes nothing.
        let writes = resolve(monitor, &config, &r.changes)?;
        let gets = r.gets.iter().map(|n| feature(monitor, n)).collect::<Result<Vec<_>, _>>()?;

        let mut done = BTreeMap::new();
        let mut failed = None;
        for (code, value) in writes {
            if let Err(e) = ddc::write(display, code, value) {
                failed = Some(format!("could not set {}: {e}", slug(ddc::feature_name(code))));
                break;
            }
            // The app never restores the input, so it doesn't need to hear about it.
            if code != INPUT {
                done.insert(code, value);
            }
        }
        if !done.is_empty() {
            instance::notify_set(&monitor.key, &done);
        }
        if let Some(e) = failed {
            return Err(e);
        }
        for f in gets {
            println!("{}", label(f, f.value, monitor.benq));
        }
    }

    if r.list {
        for (i, (m, _)) in found.iter().enumerate() {
            if chosen.is_none_or(|c| c == i) {
                print_monitor(i, m, &config);
            }
        }
    }
    Ok(())
}

fn print_monitor(index: usize, m: &Monitor, config: &Config) {
    println!("{}: {}", index + 1, m.name);
    for f in &m.features {
        let allowed = match f.kind {
            Kind::Range => format!("0-{}", f.max),
            Kind::Choice => f.options.iter().map(|&o| label(f, o as u16, m.benq)).collect::<Vec<_>>().join(", "),
        };
        println!("  {:<12} {:<10} ({allowed})", slug(ddc::feature_name(f.code)), label(f, f.value, m.benq));
    }
    if let Some(profiles) = config.profiles.get(&m.key).filter(|p| !p.is_empty()) {
        let names: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
        println!("  {:<12} {}", "profiles", names.join(", "));
    }
}

/// "Blue light", "blue-light" and "BLUE_LIGHT" all name the same thing.
fn norm(s: &str) -> String {
    s.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn slug(s: &str) -> String {
    s.to_lowercase().replace(' ', "-")
}

fn select(names: &[String], want: &str) -> Result<usize, String> {
    if let Some(i) = names.iter().position(|n| norm(n) == norm(want)) {
        return Ok(i);
    }
    match want.parse::<usize>() {
        Ok(n) if (1..=names.len()).contains(&n) => Ok(n - 1),
        _ => Err(format!("no monitor '{want}'; found: {}", names.join(", "))),
    }
}

fn feature<'a>(m: &'a Monitor, name: &str) -> Result<&'a Feature, String> {
    m.features.iter().find(|f| norm(ddc::feature_name(f.code)) == norm(name)).ok_or_else(|| {
        let known: Vec<String> = m.features.iter().map(|f| slug(ddc::feature_name(f.code))).collect();
        format!("{} has no setting '{name}'; it has: {}", m.name, known.join(", "))
    })
}

fn label(f: &Feature, value: u16, benq: bool) -> String {
    if f.kind == Kind::Range {
        return value.to_string();
    }
    if f.code == AUTO_INPUT {
        return if value == 0 { "off" } else { "on" }.into();
    }
    let name = ddc::option_name(f.code, value as u8, benq);
    // Codes without a name come back as bare hex.
    if name == format!("{value:02X}") { format!("0x{name}") } else { slug(&name) }
}

fn value(f: &Feature, text: &str, benq: bool) -> Result<u16, String> {
    let name = slug(ddc::feature_name(f.code));
    if f.kind == Kind::Range {
        let bad = || format!("{name} takes 0-{}, +N or -N, got '{text}'", f.max);
        let n: i32 = text.parse().map_err(|_| bad())?;
        if text.starts_with(['+', '-']) {
            return Ok((f.value as i32).saturating_add(n).clamp(0, f.max as i32) as u16);
        }
        return u16::try_from(n).ok().filter(|v| *v <= f.max).ok_or_else(bad);
    }
    let named = f.options.iter().map(|&o| o as u16).find(|&o| norm(&label(f, o, benq)) == norm(text));
    let number = match text.strip_prefix("0x") {
        Some(hex) => u8::from_str_radix(hex, 16).ok(),
        None => text.parse().ok(),
    };
    named.or(number.filter(|n| f.options.contains(n)).map(u16::from)).ok_or_else(|| {
        let all: Vec<String> = f.options.iter().map(|&o| label(f, o as u16, benq)).collect();
        format!("{name} takes {}, got '{text}'", all.join(", "))
    })
}

/// Turns the changes into writes in the order given, tracking values so steps add up.
fn resolve(m: &mut Monitor, config: &Config, changes: &[Change]) -> Result<Vec<(u8, u16)>, String> {
    let mut writes = Vec::new();
    for change in changes {
        let values: Vec<(u8, u16)> = match change {
            Change::Set(name, text) => {
                let f = feature(m, name)?;
                vec![(f.code, value(f, text, m.benq)?)]
            }
            Change::Profile(name) => {
                let profiles = config.profiles.get(&m.key).map(Vec::as_slice).unwrap_or_default();
                let profile = profiles.iter().find(|p| norm(&p.name) == norm(name)).ok_or_else(|| {
                    let known: Vec<&str> = profiles.iter().map(|p| p.name.as_str()).collect();
                    if known.is_empty() {
                        format!("no profiles saved for {}; open the panel once to create them", m.name)
                    } else {
                        format!("no profile '{name}'; found: {}", known.join(", "))
                    }
                })?;
                profile.values.iter().map(|(c, v)| (*c, *v)).filter(|(c, _)| m.feature(*c).is_some()).collect()
            }
        };
        for (code, value) in values {
            if let Some(f) = m.feature_mut(code) {
                f.value = value;
            }
            writes.push((code, value));
        }
    }
    Ok(writes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Profile;
    use crate::ddc::{BRIGHTNESS, CONTRAST};

    fn args(s: &str) -> Vec<String> {
        s.split_whitespace().map(str::to_owned).collect()
    }

    fn set(name: &str, value: &str) -> Change {
        Change::Set(name.into(), value.into())
    }

    fn monitor() -> Monitor {
        let range = |code, value| Feature { code, kind: Kind::Range, value, max: 100, options: Vec::new() };
        let choice = |code, value, options| Feature { code, kind: Kind::Choice, value, max: 0, options };
        Monitor {
            index: 0,
            key: "GW".into(),
            name: "GW".into(),
            benq: true,
            features: vec![range(BRIGHTNESS, 50), range(CONTRAST, 50), choice(INPUT, 0x11, vec![1, 0x11, 0x77]), choice(AUTO_INPUT, 1, vec![0, 1])],
            usage_hours: None,
            firmware: None,
        }
    }

    fn writes(changes: &[Change]) -> Result<Vec<(u8, u16)>, String> {
        let mut config = Config::default();
        // 0x87 is not on this monitor and must be skipped.
        let values = [(BRIGHTNESS, 15), (0x87, 3)].into();
        config.profiles.insert("GW".into(), vec![Profile { name: "Night".into(), values }]);
        resolve(&mut monitor(), &config, changes)
    }

    #[test]
    fn launch_flags_start_the_app() {
        assert_eq!(run(&[]), None);
        assert_eq!(run(&args("--background")), None);
        assert_eq!(run(&args("--updated")), None);
        assert_eq!(run(&args("-psn_0_1234")), None);
    }

    #[test]
    fn parses_both_spellings() {
        let want = vec![set("brightness", "40"), Change::Profile("Night".into())];
        assert_eq!(parse(&args("--set brightness=40 --profile Night")).unwrap().changes, want);
        assert_eq!(parse(&args("--set=brightness=40 --profile=Night")).unwrap().changes, want);
        assert_eq!(parse(&args("--set brightness=-10")).unwrap().changes, vec![set("brightness", "-10")]);
    }

    #[test]
    fn rejects_bad_usage() {
        for bad in ["--set", "--set brightness", "--profile", "--nope", "night", "--monitor 1", "--list=x"] {
            assert!(parse(&args(bad)).is_err(), "{bad}");
        }
    }

    #[test]
    fn resolves_values() {
        assert_eq!(writes(&[set("Brightness", "40")]), Ok(vec![(BRIGHTNESS, 40)]));
        assert_eq!(writes(&[set("brightness", "-80")]), Ok(vec![(BRIGHTNESS, 0)]));
        assert_eq!(writes(&[set("brightness", "+80")]), Ok(vec![(BRIGHTNESS, 100)]));
        assert_eq!(writes(&[set("input", "HDMI")]), Ok(vec![(INPUT, 0x11)]));
        assert_eq!(writes(&[set("input", "0x77")]), Ok(vec![(INPUT, 0x77)]));
        assert_eq!(writes(&[set("auto-input", "off")]), Ok(vec![(AUTO_INPUT, 0)]));
        assert_eq!(writes(&[Change::Profile("night".into()), set("brightness", "+5")]), Ok(vec![(BRIGHTNESS, 15), (BRIGHTNESS, 20)]));
    }

    #[test]
    fn rejects_bad_values() {
        for (n, v) in [("brightness", "101"), ("brightness", "x"), ("input", "dp"), ("input", "2"), ("nope", "1")] {
            assert!(writes(&[set(n, v)]).is_err(), "{n}={v}");
        }
        assert!(writes(&[Change::Profile("Day".into())]).is_err());
    }

    #[test]
    fn selects_monitors() {
        let names = ["GW2291".to_owned(), "U2720Q".to_owned()];
        assert_eq!(select(&names, "u2720q"), Ok(1));
        assert_eq!(select(&names, "1"), Ok(0));
        assert!(select(&names, "0").is_err());
        assert!(select(&names, "3").is_err());
    }
}
