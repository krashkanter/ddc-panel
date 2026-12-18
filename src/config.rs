use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ddc::{AMA, BRIGHTNESS, CONTRAST, Kind, MODE, Monitor, RGB_RANGE};
use crate::theme::ThemeMode;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub values: BTreeMap<u8, u16>,
}

fn yes() -> bool {
    true
}

#[derive(Debug, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default = "yes")]
    pub restore: bool,
    #[serde(default = "yes")]
    pub updates: bool,
    #[serde(default)]
    pub skip_version: Option<String>,
    #[serde(default)]
    pub profiles: BTreeMap<String, Vec<Profile>>,
    #[serde(default)]
    pub saved: BTreeMap<String, BTreeMap<u8, u16>>,
}

impl Default for Config {
    fn default() -> Self {
        Config {
            theme: ThemeMode::default(),
            restore: true,
            updates: true,
            skip_version: None,
            profiles: BTreeMap::new(),
            saved: BTreeMap::new(),
        }
    }
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("ddc-panel").join("config.json"))
}

fn read(path: &PathBuf) -> Option<Config> {
    fs::read_to_string(path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
}

impl Config {
    pub fn load() -> Self {
        let Some(p) = path() else { return Self::default() };
        read(&p)
            .or_else(|| read(&p.with_extension("json.bak")))
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        let Ok(json) = serde_json::to_string_pretty(self) else { return };
        let tmp = p.with_extension("json.tmp");
        if fs::write(&tmp, json).is_err() {
            return;
        }
        if read(&p).is_some() {
            let _ = fs::copy(&p, p.with_extension("json.bak"));
        }
        if fs::rename(&tmp, &p).is_err() {
            let _ = fs::remove_file(&p);
            let _ = fs::rename(&tmp, &p);
        }
    }

    pub fn profiles_for(&mut self, monitor: &Monitor) -> &mut Vec<Profile> {
        self.profiles
            .entry(monitor.key.clone())
            .or_insert_with(|| defaults(monitor))
    }

    pub fn remember(&mut self, monitor: &Monitor) {
        self.saved.insert(monitor.key.clone(), snapshot(monitor));
    }
}

pub fn snapshot(monitor: &Monitor) -> BTreeMap<u8, u16> {
    monitor
        .features
        .iter()
        .filter(|f| f.kind == Kind::Range || f.code == MODE || f.code == AMA || f.code == RGB_RANGE)
        .map(|f| (f.code, f.value))
        .collect()
}

pub fn drift(saved: &BTreeMap<u8, u16>, monitor: &Monitor) -> BTreeMap<u8, u16> {
    saved
        .iter()
        .filter(|(code, v)| monitor.feature(**code).is_some_and(|f| f.value != **v))
        .map(|(c, v)| (*c, *v))
        .collect()
}

pub fn matches(profile: &Profile, monitor: &Monitor) -> bool {
    !profile.values.is_empty()
        && profile
            .values
            .iter()
            .all(|(code, v)| monitor.feature(*code).is_some_and(|f| f.value == *v))
}

fn defaults(monitor: &Monitor) -> Vec<Profile> {
    let scaled = |code: u8, pct: u32| {
        monitor
            .feature(code)
            .map(|f| (code, ((f.max as u32 * pct) / 100) as u16))
    };
    let preset = |name: &str, b: u32, c: u32| Profile {
        name: name.into(),
        values: [scaled(BRIGHTNESS, b), scaled(CONTRAST, c)]
            .into_iter()
            .flatten()
            .collect(),
    };
    vec![preset("Day", 80, 50), preset("Night", 15, 45)]
}

pub fn next_name(profiles: &[Profile]) -> String {
    (1..)
        .map(|n| format!("Profile {n}"))
        .find(|name| profiles.iter().all(|p| &p.name != name))
        .unwrap()
}
