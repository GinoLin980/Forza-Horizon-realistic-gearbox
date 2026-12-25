use crate::shell::Shell;
use crate::theme;
use crate::widgets::{Look, button, fact, help, page, section};
use fhrg_runtime::{Command, Finding, Fix, REFLECT_IP, REPOSITORY, Severity};
use gpui::{
    AnyElement, Context, Div, Entity, FontWeight, IntoElement, ParentElement, Styled, div,
    prelude::*, px,
};
use gpui_component::input::{Input, InputState};

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let w = shell.lang().words();
    let content = vec![
        div()
            .flex()
            .gap_8()
            .items_start()
            .child(in_the_game(shell).flex_none().w(px(300.)))
            .child(findings(shell, cx).flex_1().min_w_0())
            .into_any_element(),
        port(shell, cx).into_any_element(),
        forward(shell, cx).into_any_element(),
        recording(shell, cx).into_any_element(),
    ];
    page("connection", w.connection, content)
}

fn in_the_game(shell: &Shell) -> Div {
    let w = shell.lang().words();
    let addresses = &shell.s.addresses;
    section(w.in_the_game).child(help(w.in_the_game_where)).child(values(shell)).when(
        !addresses.is_empty(),
        |d| {
            let list = addresses.iter().map(ToString::to_string).collect::<Vec<_>>();
            d.child(help(w.also_xbox)).child(div().font_weight(FontWeight::MEDIUM).children(list))
        },
    )
}

/// The three settings of the game that matter.
pub fn values(shell: &Shell) -> Div {
    let w = shell.lang().words();
    let ip = if shell.s.reflecting { REFLECT_IP.to_string() } else { "127.0.0.1".into() };
    div()
        .flex()
        .flex_col()
        .child(fact(w.data_out, w.on))
        .child(fact(w.ip_address, ip))
        .child(fact(w.ip_port, shell.s.link.port.to_string()))
}

fn findings(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let list = shell.s.findings.iter().enumerate().map(|(i, f)| finding(shell, i, f, cx));
    let list = list.collect::<Vec<_>>();
    section(w.findings)
        .children(list)
        .when(shell.s.reflecting, |d| {
            d.child(div().flex().gap_3().items_center().child(w.reflecting).child(button(
                "stop-reflecting",
                w.stop,
                Look::Plain,
                cx.listener(|this, _, _, _| this.send(Command::StopReflecting)),
            )))
        })
        .child(
            button(
                "check",
                w.check_again,
                Look::Plain,
                cx.listener(|this, _, _, _| {
                    this.send(Command::Diagnose);
                }),
            )
            .self_start(),
        )
}

fn finding(shell: &Shell, i: usize, f: &Finding, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let (title, detail) = lang.finding(f);
    let color = match f.severity {
        Severity::Ok => theme::good(),
        Severity::Info => theme::text_muted(),
        Severity::Warning => theme::accent(),
        Severity::Error => theme::alarm(),
    };
    let fix = f.fix.clone().map(|fix| {
        let label = lang.fix(&fix);
        // Only the most serious problem gets the loud button.
        let look =
            if i == 0 && f.severity >= Severity::Warning { Look::Primary } else { Look::Plain };
        button(
            ("fix", i),
            label,
            look,
            cx.listener(move |this, _, window, cx| {
                if let Fix::UsePort(port) = fix {
                    this.use_port(port, window, cx);
                }
                this.send(Command::Repair(fix.clone()));
            }),
        )
        .self_start()
        .when(shell.s.repairing, |d| d.opacity(0.5))
    });
    div()
        .flex()
        .gap_3()
        .child(div().flex_none().mt(px(6.)).size(px(10.)).rounded_full().bg(color))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_2()
                .child(
                    div()
                        .child(div().font_weight(FontWeight::MEDIUM).child(title))
                        .child(help(detail)),
                )
                .children(fix),
        )
}

/// A text field with the button that makes it count.
pub fn field(
    id: &'static str,
    label: &'static str,
    state: &Entity<InputState>,
    width: f32,
    shell: &Shell,
    cx: &mut Context<Shell>,
    apply: fn(&mut Shell, &mut Context<Shell>),
) -> Div {
    div()
        .flex()
        .items_center()
        .gap_2()
        .child(div().w(px(width)).child(Input::new(state).aria_label(label)))
        .child(button(
            id,
            shell.lang().words().apply,
            Look::Plain,
            cx.listener(move |this, _, _, cx| apply(this, cx)),
        ))
}

fn error(text: &str) -> Div {
    div().text_size(theme::SMALL).text_color(theme::alarm()).child(text.to_owned())
}

fn port(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    section(w.port)
        .child(field("apply-port", w.port, &shell.port, 110., shell, cx, Shell::apply_port))
        .when(shell.port_wrong, |d| d.child(error(w.invalid_port)))
        .child(help(w.port_help))
}

fn forward(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    let input = &shell.forward;
    section(w.forward)
        .child(field("apply-forward", w.forward, input, 360., shell, cx, Shell::apply_forward))
        .when(shell.forward_wrong, |d| d.child(error(w.invalid_targets)))
        .children(shell.s.link.forward_error.as_deref().map(error))
        .child(help(w.forward_help))
}

fn recording(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    let running = shell.s.recording.is_some();
    let label = if running { w.stop_recording } else { w.record };
    let toggle = cx.listener(move |this: &mut Shell, _: &gpui::ClickEvent, _, _| {
        this.send(if running { Command::StopRecording } else { Command::StartRecording });
    });
    section(w.recording)
        .child(div().flex().gap_2().child(button("record", label, Look::Plain, toggle)).child(
            button("report", w.report_problem, Look::Quiet, |_, _, cx| {
                cx.open_url(&format!("{REPOSITORY}/issues"));
            }),
        ))
        .child(help(w.recording_help))
}
