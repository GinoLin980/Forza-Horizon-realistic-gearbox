use crate::chart::{Anchor, Axis, Plot, RevStrip, number};
use crate::shell::{Page, Shell};
use crate::theme;
use crate::widgets::{
    Choice, Look, RING, button, heading, help, meter, page_title, section, segmented,
};
use fhrg_runtime::{CarView, DriveMode, Gate, GearView, MAX_GEARS, Phase, ShiftBy, ShiftMap};
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement, Rgba, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px, relative,
};
use gpui_component::scroll::ScrollableElement as _;

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let s = &shell.s;
    if s.car.is_none() && s.link.packets == 0 && s.demo.is_none() {
        return welcome(shell, cx).into_any_element();
    }
    let dials = div()
        .id("dials")
        .flex_none()
        .w(px(272.) + RING)
        .h_full()
        .overflow_y_scrollbar()
        .flex()
        .flex_col()
        .gap_4()
        .p(RING)
        .child(gear(shell))
        .child(modes(shell, cx))
        .child(pedals(shell));
    let columns = div().flex_1().min_h_0().flex().gap_6().child(dials).child(
        div()
            .flex_1()
            .min_w_0()
            .h_full()
            .flex()
            .flex_col()
            .gap_5()
            .child(chart(shell, cx))
            .child(shifts(shell)),
    );
    div()
        .size_full()
        .p_6()
        .flex()
        .flex_col()
        .gap_4()
        // In line with the column below, which has room for focus rings.
        .children(revs(shell).map(|r| div().pl(RING).child(r.render())))
        .child(columns)
        .into_any_element()
}

/// Where the engine is between the last gear and the next one.
fn revs(shell: &Shell) -> Option<RevStrip> {
    let (s, lang) = (&shell.s, shell.lang());
    let (limit, max) = (s.engine.limit, s.engine.max);
    if s.car.is_none() || limit <= 0.0 {
        return None;
    }
    let signals = &s.status.signals;
    let mut strip = RevStrip {
        max: max.max(limit * 1.04),
        limit,
        now: s.link.state.is_live().then_some(signals.rpm),
        down: None,
        up: None,
    };
    let driving = matches!(s.status.phase, Phase::Driving | Phase::Shifting);
    let shifts = shell.s.settings.shifting.mode != DriveMode::Manual;
    let gear = s.status.gear;
    if let Some(i) = usize::from(gear).checked_sub(1)
        && let Some(view) = s.gears.get(i).filter(|_| driving && shifts && strip.now.is_some())
    {
        let at = |v: Option<f32>| {
            v.map(|v| v * view.rpm_per_speed).filter(|rpm| (1.0..=strip.max).contains(rpm))
        };
        let up = at(shift_speed(&s.map, Way::Up, i, signals.throttle));
        let down = at(shift_speed(&s.map, Way::Down, i, signals.throttle));
        // A braking driver is above the point for an upshift, but it is not
        // coming. Only what lies ahead is worth showing.
        // The marker of a change that is coming stays when it is passed.
        let target = s.status.target;
        let up = up.filter(|rpm| target > gear || *rpm >= signals.rpm);
        let down = down.filter(|rpm| target < gear || *rpm <= signals.rpm);
        strip.up = up.map(|rpm| (rpm, lang.up_to(gear + 1).into()));
        strip.down = down.filter(|_| gear > 1).map(|rpm| (rpm, lang.down_to(gear - 1).into()));
    }
    Some(strip)
}

/// The gear, what the gearbox thinks, and the two dials as figures.
fn gear(shell: &Shell) -> Div {
    let (s, lang) = (&shell.s, shell.lang());
    let live = s.link.state.is_live();
    let st = &s.status;
    let letter: SharedString = match st.phase {
        _ if !live => "–".into(),
        Phase::Idle => "–".into(),
        Phase::Neutral => "N".into(),
        Phase::Reverse => "R".into(),
        _ => st.gear.to_string().into(),
    };
    let thought = if !live {
        lang.link(s)
    } else if !s.enabled && s.demo.is_none() {
        lang.words().only_watching.to_owned()
    } else if let Some(gate) = lang.gate(s.output.gate).filter(|_| s.demo.is_none()) {
        gate.to_owned()
    } else if matches!(st.phase, Phase::Driving | Phase::Shifting) {
        lang.thought(st.gear, st.target, st.reason)
    } else {
        String::new()
    };
    let held_up = live && s.demo.is_none() && s.enabled && s.output.gate != Gate::Open;
    let digit = div()
        .flex_1()
        .font(theme::display_font())
        .text_size(theme::GEAR)
        .line_height(relative(0.86))
        .child(letter);
    let value = |v: f32| if live { number(v) } else { "–".into() };
    div()
        .flex()
        .flex_col()
        .child(
            div().flex().items_center().child(digit).child(
                div()
                    .flex_none()
                    .w(px(124.))
                    .flex()
                    .flex_col()
                    .gap_4()
                    .child(figure(
                        value(st.signals.speed * shell.speed_scale()),
                        shell.speed_unit(),
                    ))
                    .child(figure(value(st.signals.rpm), "rpm")),
            ),
        )
        .child(
            // Two lines, so that nothing below moves when the reason changes.
            div()
                .h(px(44.))
                .mt_3()
                .line_height(px(22.))
                .text_color(if held_up { theme::alarm() } else { theme::text() })
                .child(thought),
        )
}

fn figure(value: SharedString, unit: &'static str) -> Div {
    div()
        .child(
            div()
                .font(theme::display_font())
                .text_size(theme::FIGURE)
                .line_height(relative(1.0))
                .child(value),
        )
        .child(div().text_size(theme::SMALL).text_color(theme::text_muted()).child(unit))
}

fn modes(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let lang = shell.lang();
    let choices = DriveMode::ALL.map(|mode| {
        let selected = shell.s.settings.shifting.mode == mode;
        Choice::new(
            lang.mode(mode),
            selected,
            cx.listener(move |this, _, _, cx| {
                this.set_mode(mode, cx);
            }),
        )
    });
    segmented("mode", lang.words().driving_mode, choices.into())
}

fn pedals(shell: &Shell) -> Div {
    let (st, lang) = (&shell.s.status, shell.lang());
    let w = lang.words();
    let live = if shell.s.link.state.is_live() { 1.0 } else { 0.0 };
    div()
        .flex()
        .flex_col()
        .gap_4()
        .child(
            div()
                .flex()
                .gap_4()
                .child(meter(w.throttle, st.signals.throttle * live, None).flex_1())
                .child(meter(w.brake, st.signals.brake * live, None).flex_1()),
        )
        .child(meter(w.driving_style, st.sport * live, Some((w.calm, w.sporty))))
}

/// Engine speed over road speed, one ray per gear. The heart of the program:
/// a gear change is a jump from one ray to the next.
fn chart(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let (s, lang) = (&shell.s, shell.lang());
    let w = lang.words();
    let title = div()
        .flex()
        .justify_between()
        .items_baseline()
        .gap_4()
        .child(heading(w.gear_chart))
        .children(s.car.filter(|_| s.demo.is_none()).map(|c| {
            div().text_size(theme::SMALL).text_color(theme::text_muted()).child(car_name(shell, &c))
        }));
    let area = div().id("gear-chart").flex_1().min_h_0().rounded(theme::RADIUS).bg(theme::deep());
    let Some(plot) = gear_plot(shell) else {
        return div().flex_1().min_h_0().flex().flex_col().gap_3().child(title).child(
            area.flex().items_center().justify_center().p_6().child(help(w.gear_chart_empty)),
        );
    };
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap_3()
        .child(title)
        .child(
            area.on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                .child(plot.render()),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x_5()
                .children(
                    (shell.s.settings.shifting.mode != DriveMode::Manual)
                        .then(|| key(theme::text(), w.legend_plan)),
                )
                .child(key(theme::quiet(), w.legend_gear))
                .child(now(w.legend_now)),
        )
}

/// What to do first, in place of dials that have nothing to show yet.
fn welcome(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    let lang = shell.lang();
    let w = lang.words();
    let go = |id: &'static str, label: &'static str, page: Page, cx: &mut Context<Shell>| {
        button(id, label, Look::Plain, cx.listener(move |this, _, _, cx| this.go(page, cx)))
    };
    let step = |n: &'static str, content: Div| {
        div()
            .flex()
            .gap_4()
            .child(
                div()
                    .flex_none()
                    .w(px(26.))
                    .font(theme::display_font())
                    .text_size(theme::FIGURE)
                    .line_height(relative(0.9))
                    .text_color(theme::accent())
                    .child(n),
            )
            .child(content.flex_1().min_w_0().max_w(px(520.)))
    };
    div()
        .id("welcome")
        .size_full()
        .overflow_y_scrollbar()
        .p_6()
        .flex()
        .flex_col()
        .gap_6()
        .child(page_title(w.welcome))
        .child(
            div()
                .flex()
                .flex_col()
                .gap_5()
                .child(step("1", div().child(w.welcome_open)))
                .child(step(
                    "2",
                    div()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(w.welcome_enter)
                        .child(super::connection::values(shell).max_w(px(360.))),
                ))
                .child(step("3", div().child(w.welcome_manual))),
        )
        .child(
            div()
                .flex()
                .gap_2()
                .child(go("welcome-connection", w.welcome_trouble, Page::Connection, cx))
                .child(go("welcome-simulator", w.try_simulator, Page::Simulator, cx)),
        )
        .child(
            section(w.driving_mode)
                .child(modes(shell, cx))
                .child(help(lang.mode_help(shell.s.settings.shifting.mode))),
        )
}

/// An entry of a legend for a line.
pub fn key(color: Rgba, text: &'static str) -> Div {
    entry(div().w(px(16.)).h(px(3.)).bg(color), text)
}

/// The same for a dashed line.
pub fn dashed_key(color: Rgba, text: &'static str) -> Div {
    let dash = || div().w(px(6.)).h(px(3.)).bg(color);
    entry(div().flex().gap(px(4.)).child(dash()).child(dash()), text)
}

/// The entry for the point where the car is.
pub fn now(text: &'static str) -> Div {
    entry(div().size(px(9.)).bg(theme::accent()), text)
}

fn entry(mark: Div, text: &'static str) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .text_size(theme::SMALL)
        .text_color(theme::text_muted())
        .child(mark.rounded_full())
        .child(text)
}

fn gear_plot(shell: &Shell) -> Option<Plot> {
    let (s, lang) = (&shell.s, shell.lang());
    let gears: Vec<GearView> = s.gears.iter().copied().filter(|g| g.rpm_per_speed > 0.0).collect();
    let limit = s.engine.limit;
    let top = gears.last().filter(|_| limit > 0.0)?;
    let signals = &s.status.signals;
    let fastest = (limit / top.rpm_per_speed).clamp(10.0, 140.0).max(signals.speed * 1.05);
    let x = Axis::new(fastest * 1.04, 8.0, shell.speed_scale(), shell.speed_unit());
    let y = Axis::new(s.engine.max.max(limit) * 1.02, 6.0, 1.0, "rpm");
    let mut plot = Plot::new(x, y);

    plot.limit(limit, shell.lang().words().limiter);
    for (i, g) in gears.iter().enumerate() {
        let end = (limit / g.rpm_per_speed).min(fastest);
        let ray = vec![(0.0, 0.0), (end, end * g.rpm_per_speed)];
        if g.known {
            plot.line(ray, theme::faded(theme::quiet(), 0.9), 1.5);
        } else {
            plot.dashes(ray, theme::faded(theme::quiet(), 0.7), 1.5);
        }
        let current = i + 1 == usize::from(s.status.gear);
        let ink = if current { theme::text() } else { theme::text_muted() };
        plot.label((end, end * g.rpm_per_speed), (i + 1).to_string(), ink, Anchor::Above);
    }
    if shell.s.settings.shifting.mode != DriveMode::Manual {
        plot.line(sawtooth(&s.map, &gears, signals.throttle, limit), theme::text(), 2.5);
    }
    if s.link.state.is_live() {
        let trail: Vec<_> = shell.trail.iter().map(|(_, v, rpm)| (*v, *rpm)).collect();
        for (i, pair) in trail.windows(2).enumerate() {
            let age = (i + 1) as f32 / trail.len() as f32;
            plot.line(pair.to_vec(), theme::faded(theme::accent(), age * 0.7), 3.0);
        }
        plot.dot((signals.speed, signals.rpm), 6.0, theme::accent());
    }
    let (scale, unit) = (shell.speed_scale(), shell.speed_unit());
    plot.describe(move |v, _| {
        let mut lines = vec![SharedString::from(format!("{:.0} {unit}", v * scale))];
        for (i, g) in gears.iter().enumerate() {
            let rpm = v * g.rpm_per_speed;
            if rpm <= limit {
                lines.push(lang.gear_at(i + 1, &number(rpm)).into());
            }
        }
        lines
    });
    Some(plot)
}

/// The path of the engine speed while accelerating with this much throttle.
fn sawtooth(map: &ShiftMap, gears: &[GearView], throttle: f32, limit: f32) -> Vec<(f32, f32)> {
    let mut points = vec![(0.0, 0.0)];
    let mut start = 0.0;
    for (i, g) in gears.iter().enumerate() {
        points.push((start, start * g.rpm_per_speed));
        let end = shift_speed(map, Way::Up, i, throttle).filter(|v| *v > start);
        let last = limit / g.rpm_per_speed;
        let Some(end) = end.filter(|_| i + 1 < gears.len()) else {
            points.push((last, last * g.rpm_per_speed));
            break;
        };
        points.push((end, end * g.rpm_per_speed));
        start = end;
    }
    points
}

#[derive(Clone, Copy, PartialEq)]
enum Way {
    Up,
    Down,
}

/// When the gear with this index is left this way.
fn shift_speed(map: &ShiftMap, way: Way, gear: usize, pedal: f32) -> Option<f32> {
    let at = |i: usize| {
        let row = map.rows.get(i)?;
        let speeds = if way == Way::Up { &row.up } else { &row.down };
        speeds.get(gear).copied().flatten()
    };
    let next = map.rows.iter().position(|r| r.pedal >= pedal)?;
    let Some(before) = next.checked_sub(1) else { return at(next) };
    let (low, high) = (map.rows[before].pedal, map.rows[next].pedal);
    match (at(before), at(next)) {
        (Some(a), Some(b)) => Some(a + (b - a) * (pedal - low) / (high - low).max(1e-3)),
        (a, b) => b.or(a),
    }
}

fn car_name(shell: &Shell, car: &CarView) -> String {
    let performance = car.key.performance_index;
    let class = match car.class {
        // Horizon 6 put class R below X.
        6 if performance < 999 => "R",
        6 | 7 => "X",
        c => ["D", "C", "B", "A", "S1", "S2"].get(c as usize).copied().unwrap_or("?"),
    };
    let lang = shell.lang();
    lang.car(car.key.ordinal, class, performance, lang.drivetrain(car.drivetrain))
}

fn shifts(shell: &Shell) -> Div {
    let (s, lang) = (&shell.s, shell.lang());
    let w = lang.words();
    let list =
        div().flex_none().h(px(150.)).flex().flex_col().gap_2().child(heading(w.recent_shifts));
    if s.shifts.is_empty() {
        return list.child(help(w.no_shifts));
    }
    list.child(div().flex().flex_col().children(s.shifts.iter().take(4).map(|r| {
        let why = match r.by {
            ShiftBy::Program => lang.reason(r.reason),
            ShiftBy::Driver => w.by_hand,
        };
        div()
            .flex()
            .gap_3()
            .py(px(3.))
            .border_b_1()
            .border_color(theme::line())
            .child(
                div()
                    .w(px(48.))
                    .font_weight(FontWeight::MEDIUM)
                    .child(format!("{} → {}", r.from, r.to)),
            )
            .child(div().flex_1().min_w_0().truncate().child(why))
            .child(
                div()
                    .w(px(72.))
                    .text_right()
                    .text_color(theme::text_muted())
                    .child(shell.speed(r.speed)),
            )
            .child(
                div()
                    .w(px(76.))
                    .text_right()
                    .text_color(theme::text_muted())
                    .child(format!("{} rpm", number(r.rpm))),
            )
    })))
}

impl Shell {
    fn set_mode(&mut self, mode: DriveMode, cx: &mut Context<Self>) {
        self.configure(cx, |s| s.shifting.mode = mode);
    }
}

const _: () = assert!(MAX_GEARS <= 12, "labels would collide");

#[cfg(test)]
mod tests {
    use super::*;
    use fhrg_runtime::ShiftMapRow;

    fn map() -> ShiftMap {
        let row = |pedal, v| ShiftMapRow { pedal, up: vec![Some(v), None], down: vec![None, None] };
        ShiftMap { rows: vec![row(0.1, 5.0), row(1.0, 23.0)], gears: 2 }
    }

    #[test]
    fn shift_speed_follows_the_pedal() {
        for (pedal, v) in [(0.0, 5.0), (0.1, 5.0), (0.55, 14.0), (1.0, 23.0)] {
            assert!((shift_speed(&map(), Way::Up, 0, pedal).unwrap() - v).abs() < 1e-3, "{pedal}");
        }
        assert_eq!(shift_speed(&map(), Way::Up, 1, 0.5), None);
        assert_eq!(shift_speed(&ShiftMap::default(), Way::Down, 0, 0.5), None);
    }

    #[test]
    fn plan_jumps_between_gears() {
        let gear = |rpm_per_speed| GearView { rpm_per_speed, known: true };
        let path = sawtooth(&map(), &[gear(200.0), gear(100.0)], 1.0, 6000.0);
        assert_eq!(path, [(0.0, 0.0), (0.0, 0.0), (23.0, 4600.0), (23.0, 2300.0), (60.0, 6000.0)]);
    }
}
