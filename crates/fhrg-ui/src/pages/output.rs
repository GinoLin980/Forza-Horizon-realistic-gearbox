use crate::shell::{Shell, TEST_DELAY, key_name};
use crate::theme;
use crate::widgets::{
    Choice, Look, button, fact, help, option_row, page, section, segmented, stepper, switch,
};
use fhrg_runtime::{BackendKind, Command, HOLD_MS, Health, KeySlot, OutputConfig, VJoyLayout};
use gpui::{
    AnyElement, App, ClickEvent, Context, Div, IntoElement, ParentElement, Styled, Window, div,
    prelude::*, px,
};

const VJOY: &str = "https://github.com/BrunnerInnovation/vJoy/releases";
const VIGEM: &str = "https://github.com/nefarius/ViGEmBus/releases";
const HIDHIDE: &str = "https://github.com/nefarius/HidHide/releases";

pub fn render(shell: &Shell, cx: &mut Context<Shell>) -> AnyElement {
    let w = shell.lang().words();
    let content = vec![
        ways(shell, cx).into_any_element(),
        div()
            .flex()
            .gap_8()
            .items_start()
            .child(details(shell, cx).flex_1().min_w_0())
            .child(test(shell, cx).flex_1().min_w_0())
            .into_any_element(),
    ];
    page("output", w.shift_output, content)
}

fn ways(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let now = shell.s.settings.output.backend;
    let ways = [
        (BackendKind::Keyboard, w.keyboard_help),
        (BackendKind::VJoy, w.vjoy_help),
        (BackendKind::GamepadProxy, w.proxy_help),
    ];
    section(w.how_to_shift).gap_1().children(ways.into_iter().enumerate().map(
        |(i, (kind, detail))| {
            option_row(
                ("way", i),
                lang.backend(kind),
                detail,
                kind == now,
                cx.listener(move |this, _, _, cx| this.configure(cx, |s| s.output.backend = kind)),
            )
        },
    ))
}

fn details(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let out = &shell.s.settings.output;
    let health = &shell.s.output.health;
    let state = fact(w.state, lang.health(health));
    let hold = row(w.hold_time).child(stepper(
        "hold-ms",
        format!("{} ms", out.hold_ms),
        adjust(cx, -10, change_hold),
        adjust(cx, 10, change_hold),
    ));
    let missing = matches!(health, Health::DriverMissing | Health::DeviceMissing);
    let column = div().flex().flex_col().gap_4().child(state);
    match out.backend {
        BackendKind::Keyboard | BackendKind::Null => column
            .child(key_row(shell, KeySlot::ShiftUp, cx))
            .child(key_row(shell, KeySlot::ShiftDown, cx))
            .child(help(w.keys_help))
            .child(hold)
            .child(switch(
                "rumble",
                w.clear_rumble,
                out.clear_stuck_rumble,
                cx.processor(|this: &mut Shell, on, _, cx| {
                    this.configure(cx, |s| s.output.clear_stuck_rumble = on);
                }),
            )),
        BackendKind::VJoy => {
            let layouts = [VJoyLayout::default(), VJoyLayout::DirectGears { first_button: 1 }];
            let choices = layouts.into_iter().map(|layout| {
                let direct = |l: &VJoyLayout| matches!(l, VJoyLayout::DirectGears { .. });
                let name = if direct(&layout) { w.layout_direct } else { w.layout_sequential };
                let selected = direct(&layout) == direct(&out.vjoy_layout);
                Choice::new(
                    name,
                    selected,
                    cx.listener(move |this, _, _, cx| {
                        this.configure(cx, |s| s.output.vjoy_layout = layout);
                    }),
                )
            });
            let choices = choices.collect();
            column
                .when(missing, |d| d.child(link("get-vjoy", w.get_vjoy, VJOY)))
                .child(row(w.device).child(stepper(
                    "device",
                    lang.device(out.vjoy_device),
                    adjust(cx, -1, change_device),
                    adjust(cx, 1, change_device),
                )))
                .child(row(w.buttons).child(segmented("layout", choices)))
                .child(hold)
        }
        BackendKind::GamepadProxy => column
            .when(missing, |d| {
                d.child(
                    div().flex().gap_2().child(link("get-vigem", w.get_vigem, VIGEM)).child(link(
                        "get-hidhide",
                        w.get_hidhide,
                        HIDHIDE,
                    )),
                )
            })
            .child(hold),
    }
}

/// A click handler that moves a number by this much.
fn adjust(
    cx: &Context<Shell>,
    by: i32,
    change: fn(&mut OutputConfig, i32),
) -> impl Fn(&ClickEvent, &mut Window, &mut App) + use<> {
    let shell = cx.weak_entity();
    move |_, _, cx| {
        let _ = shell.update(cx, |this, cx| this.configure(cx, |s| change(&mut s.output, by)));
    }
}

fn change_hold(out: &mut OutputConfig, by: i32) {
    let range = i32::from(*HOLD_MS.start())..=i32::from(*HOLD_MS.end());
    out.hold_ms = (i32::from(out.hold_ms) + by).clamp(*range.start(), *range.end()) as u16;
}

fn change_device(out: &mut OutputConfig, by: i32) {
    out.vjoy_device = (i32::from(out.vjoy_device) + by).clamp(1, 16) as u8;
}

fn row(name: &'static str) -> Div {
    div().flex().flex_wrap().items_center().justify_between().gap_3().child(name)
}

fn link(id: &'static str, label: &'static str, url: &'static str) -> impl IntoElement {
    button(id, label, Look::Plain, move |_, _, cx| cx.open_url(url)).self_start()
}

/// A function and the key it is on. A click waits for a new one.
pub fn key_row(shell: &Shell, slot: KeySlot, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let waiting = shell.s.capturing == Some(slot);
    let key = shell.s.settings.key(slot);
    let label = if waiting { w.press_a_key.into() } else { key_name(key, w) };
    let look = if waiting { Look::Primary } else { Look::Plain };
    let id = match slot {
        KeySlot::ShiftUp => 0usize,
        KeySlot::ShiftDown => 1,
        KeySlot::Toggle => 2,
        KeySlot::Mode(mode) => 3 + mode as usize,
    };
    let optional = !matches!(slot, KeySlot::ShiftUp | KeySlot::ShiftDown);
    row(lang.key_slot(slot)).child(
        div()
            .flex()
            .gap_2()
            .when(optional && key.is_some() && !waiting, |d| {
                d.child(button(
                    ("remove-key", id),
                    w.remove,
                    Look::Quiet,
                    cx.listener(move |this, _, _, cx| this.configure(cx, |s| s.assign(slot, None))),
                ))
            })
            .child(
                button(
                    ("key", id),
                    label,
                    look,
                    cx.listener(move |this, _, window, cx| {
                        // Otherwise the new key would press this button as well.
                        window.blur(cx);
                        this.s.capturing = if waiting { None } else { Some(slot) };
                        this.send(if waiting {
                            Command::CancelCapture
                        } else {
                            Command::Capture(slot)
                        });
                        cx.notify();
                    }),
                )
                .min_w(px(110.))
                .text_center(),
            ),
    )
}

fn test(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let lang = shell.lang();
    let w = lang.words();
    let out = &shell.s.settings.output;
    let press = |id: &'static str, label: &'static str, up: bool, cx: &mut Context<Shell>| {
        button(
            id,
            label,
            Look::Plain,
            cx.listener(move |this, _, _, cx| {
                this.test(Command::TestShift { up, delay: TEST_DELAY }, cx);
            }),
        )
    };
    let direct = out.backend == BackendKind::VJoy
        && matches!(out.vjoy_layout, VJoyLayout::DirectGears { .. });
    let buttons = if direct {
        div().flex().flex_wrap().gap_2().children((1..=10u8).map(|gear| {
            button(
                ("test-gear", usize::from(gear)),
                lang.test_gear(gear),
                Look::Plain,
                cx.listener(move |this, _, _, cx| {
                    this.test(Command::TestGear { gear, delay: TEST_DELAY }, cx);
                }),
            )
        }))
    } else {
        div()
            .flex()
            .gap_2()
            .child(press("test-down", w.shift_down, false, cx))
            .child(press("test-up", w.shift_up, true, cx))
    };
    let bound_in_game = out.backend != BackendKind::Keyboard;
    section(w.test)
        .child(buttons)
        .children(
            shell.test_in().map(|s| div().text_color(theme::accent()).child(lang.pressing_in(s))),
        )
        .child(help(if bound_in_game { w.bind_help } else { w.test_help }))
}
