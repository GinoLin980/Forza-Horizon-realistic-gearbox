use super::drive::{dashed_key, key, now};
use crate::chart::{Anchor, Axis, Plot};
use crate::shell::Shell;
use crate::theme;
use crate::widgets::{
    Choice, LESS_MORE, Look, button, heading, help, page, section, segmented, stepper, switch,
};
use fhrg_runtime::{Command, DriveMode, GearboxChoice, GearboxKind, ShiftMapRow};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement, SharedString, StatefulInteractiveElement,
    Styled, div, prelude::*, px,
};
use gpui_component::slider::Slider;

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let w = shell.lang().words();
    let content = vec![
        chart(shell, cx).into_any_element(),
        choices(shell, cx).into_any_element(),
        tuning(shell, cx).into_any_element(),
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                button(
                    "relearn",
                    w.relearn,
                    Look::Plain,
                    cx.listener(|this, _, _, _| {
                        this.send(Command::Relearn);
                    }),
                )
                .self_start(),
            )
            .child(help(w.relearn_help))
            .into_any_element(),
    ];
    page("shift-points", w.shift_points, content)
}

fn chart(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    let area = div().id("map").h(px(330.)).rounded(theme::RADIUS).bg(theme::deep());
    let Some(plot) = plot(shell) else {
        let empty = area.flex().items_center().justify_center().p_6().child(help(w.map_empty));
        return section(w.map_title).child(empty);
    };
    section(w.map_title)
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
                .child(key(theme::text(), w.legend_up))
                .child(dashed_key(theme::quiet(), w.legend_down))
                .child(now(w.legend_now)),
        )
}

fn plot(shell: &Shell) -> Option<Plot> {
    let (s, lang) = (&shell.s, shell.lang());
    let map = s.map.clone();
    let all = map.rows.iter().flat_map(|r| r.up.iter().chain(&r.down)).flatten();
    let fastest = all.copied().fold(0.0, f32::max);
    if fastest <= 0.0 {
        return None;
    }
    let signals = &s.status.signals;
    let fastest = (fastest * 1.1).max(signals.speed * 1.05);
    let x = Axis::new(fastest, 8.0, shell.speed_scale(), shell.speed_unit());
    let y = Axis::new(1.0, 5.0, 100.0, "%");
    let mut plot = Plot::new(x, y);
    let curve = |pick: &dyn Fn(&ShiftMapRow) -> Option<f32>| -> Vec<(f32, f32)> {
        map.rows.iter().filter_map(|r| Some((pick(r)?, r.pedal))).collect()
    };
    for g in 0..usize::from(map.gears) {
        // The curve down from the next gear belongs to the same pair.
        plot.dashes(curve(&|r| r.down.get(g + 1).copied().flatten()), theme::quiet(), 2.0);
        let up = curve(&|r| r.up.get(g).copied().flatten());
        if let Some(end) = up.last().copied() {
            let name = format!("{}–{}", g + 1, g + 2);
            plot.line(up, theme::text(), 2.0);
            plot.label(end, name, theme::text_muted(), Anchor::Above);
        }
    }
    if s.link.state.is_live() {
        plot.dot((signals.speed, signals.throttle), 6.0, theme::accent());
    }
    let (scale, unit) = (shell.speed_scale(), shell.speed_unit());
    plot.describe(move |_, pedal| {
        let near = |r: &&ShiftMapRow| ((r.pedal - pedal).abs() * 1000.0) as i32;
        let Some(row) = map.rows.iter().min_by_key(near) else { return Vec::new() };
        let speed = |v: Option<f32>| {
            v.map_or_else(|| "–".to_owned(), |v| format!("{:.0} {unit}", v * scale))
        };
        let mut lines = vec![SharedString::from(lang.at_throttle(row.pedal))];
        for (g, up) in row.up.iter().enumerate().filter(|(_, up)| up.is_some()) {
            let down = row.down.get(g + 1).copied().flatten();
            lines.push(lang.between(g + 1, &speed(*up), &speed(down)).into());
        }
        lines
    });
    Some(plot)
}

fn choices(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let now = shell.s.settings.shifting;
    let modes = DriveMode::ALL.map(|mode| {
        let pick = cx.listener(move |this: &mut Shell, _, _, cx| {
            this.configure(cx, |s| s.shifting.mode = mode);
        });
        Choice::new(lang.mode(mode), now.mode == mode, pick)
    });
    let kinds = [
        GearboxChoice::Auto,
        GearboxChoice::Fixed(GearboxKind::TorqueConverter),
        GearboxChoice::Fixed(GearboxKind::DualClutch),
        GearboxChoice::Fixed(GearboxKind::Sequential),
        GearboxChoice::Fixed(GearboxKind::HeavyTruck),
    ];
    let kinds = kinds.map(|kind| {
        let pick = cx.listener(move |this: &mut Shell, _, _, cx| {
            this.configure(cx, |s| s.shifting.gearbox = kind);
        });
        Choice::new(lang.gearbox_choice(kind), now.gearbox == kind, pick)
    });
    div()
        .flex()
        .flex_col()
        .gap_6()
        .child(
            section(w.driving_mode)
                .child(segmented("mode", w.driving_mode, modes.into()))
                .child(help(lang.mode_help(now.mode))),
        )
        .child(
            section(w.gearbox)
                .child(segmented("gearbox", w.gearbox, kinds.into()))
                .child(help(w.gearbox_help)),
        )
}

fn tuning(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let now = shell.s.settings.shifting;
    let hold = |by: f32| {
        cx.listener(move |this: &mut Shell, _: &gpui::ClickEvent, _, cx| {
            this.configure(cx, |s| {
                s.shifting.manual_hold = (s.shifting.manual_hold.round() + by).clamp(0.0, 30.0);
            });
        })
    };
    let (less, more) = (hold(-1.0), hold(1.0));
    div()
        .flex()
        .flex_col()
        .gap_5()
        .child(
            div()
                .max_w(px(420.))
                .flex()
                .flex_col()
                .gap_2()
                .child(heading(w.shift_bias))
                .child(Slider::new(&shell.bias).accessibility_label(w.shift_bias))
                .child(
                    div()
                        .flex()
                        .justify_between()
                        .text_size(theme::SMALL)
                        .text_color(theme::text_muted())
                        .child(w.earlier)
                        .child(w.later),
                ),
        )
        .child(div().flex().items_center().gap_4().child(w.manual_hold).child(stepper(
            "hold",
            w.manual_hold,
            LESS_MORE,
            lang.seconds(now.manual_hold),
            less,
            more,
        )))
        .child(switch(
            "corners",
            w.hold_corners,
            now.hold_in_corners,
            cx.processor(|this: &mut Shell, on, _, cx| {
                this.configure(cx, |s| s.shifting.hold_in_corners = on)
            }),
        ))
        .child(switch(
            "descent",
            w.engine_braking,
            now.engine_braking,
            cx.processor(|this: &mut Shell, on, _, cx| {
                this.configure(cx, |s| s.shifting.engine_braking = on)
            }),
        ))
}
