use std::collections::BTreeMap;
use std::fs;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::ddc::{BRIGHTNESS, CONTRAST, Kind, MODE, Monitor};
use crate::theme::ThemeMode;

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Profile {
    pub name: String,
    pub values: BTreeMap<u8, u16>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
pub struct Config {
    #[serde(default)]
    pub theme: ThemeMode,
    #[serde(default)]
    pub profiles: BTreeMap<String, Vec<Profile>>,
}

fn path() -> Option<PathBuf> {
    dirs::config_dir().map(|d| d.join("ddc-panel").join("config.json"))
}

impl Config {
    pub fn load() -> Self {
        path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(p) = path() else { return };
        if let Some(dir) = p.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Ok(s) = serde_json::to_string_pretty(self) {
            let _ = fs::write(p, s);
        }
    }

    pub fn profiles_for(&mut self, monitor: &Monitor) -> &mut Vec<Profile> {
        self.profiles
            .entry(monitor.key.clone())
            .or_insert_with(|| defaults(monitor))
    }
}

pub fn snapshot(monitor: &Monitor) -> BTreeMap<u8, u16> {
    monitor
        .features
        .iter()
        .filter(|f| f.kind == Kind::Range || f.code == MODE)
        .map(|f| (f.code, f.value))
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
