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
        let builder = TrayIconBuilder::new()
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false)
            .with_tooltip("ddc-panel");
        #[cfg(target_os = "macos")]
        let builder = builder.with_icon_templated(icon(crate::icon::template(SIZE))?);
        #[cfg(not(target_os = "macos"))]
        let builder = builder.with_icon(icon(crate::icon::rgba(SIZE))?);
        let icon = builder.build().ok()?;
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

/// The macOS menu bar draws icons 18 points high; 36 pixels keeps them sharp on Retina.
const SIZE: u32 = if cfg!(target_os = "macos") { 36 } else { 32 };

fn icon(rgba: Vec<u8>) -> Option<Icon> {
    Icon::from_rgba(rgba, SIZE, SIZE).ok()
}
