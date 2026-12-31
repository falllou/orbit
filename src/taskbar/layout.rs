//! Where the bar and its parts go. Lengths are in units of `Canvas`, places on the desktop in
//! pixels.

use crate::logic::Rect;
use crate::widgets::Size;

/// Left, top, right, bottom, in pixels of the desktop.
pub type Area = [i32; 4];
type Point = (f32, f32);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Edge {
    #[default]
    Bottom,
    Left,
    Right,
}

impl Edge {
    pub const ALL: [(Edge, &str); 3] = [
        (Edge::Bottom, "bottom"),
        (Edge::Left, "left"),
        (Edge::Right, "right"),
    ];
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Style {
    /// Grows out of the edge of the screen.
    #[default]
    Notch,
    /// A pill that floats a little away from the edge.
    Island,
}

impl Style {
    pub const ALL: [(Style, &str); 2] = [(Style::Notch, "notch"), (Style::Island, "island")];
}

/// Where the bar is, and what it looks like there.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Side {
    pub edge: Edge,
    pub style: Style,
}

impl Side {
    /// From the edge of the screen to the bar.
    fn lift(self) -> f32 {
        [0.0, 8.0][(self.style == Style::Island) as usize]
    }
}

/// The bar, from the side of the edge to the other one.
pub const THICK: f32 = 46.0;
/// Above the bar, for what sticks out of it.
pub const HEAD: f32 = 22.0;
/// What still feels the pointer of a bar that hid itself. Nobody sees it.
pub const STRIP: f32 = 2.0;
/// Between the bar and what opens from it.
pub const GAP: f32 = 14.0;
/// An app, and how small it gets before some no longer fit.
const APP: f32 = 44.0;
const APP_MIN: f32 = 32.0;
const PAD: f32 = 10.0;
/// The round corners of the notch, and the hollow ones that join it to the edge.
const ROUND: f32 = 15.0;
const FLARE: f32 = 9.0;
/// One of the pictures of `Part::Quick`.
pub const LEVEL: f32 = 26.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Start,
    App(usize),
    /// The apps for which there is no room.
    More,
    /// Between the apps and what is after them, or before them when `true`.
    Line(bool),
    Music,
    Widget(usize),
    /// Shows the notification area of Windows.
    Tray,
    Language,
    Quick,
    Clock,
    Bell,
    /// The corner that shows the desktop.
    Desktop,
}

#[derive(Clone, Default)]
pub struct Want {
    pub apps: usize,
    pub music: bool,
    /// The size of each one, and how long it is when large.
    pub widgets: Vec<(Size, f32)>,
    /// How many of them, the first ones, come before the apps.
    pub left: usize,
    pub language: bool,
    pub tray: bool,
    /// Whether this PC has one, which the quick settings show.
    pub battery: bool,
    /// Only the apps and the clock.
    pub minimal: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Bar {
    pub back: Rect,
    pub parts: Vec<(Part, Rect)>,
    /// Apps that have their own place. The others are behind `Part::More`.
    pub shown: usize,
    /// Of the widgets: smaller than wanted where the room is short.
    pub sizes: Vec<Size>,
}

impl Bar {
    pub fn at(&self, x: f32, y: f32) -> Option<(Part, Rect)> {
        self.parts.iter().find(|p| p.1.contains(x, y)).copied()
    }

    pub fn place(&self, part: Part) -> Option<Rect> {
        self.parts.iter().find(|p| p.0 == part).map(|p| p.1)
    }

    /// How many of these parts have their middle before the pointer.
    fn passed(&self, edge: Edge, (x, y): Point, which: impl Fn(Part) -> bool) -> usize {
        let before = |r: &Rect| match edge {
            Edge::Bottom => r.x + r.w / 2.0 < x,
            _ => r.y + r.h / 2.0 < y,
        };
        let all = self.parts.iter();
        all.filter(|p| which(p.0) && before(&p.1)).count()
    }

    /// Where an app that is dropped there would be inserted.
    pub fn slot(&self, edge: Edge, x: f32, y: f32) -> usize {
        self.passed(edge, (x, y), |p| matches!(p, Part::App(_)))
    }

    /// The place among its own of an app or a widget held there, and how many widgets are then
    /// before the apps, `left` of them being there without it.
    pub fn aim(&self, edge: Edge, held: Part, at: Point, left: usize) -> (usize, usize) {
        let Part::Widget(n) = held else {
            let app = |p| matches!(p, Part::App(_)) && p != held;
            return (self.passed(edge, at, app), left);
        };
        let count = self.passed(edge, at, |p| matches!(p, Part::Widget(_)) && p != held);
        let others = left - (n < left) as usize;
        // The middle of the apps, with the menu.
        let app = |p: &&(Part, Rect)| matches!(p.0, Part::Start | Part::App(_) | Part::More);
        let last = self.parts.iter().rfind(app).map(|p| p.1);
        let ends = self.place(Part::Start).zip(last);
        let before = ends.is_some_and(|(a, b)| match edge {
            Edge::Bottom => at.0 < (a.x + b.x + b.w) / 2.0,
            _ => at.1 < (a.y + b.y + b.h) / 2.0,
        });
        if before {
            (count.min(others), others + 1)
        } else {
            (count.max(others), others)
        }
    }

    /// Gives each part another name, or takes it away. The places stay.
    pub fn rename(&mut self, name: impl Fn(Part) -> Option<Part>) {
        let sizes = self.sizes.clone();
        for (i, size) in sizes.into_iter().enumerate() {
            if let Some(Part::Widget(n)) = name(Part::Widget(i))
                && let Some(to) = self.sizes.get_mut(n)
            {
                *to = size;
            }
        }
        self.parts.retain_mut(|p| match name(p.0) {
            Some(part) => {
                p.0 = part;
                true
            }
            None => false,
        });
    }
}

/// The parts of a bar along an edge that is `length` long, from the corner of its window. It is as
/// long as they need, in the middle.
pub fn bar(side: Side, length: f32, want: Want) -> Bar {
    let edge = side.edge;
    let flat = edge == Edge::Bottom;
    let levels = if want.battery { 3.0 } else { 2.0 };
    let large: Vec<f32> = want.widgets.iter().map(|w| w.1).collect();
    let mut sizes: Vec<Size> = want.widgets.iter().map(|w| w.0).collect();
    let size = |part: Part, sizes: &[Size]| match part {
        Part::Start | Part::App(_) | Part::More => APP,
        Part::Line(_) => 17.0,
        Part::Music => [46.0, 164.0][flat as usize],
        Part::Widget(i) => match sizes[i] {
            Size::Small => [36.0, 84.0][flat as usize],
            Size::Medium => [36.0, 130.0][flat as usize],
            Size::Large => large[i],
        },
        Part::Tray => [28.0, 34.0][flat as usize],
        Part::Language => [38.0, 46.0][flat as usize],
        Part::Quick => levels * LEVEL + [8.0, 26.0][flat as usize],
        Part::Clock => [44.0, 74.0][flat as usize],
        Part::Bell => [34.0, 44.0][flat as usize],
        Part::Desktop => 22.0,
    };
    let mut before: Vec<Part> = Vec::new();
    let mut after: Vec<Part> = vec![Part::Line(false)];
    let mut end = PAD;
    if want.minimal {
        after.push(Part::Clock);
    } else {
        after.extend(want.music.then_some(Part::Music));
        let left = want.left.min(sizes.len());
        before.extend((0..left).map(Part::Widget));
        before.extend((left > 0).then_some(Part::Line(true)));
        after.extend((left..sizes.len()).map(Part::Widget));
        after.extend(want.tray.then_some(Part::Tray));
        after.extend(want.language.then_some(Part::Language));
        after.extend([Part::Quick, Part::Clock, Part::Bell, Part::Desktop]);
        // The corner of the desktop goes to the very end.
        end = 0.0;
    }
    let most = length - 2.0 * FLARE;
    let fixed = |before: &[Part], after: &[Part], sizes: &[Size]| {
        let all = before.iter().chain(after);
        PAD + APP + all.map(|p| size(*p, sizes)).sum::<f32>() + end
    };
    // Widgets get smaller, the largest ones first, before apps lose their place.
    let wished = (want.apps.min(12) as f32 * APP_MIN).max(3.0 * APP);
    while fixed(&before, &after, &sizes) + wished > most {
        let last = |size| sizes.iter().rposition(|s| *s == size);
        if let Some(i) = last(Size::Large) {
            sizes[i] = Size::Medium;
        } else if let Some(i) = last(Size::Medium) {
            sizes[i] = Size::Small;
        } else {
            break;
        }
    }
    // A screen too short for all of them keeps the apps rather than the widgets and the music.
    while fixed(&before, &after, &sizes) + 3.0 * APP > most {
        let extra = |p: &Part| matches!(p, Part::Widget(_) | Part::Music);
        if let Some(last) = after.iter().rposition(extra) {
            after.remove(last);
        } else if before.len() > 2 {
            before.remove(before.len() - 2);
        } else if !before.is_empty() {
            // The last one goes with its line.
            before.clear();
        } else {
            break;
        }
    }
    let room = (most - fixed(&before, &after, &sizes)).max(0.0);
    let cell = (room / want.apps.max(1) as f32).clamp(APP_MIN, APP);
    let mut shown = want.apps;
    if cell * want.apps as f32 > room + 0.01 {
        shown = ((room - APP) / cell).max(0.0) as usize;
    }
    let more = shown < want.apps;
    let whole = fixed(&before, &after, &sizes) + cell * shown as f32 + if more { APP } else { 0.0 };
    let from = (length - whole).max(0.0) / 2.0;

    // From one part to the next along the edge, then across it.
    let across = |at: f32, long: f32| match edge {
        Edge::Bottom => Rect {
            x: at,
            y: HEAD,
            w: long,
            h: THICK,
        },
        Edge::Left | Edge::Right => Rect {
            x: if edge == Edge::Left {
                side.lift()
            } else {
                HEAD
            },
            y: at,
            w: THICK,
            h: long,
        },
    };
    let mut all = before;
    all.push(Part::Start);
    all.extend((0..shown).map(Part::App));
    all.extend(more.then_some(Part::More));
    all.extend(after);
    let mut at = from + PAD;
    let parts = all.into_iter().map(|part| {
        let app = matches!(part, Part::App(_));
        let long = if app { cell } else { size(part, &sizes) };
        at += long;
        (part, across(at - long, long))
    });
    Bar {
        parts: parts.collect(),
        back: across(from, whole),
        shown,
        sizes: sizes.clone(),
    }
}

/// The bar on its way from `a` to `b`, `t` going from 0 to 1. A new part unfolds between its
/// neighbours.
pub fn between(edge: Edge, a: &Bar, b: &Bar, t: f32) -> Bar {
    let mix = |a: f32, b: f32| a + (b - a) * t;
    let blend = |a: Rect, b: Rect| Rect {
        x: mix(a.x, b.x),
        y: mix(a.y, b.y),
        w: mix(a.w, b.w),
        h: mix(a.h, b.h),
    };
    let mut last: Option<Rect> = None;
    let parts = b.parts.iter().map(|(part, to)| {
        let r = match (a.place(*part), last) {
            (Some(from), _) => blend(from, *to),
            (None, Some(l)) if edge == Edge::Bottom => Rect {
                x: l.x + l.w,
                w: to.w * t,
                ..*to
            },
            (None, Some(l)) => Rect {
                y: l.y + l.h,
                h: to.h * t,
                ..*to
            },
            (None, None) => *to,
        };
        last = Some(r);
        (*part, r)
    });
    Bar {
        parts: parts.collect(),
        back: blend(a.back, b.back),
        shown: b.shown,
        sizes: b.sizes.clone(),
    }
}

/// What pushes the line of the bar out: where along the edge, and how high.
pub type Bump = (f32, f32);

/// The line around the bar: where it starts, then curves, each with its two control points and its
/// end. A notch goes from the edge of the screen back to it, an island goes all around.
pub fn outline(side: Side, back: Rect, bump: Bump) -> (Point, Vec<[Point; 3]>) {
    // A quarter of a circle, as a curve.
    const K: f32 = 0.5523;
    let edge = side.edge;
    let (from, to) = match edge {
        Edge::Bottom => (back.x, back.x + back.w),
        _ => (back.y, back.y + back.h),
    };
    // In the middle of the pixels, for a sharp line. Along the edge, then away from it.
    let (from, to, top) = (from + 0.5, to - 0.5, THICK - 0.5);
    let at = |along: f32, away: f32| match edge {
        Edge::Bottom => (along, back.y + back.h - away),
        Edge::Left => (back.x + away, along),
        Edge::Right => (back.x + back.w - away, along),
    };
    let curve = |a: Point, b: Point, end: Point| [at(a.0, a.1), at(b.0, b.1), at(end.0, end.1)];
    let line = |a: Point, b: Point| curve(a, b, b);
    let island = side.style == Style::Island;
    let round = if island { (top - 0.5) / 2.0 } else { ROUND };
    let (f, r) = (FLARE * K, round * K);
    let (first, last) = (from + round, to - round);
    let mut curves = Vec::with_capacity(12);
    let start = if island {
        curves.push(curve(
            (first - r, 0.5),
            (from, 0.5 + round - r),
            (from, 0.5 + round),
        ));
        (first, 0.5)
    } else {
        curves.push(curve(
            (from - FLARE + f, 0.0),
            (from, FLARE - f),
            (from, FLARE),
        ));
        curves.push(line((from, FLARE), (from, top - round)));
        (from - FLARE, 0.0)
    };
    curves.push(curve(
        (from, top - round + r),
        (first - r, top),
        (first, top),
    ));
    curves.extend(
        swollen(first, last, top, bump)
            .iter()
            .map(|c| curve(c[0], c[1], c[2])),
    );
    curves.push(curve(
        (last + r, top),
        (to, top - round + r),
        (to, top - round),
    ));
    if island {
        curves.push(curve((to, 0.5 + round - r), (last + r, 0.5), (last, 0.5)));
        curves.push(line((last, 0.5), (first, 0.5)));
    } else {
        curves.push(line((to, top - round), (to, FLARE)));
        curves.push(curve(
            (to, FLARE - f),
            (to + FLARE - f, 0.0),
            (to + FLARE, 0.0),
        ));
    }
    (at(start.0, start.1), curves)
}

/// From `a` to `b` at the height `top`, over a soft bump. Near an end it is lower and steeper.
fn swollen(a: f32, b: f32, top: f32, (peak, high): Bump) -> Vec<[Point; 3]> {
    const HALF: f32 = 74.0;
    let (left, right) = ((peak - a).min(HALF), (b - peak).min(HALF));
    let high = high * (left.min(right) / HALF).max(0.0).sqrt();
    let line = |to: f32| [(to, top); 3];
    if high.abs() < 0.2 {
        return vec![line(b)];
    }
    let (up, down) = (peak - left, peak + right);
    vec![
        line(up),
        [
            (up + left / 2.0, top),
            (peak - left / 2.0, top + high),
            (peak, top + high),
        ],
        [
            (peak + right / 2.0, top + high),
            (down - right / 2.0, top),
            (down, top),
        ],
        line(b),
    ]
}

fn px(units: f32, scale: f32) -> i32 {
    (units * scale).round() as i32
}

/// The window of the bar: its corner in pixels, its size in units.
pub fn window(side: Side, screen: Area, scale: f32) -> (i32, i32, f32, f32) {
    let [left, top, right, bottom] = screen;
    let deep = THICK + HEAD + side.lift();
    let thick = px(deep, scale);
    let (w, h) = ((right - left) as f32 / scale, (bottom - top) as f32 / scale);
    match side.edge {
        Edge::Bottom => (left, bottom - thick, w, deep),
        Edge::Left => (left, top, deep, h),
        Edge::Right => (right - thick, top, deep, h),
    }
}

/// How far the bar is drawn from its place, `out` going from 0 to 1, when it is off the screen.
/// Its window does not move: it would show on the next screen.
pub fn slide(side: Side, out: f32) -> (f32, f32) {
    let away = out.clamp(0.0, 1.0) * (THICK + side.lift());
    match side.edge {
        Edge::Bottom => (0.0, away),
        Edge::Left => (-away, 0.0),
        Edge::Right => (away, 0.0),
    }
}

/// The part of the screen that windows leave to the bar.
pub fn reserved(side: Side, screen: Area, scale: f32) -> Area {
    let [left, top, right, bottom] = screen;
    let thick = px(THICK + side.lift(), scale);
    match side.edge {
        Edge::Bottom => [left, bottom - thick, right, bottom],
        Edge::Left => [left, top, left + thick, bottom],
        Edge::Right => [right - thick, top, right, bottom],
    }
}

/// The corner of a window of `w` by `h` units that opens from the bar, its middle at `at` pixels
/// along the edge when the screen allows it.
pub fn flyout(side: Side, screen: Area, scale: f32, at: i32, w: f32, h: f32) -> (i32, i32) {
    let [left, top, right, bottom] = screen;
    let (w, h) = (px(w, scale), px(h, scale));
    let (gap, from) = (px(8.0, scale), px(THICK + side.lift() + GAP, scale));
    let keep = |v: i32, low: i32, high: i32| v.min(high - gap).max(low + gap);
    match side.edge {
        Edge::Bottom => (keep(at - w / 2, left, right - w), bottom - from - h),
        Edge::Left => (left + from, keep(at - h / 2, top, bottom - h)),
        Edge::Right => (right - from - w, keep(at - h / 2, top, bottom - h)),
    }
}

/// What opened from the bar, with the gap between them.
pub fn reach(edge: Edge, [left, top, right, bottom]: Area, scale: f32) -> Area {
    // One more pixel: the places of both are rounded.
    let gap = px(GAP, scale) + 1;
    match edge {
        Edge::Bottom => [left, top, right, bottom + gap],
        Edge::Left => [left - gap, top, right, bottom],
        Edge::Right => [left, top, right + gap, bottom],
    }
}

/// Does the pointer go from the bar to what opened from it, rather than along the bar?
pub fn leads_away(edge: Edge, from: Point, to: Point) -> bool {
    let (x, y) = (to.0 - from.0, to.1 - from.1);
    let (away, along) = match edge {
        Edge::Bottom => (-y, x),
        Edge::Left => (x, y),
        Edge::Right => (-x, y),
    };
    away > 0.0 && away * 4.0 >= along.abs()
}

/// The part of the edge of the screen that brings a hidden bar back: as long as the bar, not more.
pub fn strip(side: Side, back: Rect) -> Rect {
    let thin = match side.edge {
        Edge::Bottom => Rect {
            y: back.y + back.h + side.lift() - STRIP,
            ..back
        },
        Edge::Left => Rect { x: 0.0, ..back },
        Edge::Right => Rect {
            x: back.x + back.w + side.lift() - STRIP,
            ..back
        },
    };
    match side.edge {
        Edge::Bottom => Rect { h: STRIP, ..thin },
        _ => Rect { w: STRIP, ..thin },
    }
}

/// How much larger an icon is drawn, its middle at `distance` from the pointer. Its neighbours stay
/// where they are, as it still fits in its place.
pub fn grow(distance: f32) -> f32 {
    let near = (1.0 - distance.abs() / 80.0).max(0.0);
    1.0 + GROWTH * near * near * (3.0 - 2.0 * near)
}

const GROWTH: f32 = 0.35;

/// The side of an icon in a place that long, before it grows.
pub fn icon(cell: f32) -> f32 {
    (cell - 10.0).min(26.0)
}

/// Sizes of the previews of windows of these sizes, all of the same height.
pub fn previews(sizes: &[(i32, i32)], width: f32) -> Vec<(f32, f32)> {
    const H: f32 = 130.0;
    let mut all: Vec<(f32, f32)> = sizes
        .iter()
        .map(|(w, h)| {
            let ratio = (*w).max(1) as f32 / (*h).max(1) as f32;
            (H * ratio.clamp(0.6, 1.9), H)
        })
        .collect();
    let sum: f32 = all.iter().map(|p| p.0).sum();
    if sum > width {
        let less = width / sum;
        all.iter_mut()
            .for_each(|p| *p = (p.0 * less, (p.1 * less).max(40.0)));
    }
    all
}

/// Does a window fill the whole screen, as a game or a video does? A maximized one does not, even
/// when nothing keeps it from the edges.
pub fn full_screen(window: Area, screen: Area, caption: bool, maximized: bool) -> bool {
    let covers = window[0] <= screen[0]
        && window[1] <= screen[1]
        && window[2] >= screen[2]
        && window[3] >= screen[3];
    covers && !(caption && maximized)
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = [-1920, 100, 0, 1180];
    const SCALES: [f32; 5] = [1.0, 1.25, 1.5, 1.75, 2.25];

    fn wants() -> impl Iterator<Item = Want> {
        [0, 1, 7, 25, 90].into_iter().flat_map(|apps| {
            [0, 1, 3].into_iter().flat_map(move |widgets| {
                [false, true].into_iter().map(move |on| Want {
                    apps,
                    music: widgets > 0,
                    battery: widgets == 1,
                    widgets: [
                        (Size::Large, 320.0),
                        (Size::Small, 240.0),
                        (Size::Medium, 0.0),
                    ][..widgets]
                        .to_vec(),
                    left: apps % 3,
                    language: !on,
                    tray: true,
                    minimal: on,
                })
            })
        })
    }

    fn sides() -> impl Iterator<Item = Side> {
        let all = Edge::ALL.into_iter();
        all.flat_map(|(edge, _)| Style::ALL.map(|(style, _)| Side { edge, style }))
    }

    #[test]
    fn parts_never_overlap_and_stay_in_the_bar() {
        for side in sides() {
            let edge = side.edge;
            for scale in SCALES {
                let (_, _, w, h) = window(side, SCREEN, scale);
                let length = if edge == Edge::Bottom { w } else { h };
                for want in wants() {
                    let bar = bar(side, length, want.clone());
                    let what = format!("{edge:?} {scale} {} {}", want.apps, want.widgets.len());
                    let along = |r: &Rect| match edge {
                        Edge::Bottom => (r.x, r.x + r.w),
                        _ => (r.y, r.y + r.h),
                    };
                    let mut all: Vec<_> = bar.parts.iter().map(|p| along(&p.1)).collect();
                    all.sort_by(|a, b| a.0.total_cmp(&b.0));
                    assert!(all.windows(2).all(|p| p[0].1 <= p[1].0 + 0.01), "{what}");
                    let back = along(&bar.back);
                    assert!(all[0].0 >= back.0 && all[all.len() - 1].1 <= back.1 + 0.01);
                    assert!(back.0 >= 0.0 && back.1 <= length + 0.01, "{what}");
                    let middle = back.0 + back.1 - length;
                    assert!(middle.abs() < 0.1, "{what} is not in the middle");
                    assert_eq!(bar.place(Part::More).is_some(), bar.shown < want.apps);
                    assert!(bar.place(Part::Clock).is_some());
                    // Every app that has a place can be clicked.
                    for i in 0..bar.shown {
                        let r = bar.place(Part::App(i)).unwrap();
                        assert_eq!(
                            bar.at(r.x + r.w / 2.0, r.y + r.h / 2.0),
                            Some((Part::App(i), r))
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn the_bar_is_as_long_as_what_it_holds() {
        let of = |apps, music| {
            let want = Want {
                apps,
                music,
                tray: true,
                language: true,
                battery: true,
                ..Default::default()
            };
            bar(Side::default(), 1920.0, want)
        };
        let (few, more) = (of(3, true), of(4, true));
        assert!((685.0..700.0).contains(&few.back.w), "{}", few.back.w);
        assert_eq!(more.back.w, few.back.w + APP);
        assert!(few.place(Part::Music).is_some() && of(3, false).place(Part::Music).is_none());
        let app = |i| few.place(Part::App(i)).unwrap();
        assert_eq!(few.slot(Edge::Bottom, few.back.x, 20.0), 0);
        assert_eq!(few.slot(Edge::Bottom, app(2).x + 1.0, 20.0), 2);
        assert_eq!(few.slot(Edge::Bottom, 1900.0, 20.0), 3);
    }

    #[test]
    fn widgets_shrink_before_they_go() {
        let of = |length, widgets: &[Size]| {
            let want = Want {
                apps: 6,
                widgets: widgets.iter().map(|s| (*s, 240.0)).collect(),
                ..Default::default()
            };
            bar(Side::default(), length, want)
        };
        let all = [Size::Large, Size::Medium, Size::Large];
        assert_eq!(of(1920.0, &all).sizes, all, "as asked when there is room");
        let less = of(1000.0, &all);
        assert_eq!(less.sizes, [Size::Large, Size::Medium, Size::Medium]);
        let least = of(760.0, &all);
        assert_eq!(least.sizes, [Size::Small; 3]);
        assert!(least.place(Part::Widget(2)).is_some() && least.shown == 6);
        assert!(of(560.0, &all).place(Part::Widget(2)).is_none());
    }

    #[test]
    fn widgets_go_to_either_side_of_the_apps() {
        for side in sides() {
            let edge = side.edge;
            let of = |left| {
                let want = Want {
                    apps: 4,
                    widgets: vec![(Size::Small, 0.0), (Size::Medium, 0.0), (Size::Small, 0.0)],
                    left,
                    ..Default::default()
                };
                bar(side, 1600.0, want)
            };
            let along = |r: Rect| match edge {
                Edge::Bottom => r.x,
                _ => r.y,
            };
            let place = |bar: &Bar, part| along(bar.place(part).unwrap());
            let one = of(1);
            assert!(place(&one, Part::Widget(0)) < place(&one, Part::Line(true)));
            assert!(place(&one, Part::Line(true)) < place(&one, Part::Start));
            assert!(place(&one, Part::App(3)) < place(&one, Part::Widget(1)));
            assert!(of(0).place(Part::Line(true)).is_none());
            let at = |v: f32| match edge {
                Edge::Bottom => (v, 20.0),
                _ => (20.0, v),
            };
            // The last one, held from one end to the other.
            let aim = |bar: &Bar, v, left| bar.aim(edge, Part::Widget(2), at(v), left);
            assert_eq!(aim(&one, 0.0, 1), (0, 2));
            assert_eq!(aim(&one, place(&one, Part::App(0)), 1), (1, 2));
            assert_eq!(aim(&one, place(&one, Part::App(3)), 1), (1, 1));
            assert_eq!(aim(&one, 1600.0, 1), (2, 1));
            assert_eq!(one.aim(edge, Part::Widget(0), at(1600.0), 1), (2, 0));
            // An app does not count itself.
            let app = |v| one.aim(edge, Part::App(1), at(v), 1);
            assert_eq!((app(0.0), app(1600.0)), ((0, 1), (3, 1)));
        }
    }

    #[test]
    fn a_place_keeps_its_size_under_another_name() {
        let want = Want {
            apps: 2,
            widgets: vec![(Size::Small, 0.0), (Size::Medium, 0.0)],
            ..Default::default()
        };
        let first = bar(Side::default(), 1600.0, want);
        let mut other = first.clone();
        other.rename(|p| match p {
            Part::Widget(n) => Some(Part::Widget(1 - n)),
            Part::App(1) => None,
            p => Some(p),
        });
        assert_eq!(other.sizes, [Size::Medium, Size::Small]);
        assert_eq!(other.place(Part::Widget(1)), first.place(Part::Widget(0)));
        assert_eq!(other.place(Part::App(1)), None);
    }

    #[test]
    fn a_new_part_unfolds_between_its_neighbours() {
        let of = |music| {
            let want = Want {
                apps: 2,
                music,
                ..Default::default()
            };
            bar(Side::default(), 1920.0, want)
        };
        let (a, b) = (of(false), of(true));
        assert_eq!(between(Edge::Bottom, &a, &b, 1.0), b);
        let half = between(Edge::Bottom, &a, &b, 0.5);
        assert_eq!(half.back.w, (a.back.w + b.back.w) / 2.0);
        for pair in half.parts.windows(2) {
            let end = pair[0].1.x + pair[0].1.w;
            assert!((end - pair[1].1.x).abs() < 0.01, "{:?}", pair[1].0);
        }
    }

    #[test]
    fn a_notch_ends_on_the_edge_and_an_island_where_it_starts() {
        for side in sides() {
            let back = bar(side, 1000.0, Want::default()).back;
            for high in [0.0, 9.0] {
                let (start, curves) = outline(side, back, (500.0, high));
                let end = curves[curves.len() - 1][2];
                match (side.style, side.edge) {
                    (Style::Island, _) => assert_eq!(start, end),
                    (_, Edge::Bottom) => {
                        assert_eq!((start.1, end.1), (HEAD + THICK, HEAD + THICK));
                    }
                    (_, Edge::Left) => assert_eq!((start.0, end.0), (0.0, 0.0)),
                    (_, Edge::Right) => {
                        assert_eq!((start.0, end.0), (HEAD + THICK, HEAD + THICK));
                    }
                }
            }
        }
    }

    #[test]
    fn a_bump_is_as_high_as_asked_and_gone_at_the_ends() {
        let top = |peak| {
            let curves = swollen(0.0, 400.0, 46.0, (peak, 9.0));
            assert_eq!(curves[curves.len() - 1][2], (400.0, 46.0));
            curves.iter().map(|c| c[2].1).fold(0.0, f32::max)
        };
        assert_eq!(top(200.0), 55.0);
        assert!(top(20.0) > 46.0 && top(20.0) < 55.0);
        assert_eq!((top(0.0), top(-30.0), top(900.0)), (46.0, 46.0, 46.0));
    }

    #[test]
    fn the_window_ends_at_the_edge_and_hides_behind_it() {
        for scale in SCALES {
            let pixels = |v: f32| (v * scale).round() as i32;
            for side in sides() {
                let edge = side.edge;
                let (x, y, w, h) = window(side, SCREEN, scale);
                let kept = reserved(side, SCREEN, scale);
                let (dx, dy) = slide(side, 1.0);
                let lift = side.lift();
                match edge {
                    Edge::Bottom => {
                        assert_eq!((x, y + pixels(h)), (-1920, 1180));
                        assert!((y + pixels(HEAD) - kept[1]).abs() <= 1);
                        assert_eq!(kept[3], 1180);
                        assert_eq!((dx, HEAD + dy), (0.0, h));
                    }
                    Edge::Left => {
                        assert_eq!((x, y, kept[0]), (-1920, 100, -1920));
                        assert_eq!((dx + THICK + lift, dy), (0.0, 0.0));
                    }
                    Edge::Right => {
                        assert_eq!((x + pixels(w), kept[2]), (0, 0));
                        assert_eq!((HEAD + dx, dy), (w, 0.0));
                    }
                }
            }
        }
    }

    #[test]
    fn what_opens_from_the_bar_stays_on_its_screen() {
        for scale in SCALES {
            for side in sides() {
                let edge = side.edge;
                for at in [-1920, -900, 0, 100, 1180] {
                    let (x, y) = flyout(side, SCREEN, scale, at, 320.0, 400.0);
                    let (right, bottom) = (x + px(320.0, scale), y + px(400.0, scale));
                    assert!(x >= -1920 && right <= 0, "{edge:?} {scale} {at}");
                    assert!(y >= 100 && bottom <= 1180, "{edge:?} {scale} {at}");
                    let kept = reserved(side, SCREEN, scale);
                    let clear = x >= kept[2] || right <= kept[0] || bottom <= kept[1];
                    assert!(clear, "{edge:?} covers the bar");
                    let near = reach(edge, [x, y, right, bottom], scale);
                    let joined = near[0] <= kept[2] && near[2] >= kept[0] && near[3] >= kept[1];
                    assert!(joined, "{edge:?} {scale}: a hole on the way from the bar");
                }
            }
        }
    }

    #[test]
    fn only_a_way_off_the_bar_leads_to_the_preview() {
        for (edge, (x, y)) in [
            (Edge::Bottom, (0.0, -1.0)),
            (Edge::Left, (1.0, 0.0)),
            (Edge::Right, (-1.0, 0.0)),
        ] {
            let goes = |away: f32, along: f32| {
                let to = (x * away + y * along, y * away + x * along);
                leads_away(edge, (0.0, 0.0), to)
            };
            assert!(goes(5.0, 0.0) && goes(5.0, 12.0) && goes(5.0, -12.0));
            assert!(!goes(-5.0, 0.0) && !goes(0.0, 9.0) && !goes(1.0, 9.0) && !goes(0.0, 0.0));
        }
    }

    #[test]
    fn icons_grow_near_the_pointer_and_fit() {
        for cell in [APP_MIN, 37.0, APP] {
            assert!(icon(cell) * grow(0.0) < cell);
        }
        assert!(grow(20.0) > grow(-44.0) && grow(-44.0) > 1.0);
        assert_eq!(grow(500.0), 1.0);
    }

    #[test]
    fn only_the_length_of_the_bar_brings_it_back() {
        for side in sides() {
            let (_, _, w, h) = window(side, SCREEN, 1.0);
            let long = if side.edge == Edge::Bottom { w } else { h };
            let back = bar(side, long, Want::default()).back;
            let r = strip(side, back);
            match side.edge {
                Edge::Bottom => assert_eq!((r.x, r.w, r.y + r.h), (back.x, back.w, h)),
                Edge::Left => assert_eq!((r.y, r.h, r.x), (back.y, back.h, 0.0)),
                Edge::Right => assert_eq!((r.y, r.h, r.x + r.w), (back.y, back.h, w)),
            }
        }
    }

    #[test]
    fn many_previews_shrink() {
        let one = previews(&[(1920, 1080)], 900.0);
        assert!((one[0].0 / one[0].1 - 16.0 / 9.0).abs() < 0.01);
        let many = previews(&[(1920, 1080); 12], 900.0);
        assert!(many.iter().map(|p| p.0).sum::<f32>() < 901.0);
        assert!(previews(&[(0, 0), (10, 9000)], 900.0)[1].0 > 50.0);
    }

    #[test]
    fn only_full_screen_apps_hide_the_bar() {
        let work = [-1920, 100, 0, 1132];
        assert!(full_screen(SCREEN, SCREEN, false, false));
        assert!(
            full_screen(SCREEN, SCREEN, false, true),
            "a browser with F11"
        );
        assert!(
            !full_screen(SCREEN, SCREEN, true, true),
            "a bar that hides itself"
        );
        assert!(!full_screen(work, SCREEN, false, false));
    }
}
