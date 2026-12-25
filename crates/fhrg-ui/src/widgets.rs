//! The few controls every page is made of.

use crate::theme;
use gpui::{
    AnyElement, App, BoxShadow, ClickEvent, Div, ElementId, FontWeight, IntoElement, ParentElement,
    Pixels, Role, SharedString, Stateful, StatefulInteractiveElement, Styled, Toggled, Window, div,
    point, prelude::*, px, relative,
};
use gpui_component::scroll::ScrollableElement as _;

type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App) + 'static>;

/// How far the focus ring reaches out. Whatever clips its content needs this
/// much padding.
pub const RING: Pixels = px(4.);

/// Everything that can be clicked reacts the same way.
pub fn clickable(id: impl Into<ElementId>, label: SharedString, role: Role) -> Stateful<Div> {
    div().id(id).role(role).aria_label(label).tab_index(0).cursor_pointer().focus_visible(|s| {
        // With a gap, so that it also shows around a yellow button.
        let ring = |color: gpui::Rgba, spread_radius| BoxShadow {
            color: color.into(),
            offset: point(px(0.), px(0.)),
            blur_radius: px(0.),
            spread_radius,
            inset: false,
        };
        s.shadow(vec![ring(theme::accent(), RING), ring(theme::ground(), px(2.))])
    })
}

/// One of several that exclude each other.
fn radio(id: impl Into<ElementId>, label: SharedString, selected: bool) -> Stateful<Div> {
    clickable(id, label, Role::RadioButton).aria_toggled(toggled(selected))
}

/// Goes around them.
pub fn radio_group(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Stateful<Div> {
    div().id(id).role(Role::RadioGroup).aria_label(label)
}

fn toggled(on: bool) -> Toggled {
    if on { Toggled::True } else { Toggled::False }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// One per region: what most people want to do here.
    Primary,
    Plain,
    /// Text only.
    Quiet,
}

pub fn button(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    look: Look,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    let (ground, hover, ink) = match look {
        Look::Primary => {
            (theme::accent().into(), theme::faded(theme::accent(), 0.85), theme::on_accent())
        }
        Look::Plain => (theme::raised().into(), theme::raised_hover().into(), theme::text()),
        Look::Quiet => (gpui::transparent_black(), theme::raised().into(), theme::text()),
    };
    clickable(id, label.clone(), Role::Button)
        .flex_none()
        .px_3()
        .py(px(6.))
        .rounded(theme::RADIUS)
        .bg(ground)
        .text_color(ink)
        .text_size(theme::BODY)
        .font_weight(FontWeight::MEDIUM)
        .hover(move |s| s.bg(hover))
        .active(|s| s.opacity(0.8))
        .on_click(on_click)
        .child(label)
}

pub struct Choice {
    pub label: SharedString,
    pub selected: bool,
    pub on_click: OnClick,
}

impl Choice {
    pub fn new(
        label: impl Into<SharedString>,
        selected: bool,
        on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    ) -> Self {
        Self { label: label.into(), selected, on_click: Box::new(on_click) }
    }
}

/// One of a few, all visible.
pub fn segmented(
    id: &'static str,
    label: impl Into<SharedString>,
    choices: Vec<Choice>,
) -> impl IntoElement {
    radio_group(id, label)
        .flex()
        .flex_none()
        .self_start()
        .p(px(3.))
        .gap(px(2.))
        .rounded(theme::RADIUS)
        .bg(theme::deep())
        .children(choices.into_iter().enumerate().map(|(i, c)| {
            radio((id, i), c.label.clone(), c.selected)
                .relative()
                .px_3()
                .py(px(5.))
                .rounded(px(3.))
                .text_size(theme::BODY)
                .font_weight(FontWeight::MEDIUM)
                .map(|d| match c.selected {
                    true => d.bg(theme::raised()).child(
                        div()
                            .absolute()
                            .left_3()
                            .right_3()
                            .bottom(px(2.))
                            .h(px(2.))
                            .rounded_full()
                            .bg(theme::accent()),
                    ),
                    false => d
                        .text_color(theme::text_soft())
                        .hover(|s| s.text_color(theme::text()).bg(theme::ground())),
                })
                .on_click(c.on_click)
                .child(c.label)
        }))
}

/// Shows which one is chosen in a list.
fn mark(selected: bool) -> Div {
    div()
        .flex_none()
        .size(px(16.))
        .rounded_full()
        .border_2()
        .border_color(if selected { theme::accent() } else { theme::quiet() })
        .flex()
        .items_center()
        .justify_center()
        .when(selected, |d| d.child(div().size(px(6.)).rounded_full().bg(theme::accent())))
}

/// One of many, in a list.
pub fn list_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let label = label.into();
    radio(id, label.clone(), selected)
        .flex()
        .items_center()
        .gap_3()
        .px_3()
        .py(px(7.))
        .rounded(theme::RADIUS)
        .map(|d| match selected {
            true => d.bg(theme::raised()),
            false => d.hover(|s| s.bg(theme::ground())),
        })
        .on_click(on_click)
        .child(mark(selected))
        .child(div().flex_1().min_w_0().child(label))
}

/// One of a few that need explaining.
pub fn option_row(
    id: impl Into<ElementId>,
    title: impl Into<SharedString>,
    detail: impl Into<SharedString>,
    selected: bool,
    on_click: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let title = title.into();
    let detail = detail.into();
    radio(id, title.clone(), selected)
        .aria_description(detail.clone())
        .flex()
        .gap_3()
        .p_3()
        .rounded(theme::RADIUS)
        .map(|d| match selected {
            true => d.bg(theme::raised()),
            false => d.hover(|s| s.bg(theme::faded(theme::raised(), 0.5))),
        })
        .on_click(on_click)
        .child(mark(selected).mt(px(3.)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(title))
                .child(help(detail)),
        )
}

pub fn switch(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    on: bool,
    on_click: impl Fn(bool, &mut Window, &mut App) + 'static,
) -> Stateful<Div> {
    let label = label.into();
    clickable(id, label.clone(), Role::Switch)
        .aria_toggled(toggled(on))
        .flex()
        .flex_none()
        .self_start()
        .items_center()
        .gap_3()
        // A larger target, without moving the switch out of line.
        .ml(px(-4.))
        .px_1()
        .py(px(3.))
        .rounded(theme::RADIUS)
        .on_click(move |_, window, cx| on_click(!on, window, cx))
        .child(
            div()
                .flex_none()
                .w(px(36.))
                .h(px(20.))
                .p(px(3.))
                .rounded_full()
                .flex()
                .bg(if on { theme::accent() } else { theme::deep() })
                .border_1()
                .border_color(if on { theme::accent() } else { theme::quiet() })
                .when(on, |d| d.justify_end())
                .child(div().size(px(12.)).rounded_full().bg(if on {
                    theme::on_accent()
                } else {
                    theme::text_muted()
                })),
        )
        .child(label)
}

/// A value changed in steps. `signs` are what is written on the two buttons.
pub fn stepper(
    id: &'static str,
    label: impl Into<SharedString>,
    signs: (&'static str, &'static str),
    value: impl Into<SharedString>,
    down: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
    up: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let (label, value) = (label.into(), value.into());
    let named = |sign| SharedString::from(format!("{label} {sign}"));
    let (fewer, more) = (named(signs.0), named(signs.1));
    div()
        .id(id)
        .role(Role::Group)
        .aria_label(label)
        .aria_value(value.clone())
        .flex()
        .flex_none()
        .items_center()
        .gap_2()
        .child(button((id, 0usize), signs.0, Look::Plain, down).aria_label(fewer))
        .child(div().min_w(px(96.)).text_center().child(value))
        .child(button((id, 1usize), signs.1, Look::Plain, up).aria_label(more))
}

pub const LESS_MORE: (&str, &str) = ("−", "+");
pub const BACK_FORTH: (&str, &str) = ("‹", "›");

pub fn page_title(text: impl Into<SharedString>) -> Div {
    div()
        .font(theme::display_font())
        .text_size(theme::PAGE_TITLE)
        .line_height(relative(1.15))
        .child(text.into())
}

pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .font(theme::display_font())
        .text_size(theme::TITLE)
        .line_height(relative(1.25))
        .child(text.into())
}

pub fn help(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme::NOTE)
        .line_height(relative(1.45))
        .text_color(theme::text_soft())
        .max_w(px(600.))
        .child(text.into())
}

/// A heading with what belongs to it.
pub fn section(title: impl Into<SharedString>) -> Div {
    div().flex().flex_col().gap_3().child(heading(title))
}

/// A name on the left, a value on the right.
pub fn fact(name: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    div()
        .flex()
        .justify_between()
        .gap_4()
        .py(px(5.))
        .border_b_1()
        .border_color(theme::line())
        .child(div().text_color(theme::text_muted()).child(name.into()))
        .child(div().font_weight(FontWeight::MEDIUM).child(value.into()))
}

/// A share of something, 0 to 1.
pub fn meter(name: impl Into<SharedString>, value: f32, ends: Option<(&str, &str)>) -> Div {
    let value = if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 };
    div()
        .flex()
        .flex_col()
        .gap(px(5.))
        .child(
            div()
                .flex()
                .justify_between()
                .text_size(theme::SMALL)
                .text_color(theme::text_muted())
                .child(name.into())
                .when_some(ends, |d, (low, high)| {
                    let word = if value < 0.5 { low } else { high };
                    d.child(SharedString::from(word.to_owned()))
                }),
        )
        .child(
            div()
                .h(px(8.))
                .rounded_full()
                .bg(theme::raised())
                .child(div().h_full().rounded_full().bg(theme::text()).w(relative(value))),
        )
}

/// A scrolling page.
pub fn page(
    id: &'static str,
    title: impl Into<SharedString>,
    content: Vec<AnyElement>,
) -> AnyElement {
    div()
        .id(id)
        .size_full()
        .overflow_y_scrollbar()
        .child(
            div()
                .flex()
                .flex_col()
                .gap_6()
                .p_6()
                .max_w(px(1040.))
                .child(page_title(title))
                .children(content),
        )
        .into_any_element()
}
