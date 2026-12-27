use std::collections::BTreeMap;
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use ddc_hi::{Ddc, Display};

pub const BRIGHTNESS: u8 = 0x10;
pub const CONTRAST: u8 = 0x12;
pub const RED: u8 = 0x16;
pub const GREEN: u8 = 0x18;
pub const BLUE: u8 = 0x1A;
pub const INPUT: u8 = 0x60;
pub const VOLUME: u8 = 0x62;
pub const SHARPNESS: u8 = 0x87;
pub const USAGE: u8 = 0xC0;
pub const FIRMWARE: u8 = 0xC9;
pub const MODE: u8 = 0xDC;
pub const FACTORY_RESET: u8 = 0x04;
// BenQ-specific codes, mapped on a GW2291 by changing the OSD and diffing reads.
pub const LOW_BLUE: u8 = 0x19;
pub const AMA: u8 = 0xF0;
pub const RGB_RANGE: u8 = 0xEE;
pub const AUTO_INPUT: u8 = 0xF6;

const RANGES: [u8; 7] = [BRIGHTNESS, CONTRAST, SHARPNESS, VOLUME, RED, GREEN, BLUE];
const CHOICES: [u8; 2] = [INPUT, MODE];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Range,
    Choice,
}

#[derive(Clone, Debug)]
pub struct Feature {
    pub code: u8,
    pub kind: Kind,
    pub value: u16,
    pub max: u16,
    pub options: Vec<u8>,
}

#[derive(Clone, Debug)]
pub struct Monitor {
    pub index: usize,
    pub key: String,
    pub name: String,
    pub benq: bool,
    pub features: Vec<Feature>,
    pub usage_hours: Option<u32>,
    pub firmware: Option<String>,
}

impl Monitor {
    pub fn feature(&self, code: u8) -> Option<&Feature> {
        self.features.iter().find(|f| f.code == code)
    }

    pub fn feature_mut(&mut self, code: u8) -> Option<&mut Feature> {
        self.features.iter_mut().find(|f| f.code == code)
    }
}

pub enum Command {
    Refresh,
    Set { monitor: usize, code: u8, value: u16 },
    Apply { monitor: usize, values: BTreeMap<u8, u16> },
}

pub enum Event {
    Monitors(Vec<Monitor>),
}

pub fn spawn() -> (Sender<Command>, Receiver<Event>) {
    let (cmd_tx, cmd_rx) = mpsc::channel::<Command>();
    let (evt_tx, evt_rx) = mpsc::channel::<Event>();
    thread::Builder::new()
        .name("ddc".into())
        .spawn(move || worker(cmd_rx, evt_tx))
        .expect("failed to start ddc worker");
    (cmd_tx, evt_rx)
}

fn worker(rx: Receiver<Command>, tx: Sender<Event>) {
    let mut displays: Vec<(usize, Display)> = Vec::new();
    while let Ok(first) = rx.recv() {
        let mut batch = vec![first];
        loop {
            match rx.try_recv() {
                Ok(cmd) => batch.push(cmd),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => return,
            }
        }

        let mut refresh = false;
        let mut writes: Vec<(usize, u8, u16)> = Vec::new();
        for cmd in batch {
            match cmd {
                Command::Refresh => refresh = true,
                Command::Set { monitor, code, value } => push_write(&mut writes, monitor, code, value),
                Command::Apply { monitor, values } => {
                    for (code, value) in values {
                        push_write(&mut writes, monitor, code, value);
                    }
                }
            }
        }

        for (monitor, code, value) in writes {
            if let Some((_, d)) = displays.iter_mut().find(|(i, _)| *i == monitor) {
                let _ = d.handle.set_vcp_feature(code, value);
                if code == FACTORY_RESET {
                    refresh = true;
                }
            }
        }

        if refresh {
            displays.clear();
            let mut monitors = Vec::new();
            for (m, display) in scan() {
                displays.push((m.index, display));
                monitors.push(m);
            }
            if tx.send(Event::Monitors(monitors)).is_err() {
                return;
            }
        }
    }
}

/// Finds every monitor that answers and reads its settings.
pub fn scan() -> Vec<(Monitor, Display)> {
    Display::enumerate()
        .into_iter()
        .enumerate()
        .filter_map(|(index, mut display)| probe(index, &mut display).map(|m| (m, display)))
        .collect()
}

pub fn write(display: &mut Display, code: u8, value: u16) -> Result<(), String> {
    display.handle.set_vcp_feature(code, value).map_err(|e| e.to_string())
}

fn push_write(writes: &mut Vec<(usize, u8, u16)>, monitor: usize, code: u8, value: u16) {
    if let Some(w) = writes.iter_mut().find(|w| w.0 == monitor && w.1 == code) {
        w.2 = value;
    } else {
        writes.push((monitor, code, value));
    }
}

fn probe(index: usize, display: &mut Display) -> Option<Monitor> {
    let caps = display.handle.capabilities().ok();

    let mut features = Vec::new();
    for code in RANGES {
        let listed = caps.as_ref().map(|c| c.vcp_features.contains_key(&code));
        if listed == Some(false) {
            continue;
        }
        if let Ok(v) = display.handle.get_vcp_feature(code) {
            if v.maximum() > 0 {
                features.push(Feature { code, kind: Kind::Range, value: v.value(), max: v.maximum(), options: Vec::new() });
            }
        }
    }
    if let Some(caps) = caps.as_ref() {
        for code in CHOICES {
            let Some(desc) = caps.vcp_features.get(&code) else { continue };
            let options: Vec<u8> = desc.values().copied().collect();
            if options.len() < 2 {
                continue;
            }
            if let Ok(v) = display.handle.get_vcp_feature(code) {
                features.push(Feature { code, kind: Kind::Choice, value: v.value() & 0xFF, max: v.maximum(), options });
            }
        }
    }

    if features.is_empty() {
        return None;
    }

    let benq = is_benq(&display.info, caps.as_ref().and_then(|c| c.model.as_deref()));
    if benq {
        if let Some(caps) = caps.as_ref() {
            if caps.vcp_features.contains_key(&LOW_BLUE) {
                if let Ok(v) = display.handle.get_vcp_feature(LOW_BLUE) {
                    if v.maximum() > 0 {
                        features.push(Feature { code: LOW_BLUE, kind: Kind::Range, value: v.value(), max: v.maximum(), options: Vec::new() });
                    }
                }
            }
            for code in [AMA, RGB_RANGE, AUTO_INPUT] {
                let Some(desc) = caps.vcp_features.get(&code) else { continue };
                let options: Vec<u8> = desc.values().copied().collect();
                if options.len() < 2 {
                    continue;
                }
                if let Ok(v) = display.handle.get_vcp_feature(code) {
                    features.push(Feature { code, kind: Kind::Choice, value: v.value() & 0xFF, max: v.maximum(), options });
                }
            }
        }
    }

    let usage_hours = display
        .handle
        .get_vcp_feature(USAGE)
        .ok()
        .map(|v| v.value() as u32)
        .filter(|h| *h > 0);
    let firmware = display
        .handle
        .get_vcp_feature(FIRMWARE)
        .ok()
        .filter(|v| v.sh != 0 || v.sl != 0)
        .map(|v| format!("{}.{}", v.sh, v.sl));

    let info = &display.info;
    let name = info
        .model_name
        .clone()
        .or_else(|| caps.as_ref().and_then(|c| c.model.clone()))
        .unwrap_or_else(|| info.id.clone());
    let key = match (&info.manufacturer_id, &info.serial_number) {
        (Some(m), Some(s)) => format!("{m}-{name}-{s}"),
        _ => name.clone(),
    };

    Some(Monitor { index, key, name, benq, features, usage_hours, firmware })
}

fn is_benq(info: &ddc_hi::DisplayInfo, caps_model: Option<&str>) -> bool {
    if let Some(m) = &info.manufacturer_id {
        return m.eq_ignore_ascii_case("BNQ");
    }
    // Windows gives no EDID vendor here, so fall back to BenQ's model series.
    let model = info.model_name.as_deref().or(caps_model).unwrap_or_default();
    let model = model.trim().to_ascii_uppercase();
    const SERIES: [&str; 11] = ["GW", "GL", "GC", "EW", "EX", "EL", "PD", "SW", "BL", "XL", "ZOWIE"];
    model.starts_with("BENQ") || SERIES.iter().any(|s| model.starts_with(s) && model[s.len()..].starts_with(|c: char| c.is_ascii_digit()))
}

pub fn feature_name(code: u8) -> &'static str {
    match code {
        BRIGHTNESS => "Brightness",
        CONTRAST => "Contrast",
        SHARPNESS => "Sharpness",
        VOLUME => "Volume",
        RED => "Red",
        GREEN => "Green",
        BLUE => "Blue",
        INPUT => "Input",
        MODE => "Mode",
        LOW_BLUE => "Blue light",
        AMA => "AMA",
        RGB_RANGE => "RGB range",
        AUTO_INPUT => "Auto input",
        _ => "",
    }
}

pub fn option_name(code: u8, value: u8, benq: bool) -> String {
    let vendor = if benq {
        match (code, value) {
            (MODE, 0x00) => Some("Standard"),
            (MODE, 0x01) => Some("Care"),
            (MODE, 0x28) => Some("Game"),
            (MODE, 0x32) => Some("Cinema"),
            (AMA, 0x00) => Some("Off"),
            (AMA, 0x01) => Some("High"),
            (AMA, 0x02) => Some("Premium"),
            (RGB_RANGE, 0x00) => Some("Full"),
            (RGB_RANGE, 0x01) => Some("Limited"),
            (RGB_RANGE, 0x02) => Some("Auto"),
            _ => None,
        }
    } else {
        None
    };
    let known = vendor.or(match (code, value) {
        (INPUT, 0x01) => Some("VGA"),
        (INPUT, 0x02) => Some("VGA 2"),
        (INPUT, 0x03) => Some("DVI"),
        (INPUT, 0x04) => Some("DVI 2"),
        (INPUT, 0x05) => Some("Composite"),
        (INPUT, 0x07) => Some("S-Video"),
        (INPUT, 0x09) => Some("Tuner"),
        (INPUT, 0x0C) => Some("Component"),
        (INPUT, 0x0F) => Some("DP"),
        (INPUT, 0x10) => Some("DP 2"),
        (INPUT, 0x11) => Some("HDMI"),
        (INPUT, 0x12) => Some("HDMI 2"),
        (INPUT, 0x1B) => Some("USB-C"),
        (MODE, 0x00) => Some("Standard"),
        (MODE, 0x01) => Some("Productivity"),
        (MODE, 0x02) => Some("Mixed"),
        (MODE, 0x03) => Some("Movie"),
        (MODE, 0x04) => Some("User"),
        (MODE, 0x05) => Some("Game"),
        (MODE, 0x06) => Some("Sports"),
        (MODE, 0x07) => Some("Pro"),
        _ => None,
    });
    known.map(str::to_owned).unwrap_or_else(|| format!("{value:02X}"))
}
