use super::drive::{dashed_key, key, now};
use crate::chart::{Axis, Plot, number};
use crate::shell::Shell;
use crate::theme;
use crate::widgets::{fact, help, page, section};
use gpui::{
    AnyElement, Context, Div, FontWeight, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px,
};
use std::f32::consts::PI;

/// W per metric horsepower. Forza uses it outside of the USA.
const PS: f32 = 735.499;
/// W per mechanical horsepower.
const HP: f32 = 745.7;

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let w = shell.lang().words();
    let mut content = Vec::new();
    let e = &shell.s.engine;
    if e.curve.len() < 2 || shell.s.car.is_none() {
        content.push(help(w.engine_empty).into_any_element());
        return page("engine", w.engine, content);
    }
    content.push(curves(shell, cx).into_any_element());
    content.push(
        div()
            .flex()
            .gap_8()
            .child(facts(shell).flex_1().min_w_0())
            .child(gears(shell).flex_1().min_w_0())
            .into_any_element(),
    );
    page("engine", w.engine, content)
}

/// Torque and power have different units, so they get a chart each.
fn curves(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    let e = &shell.s.engine;
    let (unit, watts) = power_unit(shell);
    let power = |(rpm, nm): (f32, f32)| (rpm, nm * rpm * PI / 30.0 / watts);
    let torque = |p| p;
    let chart = |id: &'static str,
                 name: &'static str,
                 unit: &'static str,
                 f: &dyn Fn((f32, f32)) -> (f32, f32),
                 cx: &mut Context<Shell>| {
        let assumed: Vec<_> = e.curve.iter().copied().map(f).collect();
        let measured: Vec<_> = e.measured.iter().copied().map(f).collect();
        let highest = assumed.iter().chain(&measured).map(|p| p.1).fold(1.0, f32::max);
        let mut plot =
            Plot::new(Axis::new(e.max, 5.0, 1.0, "rpm"), Axis::new(highest * 1.1, 4.0, 1.0, unit));
        plot.dashes(assumed.clone(), theme::quiet(), 2.0);
        plot.line(measured, theme::text(), 2.5);
        if shell.s.link.state.is_live() {
            let s = &shell.s.status.signals;
            plot.dot(f((s.rpm, s.torque.max(0.0))), 5.0, theme::accent());
        }
        plot.describe(move |rpm, _| {
            let near = |p: &&(f32, f32)| (p.0 - rpm).abs() as i32;
            let Some(p) = assumed.iter().min_by_key(near) else { return Vec::new() };
            vec![format!("{} rpm", number(p.0)).into(), format!("{} {unit}", number(p.1)).into()]
        });
        section(name).flex_1().min_w_0().child(
            div()
                .id(id)
                .h(px(250.))
                .rounded(theme::RADIUS)
                .bg(theme::deep())
                .on_mouse_move(cx.listener(|_, _, _, cx| cx.notify()))
                .on_hover(cx.listener(|_, _, _, cx| cx.notify()))
                .child(plot.render()),
        )
    };
    div()
        .flex()
        .flex_col()
        .gap_3()
        .child(
            div()
                .flex()
                .gap_8()
                .child(chart("torque", w.torque, "Nm", &torque, cx))
                .child(chart("power", w.power, unit, &power, cx)),
        )
        .child(
            div()
                .flex()
                .flex_wrap()
                .gap_x_5()
                .child(key(theme::text(), w.measured))
                .child(dashed_key(theme::quiet(), w.assumed))
                .child(now(w.legend_now)),
        )
}

fn power_unit(shell: &Shell) -> (&'static str, f32) {
    match shell.s.settings.units {
        fhrg_runtime::Units::Metric => ("PS", PS),
        fhrg_runtime::Units::Imperial => ("hp", HP),
    }
}

fn facts(shell: &Shell) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let (e, st) = (&shell.s.engine, &shell.s.status);
    let (unit, watts) = power_unit(shell);
    let rpm = |v: f32| format!("{} rpm", number(v));
    let unknown = || w.not_measured.to_owned();
    let limiter =
        if e.limit_known { rpm(e.limit) } else { format!("{} ({})", rpm(e.limit), w.estimated) };
    let peak = format!("{} {unit}, {}", number(e.peak_power.1 / watts), rpm(e.peak_power.0));
    let mass = match shell.s.settings.units {
        fhrg_runtime::Units::Metric => st.mass.map(|m| format!("{} kg", number(m))),
        fhrg_runtime::Units::Imperial => st.mass.map(|m| format!("{} lb", number(m * 2.204_62))),
    };
    div().flex().flex_col().children([
        fact(w.kind, lang.engine_kind(st.engine_kind)),
        fact(w.gearbox, lang.gearbox_kind(st.gearbox_kind)),
        fact(w.idle, rpm(e.idle)),
        fact(w.limiter, limiter),
        fact(w.peak_power, peak),
        fact(w.curve_measured, format!("{:.0} %", e.coverage * 100.0)),
        fact(w.mass, mass.unwrap_or_else(unknown)),
        fact(w.response, st.latency.map_or_else(unknown, |t| format!("{:.0} ms", t * 1000.0))),
    ])
}

fn gears(shell: &Shell) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let round = 100.0;
    let speed = round / shell.speed_scale();
    let title = lang.rpm_at(&format!("{round:.0} {}", shell.speed_unit()));
    let row = |a: SharedString, b: SharedString, c: SharedString| {
        div()
            .flex()
            .gap_4()
            .py(px(5.))
            .border_b_1()
            .border_color(theme::line())
            .child(div().w(px(44.)).child(a))
            .child(div().flex_1().text_right().font_weight(FontWeight::MEDIUM).child(b))
            .child(div().w(px(90.)).text_right().text_color(theme::text_muted()).child(c))
    };
    div()
        .flex()
        .flex_col()
        .child(row(w.gear.into(), title.into(), "".into()).text_color(theme::text_muted()))
        .children(shell.s.gears.iter().enumerate().map(|(i, g)| {
            let rpm = g.rpm_per_speed * speed;
            row(
                (i + 1).to_string().into(),
                if g.rpm_per_speed > 0.0 { number(rpm) } else { "–".into() },
                if g.known { w.measured } else { w.assumed }.into(),
            )
        }))
}
