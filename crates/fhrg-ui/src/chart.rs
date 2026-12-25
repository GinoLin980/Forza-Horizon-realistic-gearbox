//! A small plotting canvas: lines, dots and labels over quiet axes.

use crate::theme;
use gpui::{
    App, Bounds, Font, IntoElement, PathBuilder, Pixels, Point, Rgba, SharedString, Styled,
    TextAlign, TextRun, Window, canvas, fill, point, px, quad, size,
};
use std::rc::Rc;

/// Where a value lands between 0 and 1.
#[derive(Clone)]
pub struct Axis {
    pub min: f32,
    pub max: f32,
    pub step: f32,
    pub unit: SharedString,
    /// Applied to the labels only.
    pub scale: f32,
}

impl Axis {
    /// From zero to `max`, with about `count` round steps. `scale` converts to
    /// the unit on display.
    pub fn new(max: f32, count: f32, scale: f32, unit: impl Into<SharedString>) -> Self {
        let max = if max.is_finite() && max > 0.0 { max } else { 1.0 };
        let rough = max * scale / count;
        let power = 10_f32.powf(rough.log10().floor());
        let step = [1.0, 2.0, 5.0, 10.0]
            .into_iter()
            .map(|m| m * power)
            .find(|s| *s >= rough)
            .unwrap_or(rough);
        Self { min: 0.0, max, step: step / scale, unit: unit.into(), scale }
    }

    fn at(&self, v: f32) -> f32 {
        (v - self.min) / (self.max - self.min)
    }

    fn ticks(&self) -> impl Iterator<Item = f32> + '_ {
        let n = ((self.max - self.min) / self.step + 1e-3).floor() as usize;
        (0..=n.min(20)).map(|i| self.min + self.step * i as f32)
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Anchor {
    Above,
    Right,
    Left,
}

enum Item {
    Line {
        points: Vec<(f32, f32)>,
        color: gpui::Hsla,
        width: f32,
        dashed: bool,
    },
    Dot {
        at: (f32, f32),
        radius: f32,
        color: Rgba,
    },
    Label {
        at: (f32, f32),
        text: SharedString,
        color: Rgba,
        anchor: Anchor,
    },
    /// A named limit over the full width.
    Limit {
        y: f32,
        name: SharedString,
    },
}

type Describe = Rc<dyn Fn(f32, f32) -> Vec<SharedString>>;

pub struct Plot {
    x: Axis,
    y: Axis,
    items: Vec<Item>,
    describe: Option<Describe>,
}

const LEFT: f32 = 52.0;
const RIGHT: f32 = 20.0;
/// Room for two rows of text above a limit at the very top.
const TOP: f32 = 34.0;
const BOTTOM: f32 = 28.0;

impl Plot {
    pub fn new(x: Axis, y: Axis) -> Self {
        Self { x, y, items: Vec::new(), describe: None }
    }

    pub fn line(&mut self, points: Vec<(f32, f32)>, color: impl Into<gpui::Hsla>, width: f32) {
        self.items.push(Item::Line { points, color: color.into(), width, dashed: false });
    }

    pub fn dashes(&mut self, points: Vec<(f32, f32)>, color: impl Into<gpui::Hsla>, width: f32) {
        self.items.push(Item::Line { points, color: color.into(), width, dashed: true });
    }

    pub fn dot(&mut self, at: (f32, f32), radius: f32, color: Rgba) {
        self.items.push(Item::Dot { at, radius, color });
    }

    pub fn label(
        &mut self,
        at: (f32, f32),
        text: impl Into<SharedString>,
        color: Rgba,
        anchor: Anchor,
    ) {
        self.items.push(Item::Label { at, text: text.into(), color, anchor });
    }

    pub fn limit(&mut self, y: f32, name: impl Into<SharedString>) {
        self.items.push(Item::Limit { y, name: name.into() });
    }

    /// Text for the pointer, given the values under it.
    pub fn describe(&mut self, f: impl Fn(f32, f32) -> Vec<SharedString> + 'static) {
        self.describe = Some(Rc::new(f));
    }

    /// The view has to notify itself when the mouse moves over the chart.
    pub fn render(self) -> impl IntoElement {
        canvas(|_, _, _| {}, move |bounds, _, window, cx| self.paint(bounds, window, cx))
            .size_full()
    }

    fn paint(&self, outer: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let area = Bounds {
            origin: outer.origin + point(px(LEFT), px(TOP)),
            size: size(
                (outer.size.width - px(LEFT + RIGHT)).max(px(1.)),
                (outer.size.height - px(TOP + BOTTOM)).max(px(1.)),
            ),
        };
        let place = |(x, y): (f32, f32)| {
            let (x, y) = (self.x.at(x).clamp(-0.02, 1.02), self.y.at(y).clamp(-0.02, 1.04));
            point(area.left() + area.size.width * x, area.bottom() - area.size.height * y)
        };

        for y in self.y.ticks() {
            let p = place((self.x.min, y));
            window.paint_quad(fill(
                Bounds { origin: point(area.left(), p.y), size: size(area.size.width, px(1.)) },
                theme::line(),
            ));
            let text = number(y * self.y.scale);
            write(window, cx, text, p - point(px(8.), px(0.)), theme::text_muted(), Anchor::Left);
        }
        for x in self.x.ticks() {
            let p = place((x, self.y.min)) + point(px(0.), px(20.));
            write(window, cx, number(x * self.x.scale), p, theme::text_muted(), Anchor::Above);
        }
        let corner = outer.origin + point(px(LEFT - 8.), px(9.));
        write(window, cx, self.y.unit.clone(), corner, theme::text_muted(), Anchor::Left);
        // The last tick may sit in the corner, so the unit goes above the axis.
        let corner = area.bottom_right() - point(px(0.), px(10.));
        write(window, cx, self.x.unit.clone(), corner, theme::text_muted(), Anchor::Left);

        for item in &self.items {
            match item {
                Item::Line { points, color, width, dashed } => {
                    let points: Vec<_> = points.iter().copied().map(place).collect();
                    stroke(window, &points, *color, *width, *dashed);
                }
                Item::Dot { at, radius, color } => {
                    // The ring keeps it apart from the lines it sits on.
                    disc(window, place(*at), radius + 2.0, theme::deep());
                    disc(window, place(*at), *radius, *color);
                }
                Item::Label { at, text, color, anchor } => {
                    let gap = match anchor {
                        Anchor::Above => point(px(0.), px(-4.)),
                        Anchor::Right => point(px(8.), px(0.)),
                        Anchor::Left => point(px(-8.), px(0.)),
                    };
                    write(window, cx, text.clone(), place(*at) + gap, *color, *anchor);
                }
                Item::Limit { y, name } => {
                    let (a, b) = (place((self.x.min, *y)), place((self.x.max, *y)));
                    stroke(window, &[a, b], theme::alarm().into(), 1.5, true);
                    // Above the numbers of the gears, which sit on the line.
                    let at = a + point(px(6.), px(-19.));
                    let width = shape(window, name.clone(), theme::alarm()).width();
                    write(
                        window,
                        cx,
                        name.clone(),
                        at + point(width / 2., px(0.)),
                        theme::alarm(),
                        Anchor::Above,
                    );
                }
            }
        }
        self.paint_pointer(area, window, cx);
    }

    fn paint_pointer(&self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let mouse = window.mouse_position();
        let Some(describe) = self.describe.as_ref().filter(|_| area.contains(&mouse)) else {
            return;
        };
        let share = |v: Pixels, of: Pixels| f32::from(v) / f32::from(of);
        let x = share(mouse.x - area.left(), area.size.width);
        let y = share(area.bottom() - mouse.y, area.size.height);
        let lines = describe(
            self.x.min + x * (self.x.max - self.x.min),
            self.y.min + y * (self.y.max - self.y.min),
        );
        if lines.is_empty() {
            return;
        }
        window.paint_quad(fill(
            Bounds { origin: point(mouse.x, area.top()), size: size(px(1.), area.size.height) },
            theme::quiet(),
        ));
        let row = px(19.);
        let width = lines
            .iter()
            .map(|l| shape(window, l.clone(), theme::text()).width())
            .fold(px(0.), Pixels::max);
        let box_size = size(width + px(20.), row * lines.len() as f32 + px(12.));
        let right = mouse.x + px(12.) + box_size.width < area.right();
        let left = if right { mouse.x + px(12.) } else { mouse.x - px(12.) - box_size.width };
        let top =
            (mouse.y - box_size.height / 2.).min(area.bottom() - box_size.height).max(area.top());
        let frame = Bounds { origin: point(left, top), size: box_size };
        window.paint_quad(quad(
            frame,
            theme::RADIUS,
            theme::raised(),
            px(1.),
            theme::quiet(),
            gpui::BorderStyle::Solid,
        ));
        for (i, l) in lines.into_iter().enumerate() {
            let at = frame.origin + point(px(10.), px(6.) + row * (i as f32 + 0.5));
            write(window, cx, l, at, theme::text(), Anchor::Right);
        }
    }
}

/// The engine speed as a strip: ticks above, the gear changes ahead below.
pub struct RevStrip {
    pub max: f32,
    pub limit: f32,
    pub now: Option<f32>,
    /// Engine speed at which the gear is left, and what to write there.
    pub down: Option<(f32, SharedString)>,
    pub up: Option<(f32, SharedString)>,
}

impl RevStrip {
    pub const HEIGHT: f32 = 68.0;
    /// Its top and its height.
    const TRACK: (f32, f32) = (22.0, 18.0);

    pub fn render(self) -> impl IntoElement {
        canvas(|_, _, _| {}, move |bounds, _, window, cx| self.paint(bounds, window, cx))
            .w_full()
            .h(px(Self::HEIGHT))
    }

    fn paint(&self, area: Bounds<Pixels>, window: &mut Window, cx: &mut App) {
        let axis = Axis::new(self.max, 9.0, 1.0, "");
        let at = |rpm: f32| area.left() + area.size.width * axis.at(rpm).clamp(0.0, 1.0);
        let (top, height) = (area.top() + px(Self::TRACK.0), px(Self::TRACK.1));
        let bar = |from: f32, to: f32| Bounds {
            origin: point(at(from), top),
            size: size(at(to) - at(from), height),
        };
        window.paint_quad(fill(bar(0.0, axis.max), theme::deep()));
        window.paint_quad(fill(bar(self.limit, axis.max), theme::faded(theme::alarm(), 0.55)));
        if let Some(now) = self.now {
            let color = if now < self.limit { theme::quiet() } else { theme::alarm() };
            window.paint_quad(fill(bar(0.0, now), color));
        }
        for rpm in axis.ticks() {
            for (i, part) in [0.0, 0.5].into_iter().enumerate() {
                let rpm = rpm + part * axis.step;
                let long = px(if i == 0 { 5. } else { 3. });
                if rpm <= axis.max {
                    let origin = point(at(rpm) - px(0.5), top - long);
                    let tick = Bounds { origin, size: size(px(1.), long) };
                    window.paint_quad(fill(tick, theme::quiet()));
                }
            }
            let p = point(at(rpm), top - px(4.));
            write(window, cx, number(rpm), p, theme::text_muted(), Anchor::Above);
        }

        // The names point away from each other, so that they never meet.
        for (mark, anchor) in [(&self.down, Anchor::Left), (&self.up, Anchor::Right)] {
            let Some((rpm, name)) = mark else { continue };
            let x = at(*rpm);
            let mut path = PathBuilder::fill();
            path.move_to(point(x, top + height));
            path.line_to(point(x - px(6.), top + height + px(9.)));
            path.line_to(point(x + px(6.), top + height + px(9.)));
            path.close();
            if let Ok(path) = path.build() {
                window.paint_path(path, theme::text());
            }
            let text = shape(window, name.clone(), theme::text()).width();
            let y = top + height + px(14.);
            let (x, anchor) = match anchor {
                Anchor::Right if x + px(10.) + text > area.right() => (x - px(10.), Anchor::Left),
                Anchor::Left if x - px(10.) - text < area.left() => (x + px(10.), Anchor::Right),
                Anchor::Left => (x - px(10.), anchor),
                _ => (x + px(10.), anchor),
            };
            write(window, cx, name.clone(), point(x, y), theme::text(), anchor);
        }
        if let Some(now) = self.now {
            let origin = point(at(now) - px(2.), top - px(3.));
            let needle = Bounds { origin, size: size(px(4.), height + px(6.)) };
            window.paint_quad(fill(needle, theme::accent()).corner_radii(px(2.)));
        }
    }
}

/// Groups thousands the way both languages do.
pub fn number(v: f32) -> SharedString {
    let n = v.round() as i64;
    let digits = n.abs().to_string();
    let mut out = String::from(if n < 0 { "−" } else { "" });
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out.into()
}

fn stroke(
    window: &mut Window,
    points: &[Point<Pixels>],
    color: gpui::Hsla,
    width: f32,
    dashed: bool,
) {
    let [first, rest @ ..] = points else { return };
    if rest.is_empty() {
        return;
    }
    let mut path = PathBuilder::stroke(px(width));
    if dashed {
        path = path.dash_array(&[px(6.), px(4.)]);
    }
    path.move_to(*first);
    for p in rest {
        path.line_to(*p);
    }
    if let Ok(path) = path.build() {
        window.paint_path(path, color);
    }
}

fn disc(window: &mut Window, center: Point<Pixels>, radius: f32, color: Rgba) {
    let bounds = Bounds::centered_at(center, size(px(radius * 2.), px(radius * 2.)));
    window.paint_quad(fill(bounds, color).corner_radii(px(radius)));
}

fn shape(window: &Window, text: SharedString, color: Rgba) -> gpui::ShapedLine {
    let font: Font = theme::body_font();
    let run = TextRun {
        len: text.len(),
        font,
        color: color.into(),
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    window.text_system().shape_line(text, theme::SMALL, &[run], None)
}

fn write(
    window: &mut Window,
    cx: &mut App,
    text: SharedString,
    at: Point<Pixels>,
    color: Rgba,
    anchor: Anchor,
) {
    let line = shape(window, text, color);
    let height = px(18.);
    let offset = match anchor {
        Anchor::Above => point(-line.width() / 2., -height),
        Anchor::Right => point(px(0.), -height / 2.),
        Anchor::Left => point(-line.width(), -height / 2.),
    };
    let _ = line.paint(at + offset, height, TextAlign::Left, None, window, cx);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn axes_have_round_steps() {
        for (max, scale, step) in
            [(8000.0, 1.0, 2000.0), (83.3, 3.6, 100.0), (450_000.0, 0.001, 100.0)]
        {
            let axis = Axis::new(max, 5.0, scale, "");
            assert!((axis.step * scale - step).abs() < 0.1, "{}", axis.step * scale);
            assert!((3..=6).contains(&axis.ticks().count()));
        }
        assert_eq!(Axis::new(f32::NAN, 5.0, 1.0, "").max, 1.0);
    }

    #[test]
    fn thousands_are_grouped() {
        assert_eq!(number(1234567.0), "1,234,567");
        assert_eq!(number(999.6), "1,000");
        assert_eq!(number(-12.0), "−12");
    }
}
