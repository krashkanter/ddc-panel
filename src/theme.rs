use gpui::{Hsla, Pixels, WindowAppearance, px, rgb};
use serde::{Deserialize, Serialize};

pub const RADIUS: Pixels = px(16.);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ThemeMode {
    #[default]
    System,
    Light,
    Dark,
}

impl ThemeMode {
    pub const ALL: [ThemeMode; 3] = [ThemeMode::System, ThemeMode::Light, ThemeMode::Dark];

    pub fn label(self) -> &'static str {
        match self {
            ThemeMode::System => "Auto",
            ThemeMode::Light => "Light",
            ThemeMode::Dark => "Dark",
        }
    }
}

#[derive(Clone, Copy)]
pub struct Theme {
    pub bg: Hsla,
    pub surface: Hsla,
    pub track: Hsla,
    pub border: Hsla,
    pub text: Hsla,
    pub muted: Hsla,
    pub accent: Hsla,
    pub on_accent: Hsla,
    pub hover: Hsla,
}

const AZURE: u32 = 0x007FFF;

impl Theme {
    pub fn resolve(mode: ThemeMode, appearance: WindowAppearance) -> Self {
        let dark = match mode {
            ThemeMode::Dark => true,
            ThemeMode::Light => false,
            ThemeMode::System => matches!(
                appearance,
                WindowAppearance::Dark | WindowAppearance::VibrantDark
            ),
        };
        if dark { Self::dark() } else { Self::light() }
    }

    fn dark() -> Self {
        Theme {
            bg: rgb(0x000000).into(),
            surface: rgb(0x121212).into(),
            track: rgb(0x262626).into(),
            border: rgb(0x2a2a2a).into(),
            text: rgb(0xffffff).into(),
            muted: rgb(0x8a8a8a).into(),
            accent: rgb(AZURE).into(),
            on_accent: rgb(0xffffff).into(),
            hover: rgb(0x1c1c1c).into(),
        }
    }

    fn light() -> Self {
        Theme {
            bg: rgb(0xffffff).into(),
            surface: rgb(0xf2f2f2).into(),
            track: rgb(0xdedede).into(),
            border: rgb(0xe2e2e2).into(),
            text: rgb(0x000000).into(),
            muted: rgb(0x6b6b6b).into(),
            accent: rgb(AZURE).into(),
            on_accent: rgb(0xffffff).into(),
            hover: rgb(0xe8e8e8).into(),
        }
    }
}
