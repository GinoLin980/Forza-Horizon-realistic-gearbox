//! Colours, type and spacing. Nothing else in this crate names a colour.
//!
//! British racing green, cream lettering and signal yellow: the paintwork, dial
//! and marker colours of the cars this program is about. Yellow always means
//! "where you are now", red always means the limiter or an error.

use gpui::{App, Font, FontFallbacks, FontWeight, Hsla, Pixels, Rgba, SharedString, px, rgb};
use gpui_component::{Theme, ThemeMode};
use std::borrow::Cow;

/// The window.
pub fn ground() -> Rgba {
    rgb(0x0e2e25)
}
/// Navigation and wells for charts, a step darker.
pub fn deep() -> Rgba {
    rgb(0x0a231c)
}
/// Controls, a step lighter.
pub fn raised() -> Rgba {
    rgb(0x1d4a3d)
}
pub fn raised_hover() -> Rgba {
    rgb(0x255a4b)
}
/// Hairlines and gridlines.
pub fn line() -> Rgba {
    rgb(0x214d40)
}
/// Lines that are data, but not the point: gears, tracks.
pub fn quiet() -> Rgba {
    rgb(0x5d8c7a)
}
pub fn text() -> Rgba {
    rgb(0xf3e9cf)
}
pub fn text_muted() -> Rgba {
    rgb(0xa9bba8)
}
pub fn accent() -> Rgba {
    rgb(0xf5c518)
}
/// Text on the accent colour.
pub fn on_accent() -> Rgba {
    rgb(0x0a231c)
}
pub fn alarm() -> Rgba {
    rgb(0xff7a5c)
}
pub fn good() -> Rgba {
    rgb(0x7fd1a0)
}

pub fn faded(color: Rgba, alpha: f32) -> Hsla {
    Hsla::from(Rgba { a: color.a * alpha, ..color })
}

// Type sizes
pub const SMALL: Pixels = px(13.);
pub const BODY: Pixels = px(15.);
pub const TITLE: Pixels = px(18.);
pub const PAGE_TITLE: Pixels = px(28.);
pub const FIGURE: Pixels = px(44.);
pub const GEAR: Pixels = px(190.);

pub const RADIUS: Pixels = px(5.);

pub fn body_font() -> Font {
    with_fallbacks("Barlow", FontWeight::NORMAL)
}

/// Condensed, for headings and figures.
pub fn display_font() -> Font {
    with_fallbacks("Barlow Condensed", FontWeight::SEMIBOLD)
}

fn with_fallbacks(family: &'static str, weight: FontWeight) -> Font {
    let mut font = gpui::font(family);
    font.weight = weight;
    // Barlow has no Chinese characters. Missing names are skipped.
    let chinese =
        ["Microsoft JhengHei UI", "Microsoft JhengHei", "PingFang TC", "Noto Sans CJK TC"];
    font.fallbacks = Some(FontFallbacks::from_fonts(chinese.map(String::from).to_vec()));
    font
}

pub fn init(cx: &mut App) -> anyhow::Result<()> {
    cx.text_system().add_fonts(vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Barlow-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Barlow-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Barlow-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/BarlowCondensed-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/BarlowCondensed-SemiBold.ttf")),
    ])?;
    gpui_component::init(cx);
    Theme::change(ThemeMode::Dark, None, cx);
    Theme::update(cx, |t| {
        let c = &mut t.colors;
        c.background = ground().into();
        c.foreground = text().into();
        c.muted_foreground = text_muted().into();
        c.border = line().into();
        c.input = quiet().into();
        c.caret = accent().into();
        c.selection = faded(accent(), 0.35);
        c.ring = accent().into();
        c.primary = accent().into();
        c.primary_foreground = on_accent().into();
        c.slider_bar = accent().into();
        c.slider_thumb = text().into();
        c.popover = raised().into();
        c.popover_foreground = text().into();
        c.scrollbar_thumb = faded(quiet(), 0.6);
        c.scrollbar_thumb_hover = quiet().into();
        t.font_family = SharedString::from("Barlow");
        t.mono_font_family = SharedString::from("Barlow");
        t.font_size = BODY;
        t.radius = RADIUS;
    });
    Ok(())
}
