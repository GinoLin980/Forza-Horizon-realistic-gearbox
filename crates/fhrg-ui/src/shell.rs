//! The frame around the pages, and the state all of them share.

use crate::pages;
use crate::text::{Lang, Words};
use crate::theme;
use crate::widgets::{Look, button, clickable, switch};
use fhrg_runtime::{
    Command, DemoChoice, FindingKind, Key, LinkState, REPOSITORY, Settings, Severity, Snapshot,
    Units, validate_port,
};
use gpui::{
    AnyElement, AppContext as _, Context, Entity, FontWeight, IntoElement, ParentElement, Render,
    Role, SharedString, StatefulInteractiveElement, Styled, Subscription, Window, div, prelude::*,
    px, relative,
};
use gpui_component::input::{InputEvent, InputState};
use gpui_component::slider::{SliderEvent, SliderState};
use std::collections::VecDeque;
use std::net::SocketAddr;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

/// How commands leave the window.
pub type Send = Rc<dyn Fn(Command)>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Drive,
    ShiftPoints,
    Engine,
    Connection,
    Output,
    Simulator,
    Settings,
}

impl Page {
    /// What one looks at, what one plays with, what one sets up.
    const GROUPS: [&[Self]; 3] = [
        &[Self::Drive, Self::ShiftPoints, Self::Engine],
        &[Self::Simulator],
        &[Self::Connection, Self::Output, Self::Settings],
    ];

    pub const ALL: [Self; 7] = [
        Self::Drive,
        Self::ShiftPoints,
        Self::Engine,
        Self::Connection,
        Self::Output,
        Self::Simulator,
        Self::Settings,
    ];

    fn title(self, w: &Words) -> &'static str {
        match self {
            Self::Drive => w.drive,
            Self::ShiftPoints => w.shift_points,
            Self::Engine => w.engine,
            Self::Connection => w.connection,
            Self::Output => w.shift_output,
            Self::Simulator => w.simulator,
            Self::Settings => w.settings,
        }
    }
}

/// How long a notice stays, seconds.
const NOTICE_TIME: f64 = 8.0;
/// Time to switch to the game before a test press.
pub const TEST_DELAY: Duration = Duration::from_secs(3);
/// How much of the past the chart shows, seconds.
const TRAIL_TIME: f64 = 1.5;

pub struct Shell {
    pub s: Snapshot,
    send: Send,
    page: Page,
    /// (time, speed, rpm)
    pub trail: VecDeque<(f64, f32, f32)>,
    pub demo: DemoChoice,
    pub port: Entity<InputState>,
    pub forward: Entity<InputState>,
    pub game_exe: Entity<InputState>,
    pub bias: Entity<SliderState>,
    pub port_wrong: bool,
    pub forward_wrong: bool,
    /// When a test press is due, in snapshot time.
    test_due: Option<f64>,
    dismissed: u64,
    on_top: bool,
    _subscriptions: Vec<Subscription>,
}

impl Shell {
    pub fn new(s: Snapshot, send: Send, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let set = &s.settings;
        let mut input = |text: String, placeholder: &'static str| {
            cx.new(|cx| InputState::new(window, cx).default_value(text).placeholder(placeholder))
        };
        let port = input(set.port.to_string(), "8000");
        let forward = input(join(&set.forward_to), "127.0.0.1:9999");
        let game_exe = input(set.game_exe.clone().unwrap_or_default(), "ForzaHorizon6.exe");
        let bias = cx.new(|_| {
            let state = SliderState::new().min(-1.0).max(1.0).step(0.1);
            state.default_value(set.shifting.shift_bias)
        });
        let enter = |e: &InputEvent| matches!(e, InputEvent::PressEnter { .. });
        let subscriptions = vec![
            cx.subscribe(&port, move |this, _, e, cx| {
                if enter(e) {
                    this.apply_port(cx);
                }
            }),
            cx.subscribe(&forward, move |this, _, e, cx| {
                if enter(e) {
                    this.apply_forward(cx);
                }
            }),
            cx.subscribe(&game_exe, move |this, _, e, cx| {
                if enter(e) {
                    this.apply_game_exe(cx);
                }
            }),
            cx.subscribe(&bias, |this, _, e: &SliderEvent, cx| {
                if let SliderEvent::Change(value) = e {
                    let value = value.start();
                    this.configure(cx, |s| s.shifting.shift_bias = value);
                }
            }),
            // A key pressed elsewhere is not meant for us.
            cx.observe_window_activation(window, |this, window, cx| {
                if !window.is_window_active() {
                    this.stop_capture(cx);
                }
            }),
        ];
        Self {
            demo: s.demo.map_or_else(DemoChoice::default, |d| DemoChoice {
                vehicle: d.vehicle,
                scenario: d.scenario,
            }),
            s,
            send,
            page: Page::Drive,
            trail: VecDeque::new(),
            port,
            forward,
            game_exe,
            bias,
            port_wrong: false,
            forward_wrong: false,
            test_due: None,
            dismissed: 0,
            on_top: false,
            _subscriptions: subscriptions,
        }
    }

    /// Draws whatever arrives from now on.
    pub fn follow(&mut self, snapshots: async_channel::Receiver<Snapshot>, cx: &mut Context<Self>) {
        cx.spawn(async move |this, cx| {
            while let Ok(s) = snapshots.recv().await {
                if this.update(cx, |this, cx| this.show(s, cx)).is_err() {
                    return;
                }
            }
        })
        .detach();
    }

    pub fn show(&mut self, s: Snapshot, cx: &mut Context<Self>) {
        if s.should_quit {
            cx.quit();
        }
        if s.link.state.is_live() && s.status.gear > 0 {
            self.trail.push_back((s.time, s.status.signals.speed, s.status.signals.rpm));
        } else {
            self.trail.clear();
        }
        while self.trail.front().is_some_and(|(t, ..)| s.time - t > TRAIL_TIME) {
            self.trail.pop_front();
        }
        if self.test_due.is_some_and(|t| s.time >= t) {
            self.test_due = None;
        }
        self.s = s;
        cx.notify();
    }

    fn stop_capture(&mut self, cx: &mut Context<Self>) {
        if self.s.capturing.take().is_some() {
            self.send(Command::CancelCapture);
            cx.notify();
        }
    }

    pub fn go(&mut self, page: Page, cx: &mut Context<Self>) {
        self.stop_capture(cx);
        self.page = page;
        cx.notify();
    }

    pub fn lang(&self) -> Lang {
        Lang::of(self.s.settings.language)
    }

    pub fn send(&self, command: Command) {
        (self.send)(command);
    }

    /// The change shows at once instead of after the round trip.
    pub fn configure(&mut self, cx: &mut Context<Self>, change: impl FnOnce(&mut Settings)) {
        let mut settings = (*self.s.settings).clone();
        change(&mut settings);
        self.s.settings = Arc::new(settings.clone());
        self.send(Command::Configure(Box::new(settings)));
        cx.notify();
    }

    pub fn apply_port(&mut self, cx: &mut Context<Self>) {
        let port = self.port.read(cx).value().trim().parse().ok();
        let port = port.filter(|p| validate_port(*p).is_ok());
        self.port_wrong = port.is_none();
        if let Some(port) = port {
            self.configure(cx, |s| s.port = port);
        }
        cx.notify();
    }

    pub fn apply_forward(&mut self, cx: &mut Context<Self>) {
        let text = self.forward.read(cx).value();
        let targets = parse_targets(&text);
        self.forward_wrong = targets.is_none();
        if let Some(targets) = targets {
            self.configure(cx, |s| s.forward_to = targets);
        }
        cx.notify();
    }

    pub fn apply_game_exe(&mut self, cx: &mut Context<Self>) {
        let name = self.game_exe.read(cx).value().trim().to_owned();
        self.configure(cx, |s| s.game_exe = Some(name).filter(|n| !n.is_empty()));
    }

    /// Puts a port that was not typed into the field, too.
    pub fn use_port(&mut self, port: u16, window: &mut Window, cx: &mut Context<Self>) {
        self.port_wrong = false;
        self.port.update(cx, |state, cx| state.set_value(port.to_string(), window, cx));
    }

    pub fn test(&mut self, command: Command, cx: &mut Context<Self>) {
        self.test_due = Some(self.s.time + TEST_DELAY.as_secs_f64());
        self.send(command);
        cx.notify();
    }

    /// Seconds until a test press.
    pub fn test_in(&self) -> Option<u32> {
        self.test_due.map(|t| (t - self.s.time).ceil().max(1.0) as u32)
    }

    // Units

    /// Shown speed per m/s.
    pub fn speed_scale(&self) -> f32 {
        match self.s.settings.units {
            Units::Metric => 3.6,
            Units::Imperial => 2.236_936,
        }
    }

    pub fn speed_unit(&self) -> &'static str {
        match self.s.settings.units {
            Units::Metric => "km/h",
            Units::Imperial => "mph",
        }
    }

    pub fn speed(&self, v: f32) -> String {
        format!("{:.0} {}", v * self.speed_scale(), self.speed_unit())
    }

    // Parts

    fn navigation(&self, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.lang();
        let w = lang.words();
        let color = match self.s.link.state {
            LinkState::Live | LinkState::Demo => theme::good(),
            LinkState::PortError(_) | LinkState::WrongFormat(_) => theme::alarm(),
            _ => theme::text_muted(),
        };
        div()
            .flex_none()
            .w(px(200.))
            .h_full()
            .flex()
            .flex_col()
            .p_3()
            .bg(theme::deep())
            .child(
                div()
                    .px_2()
                    .pt_1()
                    .pb_4()
                    .font(theme::display_font())
                    .text_size(px(21.))
                    .child(w.app_name),
            )
            .child(div().id("pages").role(Role::TabList).flex().flex_col().gap_4().children(
                Page::GROUPS.map(|group| {
                    let tabs = group.iter().map(|page| self.tab(*page, cx));
                    div().flex().flex_col().gap(px(2.)).children(tabs.collect::<Vec<_>>())
                }),
            ))
            .child(div().flex_1())
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap_2()
                    .px_2()
                    .child(switch(
                        "enabled",
                        w.shift_for_me,
                        self.s.enabled,
                        cx.processor(|this, on: bool, _, cx| {
                            this.s.enabled = on;
                            this.send(Command::SetEnabled(on));
                            cx.notify();
                        }),
                    ))
                    .child(
                        div()
                            .flex()
                            .gap_2()
                            .text_size(theme::SMALL)
                            .line_height(relative(1.35))
                            .child(
                                div().flex_none().mt(px(5.)).size(px(8.)).rounded_full().bg(color),
                            )
                            .child(div().min_w_0().child(lang.link(&self.s))),
                    ),
            )
            .into_any_element()
    }

    fn tab(&self, page: Page, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let title = page.title(self.lang().words());
        let selected = page == self.page;
        clickable(("page", page as usize), title.into(), Role::Tab)
            .aria_selected(selected)
            .px_2()
            .py(px(7.))
            .rounded(theme::RADIUS)
            .font_weight(FontWeight::MEDIUM)
            .map(|d| match selected {
                true => d.bg(theme::raised()),
                false => d
                    .text_color(theme::text_soft())
                    .hover(|s| s.text_color(theme::text()).bg(theme::ground())),
            })
            .on_click(cx.listener(move |this, _, _, cx| this.go(page, cx)))
            .child(title)
    }

    /// The one thing worth an interruption, above every page.
    fn banner(&self, cx: &mut Context<Self>) -> Option<AnyElement> {
        let lang = self.lang();
        let w = lang.words();
        let row = |color, text: String| {
            div()
                .flex_none()
                .flex()
                .items_center()
                .gap_3()
                .px_6()
                .py_2()
                .min_h(px(54.))
                .bg(theme::deep())
                .child(div().flex_none().size(px(8.)).rounded_full().bg(color))
                .child(div().flex_1().min_w_0().child(text))
        };
        if let Some(notice) = &self.s.notice
            && notice.id > self.dismissed
            && self.s.time - notice.time < NOTICE_TIME
        {
            let id = notice.id;
            return Some(
                row(theme::text(), lang.notice(&notice.kind))
                    .child(button(
                        "dismiss",
                        w.dismiss,
                        Look::Quiet,
                        cx.listener(move |this, _, _, cx| {
                            this.dismissed = id;
                            cx.notify();
                        }),
                    ))
                    .into_any_element(),
            );
        }
        if let Some(demo) = self.s.demo {
            let mut vehicles = fhrg_runtime::demo_vehicles().into_iter();
            let name = vehicles.find(|(id, _)| *id == demo.vehicle).map_or("", |(_, name)| name);
            return Some(
                row(theme::good(), lang.simulating(&lang.vehicle(demo.vehicle, name)))
                    .child(button(
                        "end-demo",
                        w.end_simulation,
                        Look::Plain,
                        cx.listener(|this, _, _, _| this.send(Command::StopDemo)),
                    ))
                    .into_any_element(),
            );
        }
        // The list on the connection page says it better.
        if let Some(f) = self.s.findings.first().filter(|f| f.severity >= Severity::Warning)
            && self.page != Page::Connection
        {
            let (page, label) = match f.kind {
                FindingKind::OutputNotReady(_) | FindingKind::PadVisible { .. } => {
                    (Page::Output, w.open_output)
                }
                _ => (Page::Connection, w.open_connection),
            };
            let go = cx.listener(move |this, _, _, cx| this.go(page, cx));
            return Some(
                row(severity_color(f.severity), lang.finding(f).0)
                    .when(self.page != page, |d| d.child(button("solve", label, Look::Plain, go)))
                    .into_any_element(),
            );
        }
        let version = self.s.update.as_ref()?;
        let url = format!("{REPOSITORY}/releases/tag/{version}");
        Some(
            row(theme::good(), lang.update(version))
                .child(button("download", w.download, Look::Plain, move |_, _, cx| {
                    cx.open_url(&url);
                }))
                .into_any_element(),
        )
    }
}

impl Render for Shell {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.on_top != self.s.settings.always_on_top {
            self.on_top = !self.on_top;
            crate::system::set_always_on_top(window, self.on_top);
        }
        let page = match self.page {
            Page::Drive => pages::drive::render(self, cx),
            Page::ShiftPoints => pages::shift_points::render(self, cx),
            Page::Engine => pages::engine::render(self, cx),
            Page::Connection => pages::connection::render(self, cx),
            Page::Output => pages::output::render(self, cx),
            Page::Simulator => pages::simulator::render(self, cx),
            Page::Settings => pages::settings::render(self, cx),
        };
        div()
            .size_full()
            .flex()
            .bg(theme::ground())
            .font(theme::body_font())
            .text_size(theme::BODY)
            .text_color(theme::text())
            .child(self.navigation(cx))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .flex()
                    .flex_col()
                    .children(self.banner(cx))
                    .child(div().flex_1().min_h_0().child(page)),
            )
    }
}

pub fn severity_color(severity: Severity) -> gpui::Rgba {
    match severity {
        Severity::Ok => theme::good(),
        Severity::Info => theme::text_muted(),
        Severity::Warning => theme::accent(),
        Severity::Error => theme::alarm(),
    }
}

/// What to call a key on screen.
pub fn key_name(key: Option<Key>, w: &Words) -> SharedString {
    key.map_or_else(|| w.none.into(), |k| k.label().into())
}

fn join(targets: &[SocketAddr]) -> String {
    targets.iter().map(ToString::to_string).collect::<Vec<_>>().join(" ")
}

fn parse_targets(text: &str) -> Option<Vec<SocketAddr>> {
    let parts = text.split([' ', ',', ';', '\n']).map(str::trim).filter(|s| !s.is_empty());
    parts.map(|s| s.parse().ok()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn targets_are_parsed() {
        assert_eq!(parse_targets(" ").unwrap().len(), 0);
        assert_eq!(parse_targets("127.0.0.1:9999, 10.0.0.2:5555").unwrap().len(), 2);
        assert!(parse_targets("127.0.0.1").is_none());
        let targets = parse_targets("127.0.0.1:1 [::1]:2").unwrap();
        assert_eq!(parse_targets(&join(&targets)).unwrap(), targets);
    }
}
