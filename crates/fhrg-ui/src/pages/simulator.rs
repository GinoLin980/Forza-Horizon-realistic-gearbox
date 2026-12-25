use crate::shell::{Page, Shell};
use crate::theme;
use crate::widgets::{Look, RING, button, heading, help, list_row, page_title, radio_group};
use fhrg_runtime::{Command, DemoChoice, demo_scenarios, demo_vehicles};
use gpui::{AnyElement, Context, Div, IntoElement, ParentElement, SharedString, Styled, div};
use gpui_component::scroll::ScrollableElement as _;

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
                .child(start(shell, cx)),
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

fn start(shell: &Shell, cx: &mut Context<Shell>) -> impl IntoElement {
    button(
        "start",
        shell.lang().words().start,
        Look::Primary,
        cx.listener(|this, _, _, cx| {
            this.send(Command::StartDemo(this.demo));
            this.go(Page::Drive, cx);
        }),
    )
}

fn list(
    shell: &Shell,
    id: &'static str,
    title: &'static str,
    items: Vec<(String, DemoChoice)>,
    cx: &mut Context<Shell>,
) -> Div {
    let rows = items.into_iter().enumerate().map(|(i, (name, choice))| {
        list_row(
            (id, i),
            name,
            choice == shell.demo,
            cx.listener(move |this, _, _, cx| {
                this.demo = choice;
                cx.notify();
            }),
        )
    });
    let rows = rows.collect::<Vec<_>>();
    div().flex_1().min_w_0().min_h_0().flex().flex_col().gap_2().child(heading(title)).child(
        radio_group(SharedString::from(format!("{id}-list")), title)
            .flex_1()
            .min_h_0()
            .overflow_y_scrollbar()
            .id(id)
            .p(RING)
            // Beside the scroll bar.
            .pr_4()
            .rounded(theme::RADIUS)
            .bg(theme::deep())
            .children(rows),
    )
}
