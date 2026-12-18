#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod config;
mod ddc;
mod instance;
mod theme;
mod ui;
mod update;

use std::time::Duration;

use gpui::{App, Bounds, TitlebarOptions, WindowBounds, WindowOptions, prelude::*, px, size};

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let background = args.iter().any(|a| a == autostart::BACKGROUND_ARG);
    let updated = args.iter().any(|a| a == update::UPDATED_ARG);

    let wait = if updated { Duration::from_secs(10) } else { Duration::ZERO };
    let show = match instance::claim(wait) {
        instance::Claim::Secondary => return,
        instance::Claim::Primary(show) => show,
    };
    update::cleanup();

    gpui_platform::application().run(move |cx: &mut App| {
        let bounds = Bounds::centered(None, size(px(440.), px(760.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(360.), px(420.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("ddc-panel".into()),
                    ..Default::default()
                }),
                app_id: Some("ddc-panel".into()),
                ..Default::default()
            },
            move |window, cx| {
                let panel = cx.new(|cx| ui::Panel::new(window, show, cx));
                if background {
                    window.minimize_window();
                }
                panel
            },
        )
        .detach_and_log_err(cx);
        cx.on_window_closed(|cx, _| cx.quit()).detach();
        if !background {
            cx.activate(true);
        }
    });
}
