#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod config;
mod ddc;
mod instance;
mod theme;
mod tray;
mod ui;
mod update;

use std::sync::mpsc::Receiver;
use std::time::Duration;

use gpui::{
    App, Bounds, Entity, Global, QuitMode, TitlebarOptions, WindowBounds, WindowHandle,
    WindowOptions, prelude::*, px, size,
};

use ui::Panel;

const PUMP: Duration = Duration::from_millis(150);

struct Shell {
    panel: Entity<Panel>,
    window: Option<WindowHandle<Panel>>,
    opening: bool,
    tray: Option<tray::Tray>,
}

impl Global for Shell {}

fn show(cx: &mut App) {
    let (panel, handle) = {
        let shell = cx.global::<Shell>();
        (shell.panel.clone(), shell.window)
    };
    if let Some(handle) = handle {
        if handle.update(cx, |_, window, _| window.activate_window()).is_ok() {
            cx.activate(true);
            return;
        }
    }
    let bounds = Bounds::centered(None, size(px(440.), px(760.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        window_min_size: Some(size(px(360.), px(420.))),
        titlebar: Some(TitlebarOptions {
            title: Some("ddc-panel".into()),
            ..Default::default()
        }),
        app_id: Some("ddc-panel".into()),
        ..Default::default()
    };
    if std::mem::replace(&mut cx.global_mut::<Shell>().opening, true) {
        return;
    }
    let opening = cx.open_window(options, move |window, cx| {
        panel.update(cx, |panel, cx| panel.attach(window, cx));
        panel.clone()
    });
    cx.spawn(async move |cx| {
        let handle = opening.await.ok();
        cx.update(|cx| {
            let shell = cx.global_mut::<Shell>();
            shell.opening = false;
            if handle.is_some() {
                shell.window = handle;
                cx.activate(true);
            }
        });
    })
    .detach();
}

fn pump(show_requests: &Option<Receiver<()>>, cx: &mut App) {
    let mut wants_show = show_requests
        .as_ref()
        .is_some_and(|rx| rx.try_iter().count() > 0);
    let mut quit = false;
    if let Some(tray) = &cx.global::<Shell>().tray {
        for action in tray.poll() {
            match action {
                tray::Action::Show => wants_show = true,
                tray::Action::Quit => quit = true,
            }
        }
    }
    if quit {
        cx.quit();
    } else if wants_show {
        show(cx);
    }
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let background = args.iter().any(|a| a == autostart::BACKGROUND_ARG);
    let updated = args.iter().any(|a| a == update::UPDATED_ARG);

    let wait = if updated { Duration::from_secs(10) } else { Duration::ZERO };
    let show_requests = match instance::claim(wait) {
        instance::Claim::Secondary => return,
        instance::Claim::Primary(rx) => rx,
    };
    update::cleanup();

    gpui_platform::application()
        .with_quit_mode(QuitMode::Explicit)
        .run(move |cx: &mut App| {
            let panel = cx.new(Panel::new);
            let tray = tray::Tray::new();
            let has_tray = tray.is_some();
            cx.set_global(Shell { panel, window: None, opening: false, tray });

            cx.on_window_closed(move |cx, _| {
                if !has_tray && cx.windows().is_empty() {
                    cx.quit();
                }
            })
            .detach();

            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(PUMP).await;
                    cx.update(|cx| pump(&show_requests, cx));
                }
            })
            .detach();

            if !background || !has_tray {
                show(cx);
            }
        });
}
