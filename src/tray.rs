use tray_icon::menu::{Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

pub enum Action {
    Show,
    Quit,
}

pub struct Tray {
    _icon: TrayIcon,
    open: MenuId,
    quit: MenuId,
}

impl Tray {
    pub fn new() -> Option<Self> {
        let open = MenuItem::new("Open", true, None);
        let quit = MenuItem::new("Quit", true, None);
        let menu = Menu::new();
        menu.append_items(&[&open, &PredefinedMenuItem::separator(), &quit]).ok()?;
        let icon = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("ddc-panel")
            .with_icon(icon()?)
            .build()
            .ok()?;
        Some(Tray { _icon: icon, open: open.id().clone(), quit: quit.id().clone() })
    }

    pub fn poll(&self) -> Vec<Action> {
        let mut actions = Vec::new();
        while let Ok(event) = TrayIconEvent::receiver().try_recv() {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                actions.push(Action::Show);
            }
        }
        while let Ok(event) = MenuEvent::receiver().try_recv() {
            if event.id == self.open {
                actions.push(Action::Show);
            } else if event.id == self.quit {
                actions.push(Action::Quit);
            }
        }
        actions
    }
}

const SIZE: usize = 32;
const AZURE: [u8; 3] = [0x00, 0x7F, 0xFF];

fn rounded(x: f32, y: f32, (x0, y0, x1, y1): (f32, f32, f32, f32), r: f32) -> bool {
    let cx = x.clamp(x0 + r, x1 - r);
    let cy = y.clamp(y0 + r, y1 - r);
    x >= x0 && x <= x1 && y >= y0 && y <= y1 && (x - cx).powi(2) + (y - cy).powi(2) <= r * r
}

/// Azure rounded square with a white monitor outline, drawn with 4x4 supersampling.
fn icon() -> Option<Icon> {
    let mut rgba = vec![0u8; SIZE * SIZE * 4];
    for py in 0..SIZE {
        for px in 0..SIZE {
            let (mut bg, mut fg) = (0u32, 0u32);
            for sy in 0..4 {
                for sx in 0..4 {
                    let x = px as f32 + (sx as f32 + 0.5) / 4.;
                    let y = py as f32 + (sy as f32 + 0.5) / 4.;
                    if !rounded(x, y, (0., 0., 32., 32.), 8.) {
                        continue;
                    }
                    bg += 1;
                    let screen = rounded(x, y, (6., 7., 26., 21.), 2.5) && !rounded(x, y, (8.5, 9.5, 23.5, 18.5), 1.);
                    let stand = (14.5..17.5).contains(&x) && (21. ..24.).contains(&y);
                    let base = rounded(x, y, (10.5, 23.5, 21.5, 25.5), 1.);
                    if screen || stand || base {
                        fg += 1;
                    }
                }
            }
            let i = (py * SIZE + px) * 4;
            let t = fg as f32 / bg.max(1) as f32;
            for c in 0..3 {
                rgba[i + c] = (AZURE[c] as f32 * (1. - t) + 255. * t).round() as u8;
            }
            rgba[i + 3] = (bg * 255 / 16) as u8;
        }
    }
    Icon::from_rgba(rgba, SIZE as u32, SIZE as u32).ok()
}
