use crate::shell::{Page, Shell};
use crate::theme;
use crate::widgets::{Look, button, heading, help, page_title};
use fhrg_runtime::{Command, DemoChoice, demo_scenarios, demo_vehicles};
use gpui::{
    AnyElement, Context, Div, IntoElement, ParentElement, Role, SharedString,
    StatefulInteractiveElement, Styled, div, prelude::*, px,
};

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let lang = shell.lang();
    let w = lang.words();
    let vehicles = demo_vehicles().into_iter().map(|(id, name)| {
        let choice = DemoChoice { vehicle: id, ..shell.demo };
        (lang.vehicle(id, name), choice)
    });
    let scenarios = demo_scenarios().into_iter().map(|(id, name)| {
        let choice = DemoChoice { scenario: id, ..shell.demo };
        (lang.scenario(id, name), choice)
    });
    let (vehicles, scenarios) = (vehicles.collect(), scenarios.collect());
    div()
        .size_full()
        .p_6()
        .flex()
        .flex_col()
        .gap_5()
        .child(
            div()
                .flex()
                .items_start()
                .justify_between()
                .gap_6()
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap_2()
                        .child(page_title(w.simulator))
                        .child(help(w.sim_intro))
                        .child(help(w.sim_ends)),
                )
                .child(buttons(shell, cx)),
        )
        .child(
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .gap_6()
                .child(list(shell, "vehicles", w.vehicle, vehicles, cx))
                .child(list(shell, "scenarios", w.scenario, scenarios, cx)),
        )
        .into_any_element()
}

fn buttons(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let w = shell.lang().words();
    let start = button(
        "start",
        w.start,
        Look::Primary,
        cx.listener(|this, _, _, cx| {
            this.send(Command::StartDemo(this.demo));
            this.go(Page::Drive, cx);
        }),
    );
    let running = shell.s.demo.is_some();
    div()
        .flex_none()
        .flex()
        .gap_2()
        .when(running, |d| {
            d.child(button(
                "stop",
                w.stop,
                Look::Plain,
                cx.listener(|this, _, _, _| {
                    this.send(Command::StopDemo);
                }),
            ))
        })
        .child(start)
}

fn list(
    shell: &Shell,
    id: &'static str,
    title: &'static str,
    items: Vec<(String, DemoChoice)>,
    cx: &mut Context<Shell>,
) -> Div {
    let rows = items.into_iter().enumerate().map(|(i, (name, choice))| {
        let selected = choice == shell.demo;
        let name = SharedString::from(name);
        div()
            .id((id, i))
            .role(Role::RadioButton)
            .aria_label(name.clone())
            .aria_selected(selected)
            .tab_index(0)
            .px_3()
            .py(px(6.))
            .rounded(theme::RADIUS)
            .border_1()
            .border_color(gpui::transparent_black())
            .focus_visible(|s| s.border_color(theme::accent()))
            .cursor_pointer()
            .map(|d| match selected {
                true => d.bg(theme::text()).text_color(theme::on_accent()),
                false => d.hover(|s| s.bg(theme::raised())),
            })
            .on_click(cx.listener(move |this, _, _, cx| {
                this.demo = choice;
                cx.notify();
            }))
            .child(name)
    });
    let rows = rows.collect::<Vec<_>>();
    div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().child(heading(title)).child(
        div()
            .id(SharedString::from(format!("{id}-list")))
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .p_1()
            .rounded(theme::RADIUS)
            .bg(theme::deep())
            .children(rows),
    )
}
