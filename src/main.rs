#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

mod autostart;
mod cli;
mod config;
mod ddc;
mod icon;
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
    let bounds = Bounds::centered(None, size(px(400.), px(640.)), cx);
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(bounds)),
        is_resizable: false,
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

fn pump(requests: &Option<Receiver<instance::Request>>, cx: &mut App) {
    let mut wants_show = false;
    for request in requests.iter().flat_map(|rx| rx.try_iter()) {
        match request {
            instance::Request::Show => wants_show = true,
            instance::Request::Set { key, values } => {
                let panel = cx.global::<Shell>().panel.clone();
                panel.update(cx, |panel, cx| panel.set_externally(&key, values, cx));
            }
        }
    }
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
    let args: Vec<String> = std::env::args().skip(1).collect();
    if let Some(code) = cli::run(&args) {
        std::process::exit(code);
    }
    let background = args.iter().any(|a| a == autostart::BACKGROUND_ARG);
    let updated = args.iter().any(|a| a == update::UPDATED_ARG);

    let wait = if updated { Duration::from_secs(10) } else { Duration::ZERO };
    let requests = match instance::claim(wait) {
        instance::Claim::Secondary => return,
        instance::Claim::Primary(rx) => rx,
    };
    update::cleanup();

    let app = gpui_platform::application().with_quit_mode(QuitMode::Explicit);
    // macOS sends this for a Dock click or `open` while the app already runs.
    app.on_reopen(|cx| {
        if cx.has_global::<Shell>() {
            show(cx);
        }
    });
    app.run(move |cx: &mut App| {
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
                    cx.update(|cx| pump(&requests, cx));
                }
            })
            .detach();

            if !background || !has_tray {
                show(cx);
            }
        });
}
