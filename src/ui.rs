use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;
use std::sync::mpsc::Sender;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use gpui::{
    AnyElement, App, Bounds, Context, ElementId, FontWeight, MouseButton, MouseDownEvent,
    MouseMoveEvent, Pixels, SharedString, Stateful, Subscription, Task, Window, canvas, div,
    prelude::*, px, relative,
};

use crate::autostart;
use crate::config::{self, Config, Profile};
use crate::ddc::{self, Command, Event, FACTORY_RESET, Feature, INPUT, Kind, MODE, Monitor};
use crate::theme::{RADIUS, Theme, ThemeMode};
use crate::update::{self, Release};

const TICK: Duration = Duration::from_secs(5);
const WAKE_GAP: Duration = Duration::from_secs(30);
const WAKE_SETTLE: Duration = Duration::from_secs(10);
const PLUG_SETTLE: Duration = Duration::from_secs(3);
const SAVE_DELAY: Duration = Duration::from_secs(2);

pub struct Panel {
    tx: Sender<Command>,
    monitors: Vec<Monitor>,
    selected: usize,
    config: Config,
    loading: bool,
    drag: Option<u8>,
    tracks: Rc<RefCell<HashMap<u8, Bounds<Pixels>>>>,
    confirm_reset: bool,
    hovered_profile: Option<usize>,
    restore_pending: bool,
    reapply_at: Option<Instant>,
    displays: Vec<String>,
    startup: bool,
    release: Option<Release>,
    updating: bool,
    progress: Arc<AtomicU64>,
    last_check: Option<Instant>,
    save_task: Option<Task<()>>,
    appearance: Option<Subscription>,
    _quit: Subscription,
}

fn display_signature(cx: &App) -> Vec<String> {
    let mut sig: Vec<String> = cx
        .displays()
        .iter()
        .map(|d| format!("{:?} {:?}", d.id(), d.bounds()))
        .collect();
    sig.sort();
    sig
}

impl Panel {
    pub fn new(cx: &mut Context<Self>) -> Self {
        let (tx, rx) = ddc::spawn();
        let rx = Arc::new(Mutex::new(rx));
        cx.spawn(async move |this, cx| {
            loop {
                let rx = rx.clone();
                let event = cx
                    .background_executor()
                    .spawn(async move { rx.lock().ok()?.recv().ok() })
                    .await;
                let Some(event) = event else { break };
                if this.update(cx, |panel, cx| panel.on_event(event, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let mut wall = SystemTime::now();
            loop {
                cx.background_executor().timer(TICK).await;
                let now = SystemTime::now();
                let slept = now.duration_since(wall).is_ok_and(|gap| gap > WAKE_GAP);
                wall = now;
                if this.update(cx, |panel, cx| panel.tick(slept, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.spawn(async move |this, cx| {
            let enabled = cx
                .background_executor()
                .spawn(async {
                    autostart::check();
                    autostart::is_enabled()
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.startup = enabled;
                cx.notify();
            });
        })
        .detach();

        let _ = tx.send(Command::Refresh);

        Panel {
            tx,
            monitors: Vec::new(),
            selected: 0,
            config: Config::load(),
            loading: true,
            drag: None,
            tracks: Rc::default(),
            confirm_reset: false,
            hovered_profile: None,
            restore_pending: false,
            reapply_at: None,
            displays: display_signature(cx),
            startup: false,
            release: None,
            updating: false,
            progress: Arc::default(),
            last_check: None,
            save_task: None,
            appearance: None,
            _quit: cx.on_app_quit(|this, _| {
                this.save_task = None;
                this.config.save();
                async {}
            }),
        }
    }

    /// Hooks the panel to a newly opened window; the panel itself outlives any window.
    pub fn attach(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.drag = None;
        self.hovered_profile = None;
        self.confirm_reset = false;
        self.appearance = Some(cx.observe_window_appearance(window, |_, _, cx| cx.notify()));
        if !self.loading {
            self.refresh(cx);
        }
    }

    /// Takes over values the command line just wrote, so a pending restore keeps them.
    pub fn set_externally(&mut self, key: &str, values: BTreeMap<u8, u16>, cx: &mut Context<Self>) {
        if let Some(saved) = self.config.saved.get_mut(key) {
            saved.extend(values);
            self.save_later(cx);
        }
        self.refresh(cx);
    }

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Monitors(monitors) => {
                let key = self.monitor().map(|m| m.key.clone());
                self.monitors = monitors;
                self.selected = key
                    .and_then(|k| self.monitors.iter().position(|m| m.key == k))
                    .unwrap_or(0);
                let fresh = self
                    .monitors
                    .iter()
                    .any(|m| !self.config.profiles.contains_key(&m.key));
                for m in &self.monitors {
                    self.config.profiles_for(m);
                }
                if fresh {
                    self.save_later(cx);
                }
                if std::mem::take(&mut self.restore_pending) && self.config.restore {
                    self.restore();
                } else if self.adopt() {
                    self.save_later(cx);
                }
                self.loading = false;
                cx.notify();
            }
        }
    }

    /// Takes the values just read from the monitors as the state to restore later.
    fn adopt(&mut self) -> bool {
        let mut changed = false;
        for m in &self.monitors {
            let live = config::snapshot(m);
            if self.config.saved.get(&m.key) != Some(&live) {
                self.config.saved.insert(m.key.clone(), live);
                changed = true;
            }
        }
        changed
    }

    /// Puts back the last known values after sleep or a display change, like G-Helper's SetAutoModes.
    fn restore(&mut self) {
        for m in &mut self.monitors {
            let Some(saved) = self.config.saved.get(&m.key) else { continue };
            let values = config::drift(saved, m);
            if values.is_empty() {
                continue;
            }
            for (code, value) in &values {
                if let Some(f) = m.feature_mut(*code) {
                    f.value = *value;
                }
            }
            let _ = self.tx.send(Command::Apply { monitor: m.index, values });
        }
    }

    fn tick(&mut self, slept: bool, cx: &mut Context<Self>) {
        let now = Instant::now();
        if slept {
            self.reapply_at = Some(now + WAKE_SETTLE);
        }
        let displays = display_signature(cx);
        if displays != self.displays {
            self.displays = displays;
            self.reapply_at.get_or_insert(now + PLUG_SETTLE);
        }
        if self.reapply_at.is_some_and(|at| now >= at) && self.drag.is_none() {
            self.reapply_at = None;
            self.restore_pending = true;
            self.refresh(cx);
        }
        if self.config.updates && self.last_check.is_none_or(|t| t.elapsed() >= update::INTERVAL) {
            self.check_updates(cx);
        }
    }

    fn monitor(&self) -> Option<&Monitor> {
        self.monitors.get(self.selected)
    }

    fn save_later(&mut self, cx: &mut Context<Self>) {
        self.save_task = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(SAVE_DELAY).await;
            let _ = this.update(cx, |panel, _| {
                panel.config.save();
                panel.save_task = None;
            });
        }));
    }

    fn refresh(&mut self, cx: &mut Context<Self>) {
        self.loading = true;
        self.confirm_reset = false;
        let _ = self.tx.send(Command::Refresh);
        cx.notify();
    }

    fn set(&mut self, code: u8, value: u16, cx: &mut Context<Self>) {
        let Some(m) = self.monitors.get_mut(self.selected) else { return };
        let Some(f) = m.feature_mut(code) else { return };
        let value = if f.kind == Kind::Range { value.min(f.max) } else { value };
        if f.value == value {
            return;
        }
        f.value = value;
        let _ = self.tx.send(Command::Set { monitor: m.index, code, value });
        self.config.remember(m);
        self.save_later(cx);
        cx.notify();
    }

    fn drag_to(&mut self, code: u8, x: Pixels, cx: &mut Context<Self>) {
        let Some(b) = self.tracks.borrow().get(&code).copied() else { return };
        let Some(max) = self.monitor().and_then(|m| m.feature(code)).map(|f| f.max) else { return };
        let width = f32::from(b.size.width);
        if width <= 0. {
            return;
        }
        let frac = (f32::from(x - b.origin.x) / width).clamp(0., 1.);
        self.set(code, (frac * max as f32).round() as u16, cx);
    }

    fn apply(&mut self, profile: Profile, cx: &mut Context<Self>) {
        let Some(m) = self.monitors.get_mut(self.selected) else { return };
        let mut values = profile.values.clone();
        values.retain(|code, _| m.feature(*code).is_some());
        for (code, value) in &values {
            if let Some(f) = m.feature_mut(*code) {
                f.value = *value;
            }
        }
        let _ = self.tx.send(Command::Apply { monitor: m.index, values });
        self.config.remember(m);
        self.save_later(cx);
        cx.notify();
    }

    fn add_profile(&mut self, cx: &mut Context<Self>) {
        let Some(m) = self.monitors.get(self.selected).cloned() else { return };
        let list = self.config.profiles_for(&m);
        let name = config::next_name(list);
        list.push(Profile { name, values: config::snapshot(&m) });
        self.save_later(cx);
        cx.notify();
    }

    fn remove_profile(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(m) = self.monitors.get(self.selected).cloned() else { return };
        let list = self.config.profiles_for(&m);
        if index < list.len() {
            list.remove(index);
        }
        self.hovered_profile = None;
        self.save_later(cx);
        cx.notify();
    }

    fn set_theme(&mut self, mode: ThemeMode, cx: &mut Context<Self>) {
        self.config.theme = mode;
        self.save_later(cx);
        cx.notify();
    }

    fn reset(&mut self, cx: &mut Context<Self>) {
        if !self.confirm_reset {
            self.confirm_reset = true;
            cx.notify();
            return;
        }
        self.confirm_reset = false;
        if let Some(m) = self.monitor() {
            let (index, key) = (m.index, m.key.clone());
            let _ = self.tx.send(Command::Set { monitor: index, code: FACTORY_RESET, value: 1 });
            self.config.saved.remove(&key);
            self.save_later(cx);
            self.loading = true;
        }
        cx.notify();
    }

    fn toggle_restore(&mut self, cx: &mut Context<Self>) {
        self.config.restore = !self.config.restore;
        self.save_later(cx);
        cx.notify();
    }

    fn toggle_startup(&mut self, cx: &mut Context<Self>) {
        let want = !self.startup;
        self.startup = want;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let actual = cx
                .background_executor()
                .spawn(async move {
                    autostart::set(want);
                    autostart::is_enabled()
                })
                .await;
            let _ = this.update(cx, |panel, cx| {
                panel.startup = actual;
                cx.notify();
            });
        })
        .detach();
    }

    fn toggle_updates(&mut self, cx: &mut Context<Self>) {
        self.config.updates = !self.config.updates;
        if self.config.updates {
            self.check_updates(cx);
        } else {
            self.release = None;
        }
        self.save_later(cx);
        cx.notify();
    }

    fn check_updates(&mut self, cx: &mut Context<Self>) {
        self.last_check = Some(Instant::now());
        cx.spawn(async move |this, cx| {
            let found = cx.background_executor().spawn(async { update::check() }).await;
            let _ = this.update(cx, |panel, cx| {
                panel.release = found.filter(|r| panel.config.skip_version.as_deref() != Some(r.tag.as_str()));
                cx.notify();
            });
        })
        .detach();
    }

    fn skip_update(&mut self, cx: &mut Context<Self>) {
        if let Some(r) = self.release.take() {
            self.config.skip_version = Some(r.tag);
            self.save_later(cx);
        }
        cx.notify();
    }

    fn install_update(&mut self, cx: &mut Context<Self>) {
        let Some(release) = self.release.clone() else { return };
        let Some(asset) = release.asset.clone() else {
            cx.open_url(&release.page);
            return;
        };
        self.updating = true;
        self.progress.store(0, Ordering::Relaxed);
        cx.notify();
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(250)).await;
                let Ok(true) = this.update(cx, |panel, cx| {
                    cx.notify();
                    panel.updating
                }) else {
                    break;
                };
            }
        })
        .detach();
        let progress = self.progress.clone();
        let size = release.size;
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async move { update::install(&asset, size, &progress) })
                .await;
            let _ = this.update(cx, |panel, cx| match result {
                Ok(()) => {
                    panel.save_task = None;
                    panel.config.save();
                    cx.quit();
                }
                Err(_) => {
                    panel.updating = false;
                    cx.open_url(&release.page);
                    cx.notify();
                }
            });
        })
        .detach();
    }
}

const LABEL_W: f32 = 84.;
const ROW_H: f32 = 28.;
const CHIP_H: f32 = 26.;

fn chip(id: impl Into<ElementId>, label: impl Into<SharedString>, active: bool, t: &Theme) -> Stateful<gpui::Div> {
    let base = div()
        .id(id)
        .h(px(CHIP_H))
        .px_3()
        .flex()
        .items_center()
        .justify_center()
        .rounded(RADIUS)
        .text_xs()
        .cursor_pointer()
        .child(label.into());
    if active {
        base.bg(t.accent).text_color(t.on_accent)
    } else {
        let hover = t.hover;
        base.bg(t.bg).text_color(t.text).hover(move |s| s.bg(hover))
    }
}

/// A settings line: fixed-width name on the left, control on the right.
fn row(label: impl Into<SharedString>, _t: &Theme) -> gpui::Div {
    div()
        .flex()
        .items_center()
        .gap_3()
        .min_h(px(ROW_H))
        .child(div().w(px(LABEL_W)).flex_none().truncate().child(label.into()))
}

fn toggle(on: bool, t: &Theme) -> gpui::Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .w(px(32.))
        .h(px(18.))
        .p(px(2.))
        .rounded(RADIUS)
        .bg(if on { t.accent } else { t.bg })
        .when(on, |s| s.justify_end())
        .child(div().size(px(14.)).rounded(RADIUS).bg(if on { t.on_accent } else { t.muted }))
}

fn switch(id: impl Into<ElementId>, label: impl Into<SharedString>, on: bool, t: &Theme) -> Stateful<gpui::Div> {
    row(label, t).id(id).justify_between().cursor_pointer().child(toggle(on, t))
}

fn card(t: &Theme) -> gpui::Div {
    div().w_full().p_3().flex().flex_col().gap_1().rounded(RADIUS).bg(t.surface)
}

impl Panel {
    fn header(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let m = self.monitor();
        let name = m.map(|m| m.name.clone()).unwrap_or_default();
        let mut stats: Vec<String> = Vec::new();
        if let Some(h) = m.and_then(|m| m.usage_hours) {
            stats.push(format!("{h} h"));
        }
        if let Some(fw) = m.and_then(|m| m.firmware.clone()) {
            stats.push(format!("v{fw}"));
        }
        let themes = div().flex().flex_none().gap_1().p(px(2.)).rounded(RADIUS).bg(t.surface).children(
            ThemeMode::ALL.into_iter().map(|mode| {
                chip(("theme", mode as usize), mode.label(), self.config.theme == mode, t)
                    .h(px(22.))
                    .px_2()
                    .when(self.config.theme != mode, |c| c.bg(t.surface))
                    .on_click(cx.listener(move |this, _, _, cx| this.set_theme(mode, cx)))
            }),
        );
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .px_1()
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap_2()
                    .min_w_0()
                    .overflow_hidden()
                    .child(div().text_base().font_weight(FontWeight::SEMIBOLD).truncate().child(name))
                    .children(stats.into_iter().map(|s| div().flex_none().text_xs().text_color(t.muted).child(s))),
            )
            .child(themes)
            .into_any_element()
    }

    fn tabs(&self, t: &Theme, cx: &mut Context<Self>) -> Option<AnyElement> {
        if self.monitors.len() < 2 {
            return None;
        }
        Some(
            div()
                .flex()
                .flex_wrap()
                .gap_1()
                .children(self.monitors.iter().enumerate().map(|(i, m)| {
                    chip(("monitor", i), m.name.clone(), i == self.selected, t)
                        .when(i != self.selected, |c| c.bg(t.surface))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.selected = i;
                            this.confirm_reset = false;
                            cx.notify();
                        }))
                }))
                .into_any_element(),
        )
    }

    fn profiles(&self, m: &Monitor, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let list = self.config.profiles.get(&m.key).cloned().unwrap_or_default();
        let hover = t.hover;
        let chips = list.into_iter().enumerate().map(|(i, p)| {
            let active = config::matches(&p, m);
            let hovered = self.hovered_profile == Some(i);
            let name = p.name.clone();
            chip(("profile", i), name, active, t)
                .gap_1()
                .on_hover(cx.listener(move |this, over: &bool, _, cx| {
                    let next = if *over { Some(i) } else if this.hovered_profile == Some(i) { None } else { this.hovered_profile };
                    if next != this.hovered_profile {
                        this.hovered_profile = next;
                        cx.notify();
                    }
                }))
                .on_click(cx.listener(move |this, _, _, cx| this.apply(p.clone(), cx)))
                .when(hovered, |el| {
                    el.pr_1().child(
                        div()
                            .id(("remove", i))
                            .size(px(18.))
                            .flex()
                            .items_center()
                            .justify_center()
                            .rounded(RADIUS)
                            .text_xs()
                            .hover(move |s| s.bg(hover))
                            .child("✕")
                            .on_click(cx.listener(move |this, _, _, cx| {
                                cx.stop_propagation();
                                this.remove_profile(i, cx);
                            })),
                    )
                })
        });
        card(t)
            .child(
                div()
                    .flex()
                    .flex_wrap()
                    .gap_1()
                    .children(chips)
                    .child(
                        chip("add-profile", "+", false, t)
                            .w(px(CHIP_H))
                            .px_0()
                            .on_click(cx.listener(|this, _, _, cx| this.add_profile(cx))),
                    ),
            )
            .into_any_element()
    }

    fn slider(&self, f: &Feature, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let code = f.code;
        let frac = if f.max == 0 { 0. } else { f.value as f32 / f.max as f32 };
        let tracks = self.tracks.clone();
        row(ddc::feature_name(code), t)
            .child(
                div()
                    .id(("track", code as usize))
                    .relative()
                    .flex_1()
                    .h(px(16.))
                    .rounded(RADIUS)
                    .bg(t.bg)
                    .cursor_pointer()
                    .child(
                        div()
                            .absolute()
                            .top_0()
                            .left_0()
                            .h_full()
                            .min_w(px(16.))
                            .w(relative(frac))
                            .rounded(RADIUS)
                            .bg(t.accent),
                    )
                    .child(
                        canvas(
                            move |bounds, _, _| {
                                tracks.borrow_mut().insert(code, bounds);
                            },
                            |_, _, _, _| {},
                        )
                        .absolute()
                        .size_full(),
                    )
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, e: &MouseDownEvent, _, cx| {
                            this.drag = Some(code);
                            this.drag_to(code, e.position.x, cx);
                        }),
                    ),
            )
            .child(
                div()
                    .w(px(28.))
                    .flex_none()
                    .flex()
                    .justify_end()
                    .text_xs()
                    .text_color(t.muted)
                    .child(f.value.to_string()),
            )
            .into_any_element()
    }

    fn choice(&self, f: &Feature, benq: bool, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let code = f.code;
        if code == ddc::AUTO_INPUT {
            let on = f.value != 0;
            return switch(("switch", code as usize), ddc::feature_name(code), on, t)
                .on_click(cx.listener(move |this, _, _, cx| this.set(code, u16::from(!on), cx)))
                .into_any_element();
        }
        row(ddc::feature_name(code), t)
            .child(div().flex_1().flex().flex_wrap().gap_1().children(f.options.iter().map(|&opt| {
                chip(("choice", (code as usize) << 8 | opt as usize), ddc::option_name(code, opt, benq), f.value == opt as u16, t)
                    .flex_1()
                    .min_w(px(52.))
                    .px_1()
                    .on_click(cx.listener(move |this, _, _, cx| this.set(code, opt as u16, cx)))
            })))
            .into_any_element()
    }

    fn app_settings(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        card(t)
            .child(
                switch("restore", "Restore", self.config.restore, t)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_restore(cx))),
            )
            .child(
                switch("startup", "Startup", self.startup, t)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_startup(cx))),
            )
            .child(
                switch("updates", "Updates", self.config.updates, t)
                    .on_click(cx.listener(|this, _, _, cx| this.toggle_updates(cx))),
            )
            .into_any_element()
    }

    fn footer(&self, t: &Theme, cx: &mut Context<Self>) -> AnyElement {
        let version = match &self.release {
            Some(r) => div()
                .flex()
                .gap_1()
                .child(
                    chip(
                        "update",
                        match (self.updating, r.size) {
                            (false, _) => format!("Update {}", r.tag.trim_start_matches('v')),
                            (true, Some(size)) => format!("{}%", self.progress.load(Ordering::Relaxed) * 100 / size.max(1)),
                            (true, None) => "…".to_string(),
                        },
                        true,
                        t,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        if !this.updating {
                            this.install_update(cx);
                        }
                    })),
                )
                .when(!self.updating, |el| {
                    el.child(
                        chip("skip-update", "✕", false, t)
                            .w(px(CHIP_H))
                            .px_0()
                            .bg(t.surface)
                            .on_click(cx.listener(|this, _, _, cx| this.skip_update(cx))),
                    )
                }),
            None => div()
                .text_xs()
                .text_color(t.muted)
                .child(format!("v{}", update::VERSION)),
        };
        div()
            .flex()
            .items_center()
            .justify_between()
            .gap_2()
            .child(
                chip("refresh", "Refresh", false, t)
                    .bg(t.surface)
                    .on_click(cx.listener(|this, _, _, cx| this.refresh(cx))),
            )
            .child(version)
            .child(
                chip("reset", if self.confirm_reset { "Confirm" } else { "Reset" }, self.confirm_reset, t)
                    .when(!self.confirm_reset, |c| c.bg(t.surface))
                    .when(self.monitor().is_none(), |c| c.invisible())
                    .on_click(cx.listener(|this, _, _, cx| this.reset(cx))),
            )
            .into_any_element()
    }
}

impl Render for Panel {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let t = Theme::resolve(self.config.theme, window.appearance());

        let mut body: Vec<AnyElement> = vec![self.header(&t, cx)];
        body.extend(self.tabs(&t, cx));

        if let Some(m) = self.monitor().cloned() {
            body.push(self.profiles(&m, &t, cx));
            let ranges: Vec<AnyElement> = m
                .features
                .iter()
                .filter(|f| f.kind == Kind::Range)
                .map(|f| self.slider(f, &t, cx))
                .collect();
            if !ranges.is_empty() {
                body.push(card(&t).children(ranges).into_any_element());
            }
            let choices: Vec<AnyElement> = [INPUT, ddc::AUTO_INPUT, MODE, ddc::AMA, ddc::RGB_RANGE]
                .into_iter()
                .filter_map(|code| m.feature(code))
                .map(|f| self.choice(f, m.benq, &t, cx))
                .collect();
            if !choices.is_empty() {
                body.push(card(&t).children(choices).into_any_element());
            }
        } else {
            body.push(
                div()
                    .flex_1()
                    .flex()
                    .items_center()
                    .justify_center()
                    .py_16()
                    .text_color(t.muted)
                    .child(if self.loading { "…" } else { "No monitor" })
                    .into_any_element(),
            );
        }
        body.push(self.app_settings(&t, cx));
        body.push(self.footer(&t, cx));

        div()
            .id("root")
            .size_full()
            .bg(t.bg)
            .text_color(t.text)
            .text_size(px(13.))
            .on_mouse_move(cx.listener(|this, e: &MouseMoveEvent, _, cx| {
                let Some(code) = this.drag else { return };
                if e.pressed_button != Some(MouseButton::Left) {
                    this.drag = None;
                    return;
                }
                this.drag_to(code, e.position.x, cx);
            }))
            .on_mouse_up(MouseButton::Left, cx.listener(|this, _, _, _| this.drag = None))
            .child(
                div()
                    .id("scroll")
                    .size_full()
                    .overflow_y_scroll()
                    .p_3()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .opacity(if self.loading && !self.monitors.is_empty() { 0.6 } else { 1. })
                    .children(body),
            )
    }
}
