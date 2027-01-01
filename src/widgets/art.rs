//! The cards with a drawing of their own: gradients, rings, the sky, the record, the dial.

use super::draw::{PAD_X, TEXT, TRACK, credit_rect, fill_picture, style};
use super::skin::{LIGHT, SOLID, Skin};
use super::{Card, Day, Forecast, Month, Music, Row, TOP};
use crate::logic::Rect;
use crate::music::{self, Levels, Shape, Visual};
use crate::panel::{Align, Canvas, Color, Text, color};
use crate::panes::{stroke, turned};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::{Interface, Result};
use windows_numerics::{Matrix3x2, Vector2};

pub(super) type Point = (f32, f32);
type Stops<'a> = &'a [(f32, Color)];

pub(super) fn at((x, y): Point) -> Vector2 {
    Vector2 { x, y }
}

fn stops(c: &Canvas, stops: Stops) -> Result<ID2D1GradientStopCollection> {
    let stops: Vec<_> = stops
        .iter()
        .map(|&(position, color)| D2D1_GRADIENT_STOP {
            position,
            color: c.tint(color),
        })
        .collect();
    let (gamma, end) = (D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP);
    unsafe { c.target.CreateGradientStopCollection(&stops, gamma, end) }
}

pub fn linear(c: &Canvas, from: Point, to: Point, colors: Stops) -> Result<ID2D1Brush> {
    let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
        startPoint: at(from),
        endPoint: at(to),
    };
    let stops = stops(c, colors)?;
    unsafe {
        c.target
            .CreateLinearGradientBrush(&line, None, &stops)?
            .cast()
    }
}

/// `lit` is where the first colour is, away from the centre.
pub(super) fn radial(
    c: &Canvas,
    center: Point,
    lit: Point,
    radius: f32,
    colors: Stops,
) -> Result<ID2D1Brush> {
    let circle = D2D1_RADIAL_GRADIENT_BRUSH_PROPERTIES {
        center: at(center),
        gradientOriginOffset: at(lit),
        radiusX: radius,
        radiusY: radius,
    };
    let stops = stops(c, colors)?;
    unsafe {
        c.target
            .CreateRadialGradientBrush(&circle, None, &stops)?
            .cast()
    }
}

fn ellipse(center: Point, radius: f32) -> D2D1_ELLIPSE {
    D2D1_ELLIPSE {
        point: at(center),
        radiusX: radius,
        radiusY: radius,
    }
}

pub(super) fn disc(c: &Canvas, center: Point, radius: f32, brush: &ID2D1Brush) {
    unsafe { c.target.FillEllipse(&ellipse(center, radius), brush) };
}

pub(super) fn round(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
    let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
    D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        },
        radiusX: radius,
        radiusY: radius,
    }
}

pub fn pill(c: &Canvas, r: Rect, brush: &ID2D1Brush) {
    unsafe {
        c.target
            .FillRoundedRectangle(&round(r, r.h.min(r.w)), brush)
    };
}

/// From one colour of the skin to the other, across `r`.
pub fn shine(c: &Canvas, skin: &Skin, r: Rect, a: f32) -> Result<ID2D1Brush> {
    let ends = [(0.0, color(skin.from, a)), (1.0, color(skin.to, a))];
    linear(c, (r.x, r.y), (r.x + r.w, r.y + r.h), &ends)
}

/// The ground of a card: lit from its corner, with a thin edge of light.
pub fn ground(c: &Canvas, r: Rect, radius: f32, skin: &Skin) -> Result<()> {
    let shape = round(r, radius);
    let ends = [
        (0.0, color(skin.top, SOLID)),
        (1.0, color(skin.bottom, SOLID)),
    ];
    let back = linear(c, (0.0, r.y), (0.0, r.y + r.h), &ends)?;
    let glow = |center, reach, rgb, a| {
        radial(
            c,
            center,
            (0.0, 0.0),
            reach,
            &[(0.0, color(rgb, a)), (1.0, color(rgb, 0.0))],
        )
    };
    let first = glow((r.x, r.y), r.w * 0.8, skin.from, LIGHT)?;
    let second = glow((r.x + r.w, r.y + r.h), r.w * 0.6, skin.to, LIGHT * 0.6)?;
    let edge = |a: f32| {
        let ends = [
            (0.0, color(skin.from, a)),
            (0.35, color(0xffffff, a * 0.18)),
            (0.7, color(0xffffff, a * 0.12)),
            (1.0, color(skin.to, a * 0.8)),
        ];
        linear(c, (r.x, r.y), (r.x + r.w, r.y + r.h), &ends)
    };
    let line = |inset: f32| {
        let r = Rect {
            x: r.x + inset,
            y: r.y + inset,
            w: r.w - 2.0 * inset,
            h: r.h - 2.0 * inset,
        };
        round(r, radius - inset)
    };
    unsafe {
        for brush in [&back, &first, &second] {
            c.target.FillRoundedRectangle(&shape, brush);
        }
        // Its halo, then the line itself.
        c.target
            .DrawRoundedRectangle(&line(2.0), &edge(0.16)?, 4.0, None);
        c.target
            .DrawRoundedRectangle(&line(0.6), &edge(0.85)?, 1.2, None);
    }
    Ok(())
}

/// A gauge in a circle, with some light around what is full.
pub fn ring(
    c: &Canvas,
    center: Point,
    radius: f32,
    part: f32,
    width: f32,
    skin: &Skin,
) -> Result<()> {
    let full = turned(center, radius, 1.0);
    stroke(c, &full, width, c.paint(TRACK));
    let r = Rect {
        x: center.0 - radius,
        y: center.1 - radius,
        w: 2.0 * radius,
        h: 2.0 * radius,
    };
    // Even an empty one shows where it starts.
    let points = turned(center, radius, part.clamp(0.004, 1.0));
    stroke(c, &points, width + 5.0, &shine(c, skin, r, 0.16)?);
    stroke(c, &points, width, &shine(c, skin, r, 1.0)?);
    Ok(())
}

pub fn bar(c: &Canvas, r: Rect, part: f32, skin: &Skin) -> Result<()> {
    c.fill(r, r.h, TRACK);
    let w = r.w * part.clamp(0.0, 1.0);
    if w > 0.0 {
        let full = Rect { w: w.max(r.h), ..r };
        pill(c, full, &shine(c, skin, full, 1.0)?);
    }
    Ok(())
}

/// One line of text, in the middle of its height.
#[derive(Clone, Copy)]
pub(super) struct Line {
    pub size: f32,
    bold: bool,
    align: Align,
    color: Color,
}

impl Line {
    pub fn new(size: f32, color: Color) -> Line {
        Line {
            size,
            bold: false,
            align: Align::Left,
            color,
        }
    }

    pub fn bold(self) -> Line {
        Line { bold: true, ..self }
    }

    pub fn align(self, align: Align) -> Line {
        Line { align, ..self }
    }

    fn style(&self) -> Text {
        Text {
            bold: self.bold,
            align: self.align,
            ..style(self.size, self.color)
        }
    }

    /// Smaller when it would be cut.
    pub fn fit(mut self, c: &Canvas, text: &str, room: f32) -> Line {
        let w = c.measure(text, f32::MAX, &self.style()).0;
        self.size *= (room / w.max(1.0)).min(1.0);
        self
    }

    pub fn draw(&self, c: &Canvas, text: &str, x: f32, y: f32, w: f32) {
        let h = self.size * 1.35;
        c.text(text, Rect { x, y, w, h }, &self.style());
    }
}

// ---- The sky ----

const WARM: [u32; 3] = [0xfff6c9, 0xffd34d, 0xff9d2e];

pub(super) fn sun(c: &Canvas, center: Point, radius: f32) -> Result<()> {
    let light = [
        (0.0, color(0xffdf7a, 0.55)),
        (0.45, color(0xffc94a, 0.22)),
        (1.0, color(0xffc94a, 0.0)),
    ];
    let halo = radial(c, center, (0.0, 0.0), radius * 2.1, &light)?;
    disc(c, center, radius * 2.1, &halo);
    let [light, body, shade] = WARM.map(|rgb| color(rgb, 1.0));
    let lit = (-radius * 0.35, -radius * 0.4);
    let body = radial(
        c,
        center,
        lit,
        radius * 1.15,
        &[(0.0, light), (0.55, body), (1.0, shade)],
    )?;
    disc(c, center, radius, &body);
    Ok(())
}

/// `glow` is how much light it sends around, from 0 to 1.
pub(super) fn moon(c: &Canvas, center: Point, radius: f32, glow: f32) -> Result<()> {
    let light = [
        (0.0, color(0xdfe6ff, 0.35 * glow)),
        (1.0, color(0xdfe6ff, 0.0)),
    ];
    disc(
        c,
        center,
        radius * 2.0,
        &radial(c, center, (0.0, 0.0), radius * 2.0, &light)?,
    );
    let lit = (-radius * 0.4, -radius * 0.4);
    let body = [
        (0.0, color(0xffffff, 1.0)),
        (0.6, color(0xe6e4da, 1.0)),
        (1.0, color(0xaaa8b8, 1.0)),
    ];
    disc(
        c,
        center,
        radius,
        &radial(c, center, lit, radius * 1.2, &body)?,
    );
    for (x, y, r) in [
        (-0.3, 0.25, 0.2),
        (0.32, -0.25, 0.26),
        (0.28, 0.42, 0.13),
        (-0.35, -0.4, 0.12),
    ] {
        let (x, y, r) = (center.0 + x * radius, center.1 + y * radius, r * radius);
        c.circle((x, y), r, color(0x9a98a8, 0.35));
        c.circle((x + r * 0.15, y + r * 0.18), r * 0.8, color(0xd9d7d2, 0.45));
    }
    Ok(())
}

/// `w` wide, around `center`. `dark` goes from a white cloud, 0, to one of a storm, 1.
fn cloud(c: &Canvas, center: Point, w: f32, dark: f32) -> Result<()> {
    let mix = |a: u32, b: u32| {
        let (a, b) = (color(a, 1.0), color(b, 1.0));
        let part = |a: f32, b: f32| a + (b - a) * dark;
        Color {
            r: part(a.r, b.r),
            g: part(a.g, b.g),
            b: part(a.b, b.b),
            a: 1.0,
        }
    };
    let (light, middle, shade) = (
        mix(0xffffff, 0xaeb8c8),
        mix(0xe9f1fb, 0x8390a4),
        mix(0xa9c0dc, 0x4d586c),
    );
    // Puffs, from the back to the front: place and radius in parts of the width.
    const PUFFS: [(f32, f32, f32); 6] = [
        (-0.13, -0.13, 0.17),
        (0.12, -0.16, 0.21),
        (-0.33, 0.08, 0.15),
        (0.34, 0.06, 0.16),
        (-0.12, 0.05, 0.18),
        (0.12, 0.05, 0.18),
    ];
    let base = Rect {
        x: center.0 - w * 0.45,
        y: center.1 + w * 0.0,
        w: w * 0.92,
        h: w * 0.23,
    };
    let floor = [(0.0, middle), (1.0, shade)];
    pill(
        c,
        base,
        &linear(c, (0.0, base.y), (0.0, base.y + base.h), &floor)?,
    );
    for (x, y, r) in PUFFS {
        let (x, y, r) = (center.0 + x * w, center.1 + y * w, r * w);
        let lit = (-r * 0.35, -r * 0.55);
        let body = [
            (0.0, light),
            (0.4, light),
            (0.78, middle),
            (1.0, Color { a: 0.85, ..shade }),
        ];
        disc(c, (x, y), r, &radial(c, (x, y), lit, r * 1.25, &body)?);
    }
    // The front puffs and the floor become one.
    let front = Rect {
        x: base.x + w * 0.1,
        y: base.y + w * 0.03,
        w: base.w - w * 0.2,
        h: base.h - w * 0.03,
    };
    let clear = Color { a: 0.0, ..middle };
    let veil = [(0.0, clear), (0.5, middle), (1.0, shade)];
    pill(
        c,
        front,
        &linear(c, (0.0, front.y), (0.0, front.y + front.h), &veil)?,
    );
    Ok(())
}

fn stars(c: &Canvas, center: Point, s: f32) {
    for (x, y, r) in [
        (-0.62, -0.3, 1.0),
        (0.6, -0.42, 1.3),
        (0.68, 0.12, 0.8),
        (-0.5, 0.42, 0.8),
    ] {
        let place = (center.0 + x * s, center.1 + y * s);
        c.circle(place, r * (s * 0.02).max(0.5), color(0xffffff, 0.8));
    }
}

/// What falls under a cloud `w` wide.
fn fall(c: &Canvas, center: Point, w: f32, snow: bool) -> Result<()> {
    let ends = [(0.0, color(0xbfe6ff, 0.35)), (1.0, color(0x6fc3ff, 1.0))];
    for (i, x) in [-0.28, -0.09, 0.1, 0.29].into_iter().enumerate() {
        let (x, y) = (
            center.0 + x * w,
            center.1 + w * (0.31 + 0.07 * (i % 2) as f32),
        );
        if snow {
            c.circle(
                (x, y + w * 0.05),
                (w * 0.035).max(0.9),
                color(0xffffff, 0.95),
            );
            continue;
        }
        let (from, to) = ((x + w * 0.03, y), (x - w * 0.03, y + w * 0.13));
        let brush = linear(c, from, to, &ends)?;
        stroke(c, &[from, to], (w * 0.035).max(1.0), &brush);
    }
    Ok(())
}

fn bolt(c: &Canvas, center: Point, s: f32) -> Result<()> {
    const SHAPE: [Point; 6] = [
        (0.1, -0.5),
        (-0.3, 0.1),
        (-0.02, 0.1),
        (-0.12, 0.6),
        (0.32, -0.08),
        (0.03, -0.08),
    ];
    let place = |(x, y): Point| at((center.0 + x * s, center.1 + y * s));
    let ends = [(0.0, color(0xfff3b0, 1.0)), (1.0, color(0xffa826, 1.0))];
    let brush = linear(
        c,
        (0.0, center.1 - s * 0.5),
        (0.0, center.1 + s * 0.6),
        &ends,
    )?;
    unsafe {
        let path = c.target.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(place(SHAPE[0]), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&SHAPE[1..].iter().map(|p| place(*p)).collect::<Vec<_>>());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        c.target.FillGeometry(&path, &brush, None);
    }
    Ok(())
}

/// The weather of a WMO code, in about `s` by `s`.
pub(super) fn weather_picture(
    c: &Canvas,
    center: Point,
    s: f32,
    code: u32,
    day: bool,
) -> Result<()> {
    let (x, y) = center;
    let star = |center, radius| {
        if day {
            sun(c, center, radius)
        } else {
            moon(c, center, radius, 1.0)
        }
    };
    match code {
        0 => {
            if !day {
                stars(c, center, s * 0.75);
            }
            star(center, s * 0.3)
        }
        1 | 2 => {
            if !day {
                stars(c, center, s * 0.75);
            }
            star((x - s * 0.2, y - s * 0.16), s * 0.25)?;
            let w = if code == 1 { 0.62 } else { 0.86 };
            cloud(c, (x + s * 0.1, y + s * 0.12), s * w, 0.0)
        }
        45 | 48 => {
            cloud(c, (x, y - s * 0.12), s * 0.9, 0.25)?;
            for (i, (from, to)) in [(-0.42, 0.3), (-0.28, 0.44), (-0.38, 0.2)]
                .iter()
                .enumerate()
            {
                let y = y + s * (0.17 + 0.12 * i as f32);
                let line = [(x + from * s, y), (x + to * s, y)];
                stroke(
                    c,
                    &line,
                    (s * 0.05).max(1.2),
                    c.paint(color(0xdfe7f0, 0.75)),
                );
            }
            Ok(())
        }
        95..=99 => {
            fall(c, (x, y - s * 0.1), s * 0.9, false)?;
            cloud(c, (x, y - s * 0.1), s * 0.95, 1.0)?;
            bolt(c, (x + s * 0.02, y + s * 0.24), s * 0.42)
        }
        51..=94 => {
            let snow = matches!(code, 71..=77 | 85 | 86);
            // Between two showers, the sun is there.
            if matches!(code, 51..=57 | 80..=86) {
                star((x - s * 0.24, y - s * 0.24), s * 0.2)?;
            }
            fall(c, (x, y - s * 0.08), s * 0.9, snow)?;
            cloud(
                c,
                (x, y - s * 0.08),
                s * 0.92,
                if snow { 0.15 } else { 0.55 },
            )
        }
        _ => {
            cloud(c, (x + s * 0.16, y - s * 0.16), s * 0.62, 0.6)?;
            cloud(c, (x - s * 0.04, y + s * 0.08), s * 0.88, 0.12)
        }
    }
}

pub fn weather(c: &Canvas, all: Rect, card: &Card, now: &Forecast, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (x, y) = (all.x + PAD_X, all.y + TOP);
    let w = all.w - 2.0 * PAD_X;
    // Without the small picture of the text, as a real one is there.
    let words = card.detail.split_once(' ').map_or("", |d| d.1);
    let big = |size| Line::new(size, TEXT);
    let (wide, large) = (all.w > 200.0, all.h > 150.0);
    c.text(card.credit, credit_rect(all), &style(10.0, soft));
    if large {
        weather_picture(c, (all.x + all.w - 66.0, y + 36.0), 90.0, now.code, now.day)?;
        big(15.0).bold().draw(c, &card.title, x, y - 1.0, w - 110.0);
        big(54.0).draw(c, &card.value, x - 2.0, y + 9.0, w - 100.0);
        Line::new(14.0, soft).draw(c, words, x, y + 74.0, w - 90.0);
        let range = Line::new(13.0, soft).align(Align::Right);
        range.draw(c, &now.range, x + w - 90.0, y + 75.0, 90.0);
        let room = Rect {
            x,
            y: y + 97.0,
            w,
            h: 46.0,
        };
        hours(c, room, &now.hours, skin)?;
        let cell = w / 5.0;
        for (i, (name, code, range)) in now.days.iter().take(5).enumerate() {
            let x = x + i as f32 * cell;
            let line = |color| Line::new(11.0, color).align(Align::Center);
            line(soft).draw(c, name, x, y + 149.0, cell);
            weather_picture(c, (x + cell / 2.0, y + 173.0), 20.0, *code, true)?;
            line(TEXT).draw(c, range, x, y + 183.0, cell);
        }
        return Ok(());
    }
    let middle = if wide { all.x + 142.0 } else { all.x + 98.0 };
    let (side, up) = if wide { (78.0, 34.0) } else { (50.0, 34.0) };
    weather_picture(c, (middle, y + up), side, now.code, now.day)?;
    let room = if wide { 90.0 } else { w };
    big(13.5).bold().draw(c, &card.title, x, y - 2.0, room);
    big(42.0).draw(c, &card.value, x - 1.0, y + 10.0, 90.0);
    let room = if wide { 150.0 } else { w + 6.0 };
    Line::new(12.5, soft).draw(c, words, x, y + 59.0, room);
    if wide {
        let days = now.days.iter().take(2).enumerate();
        for (i, (name, code, range)) in days {
            let (x, w) = (all.x + all.w - PAD_X - 41.0 * (2 - i) as f32 + 6.0, 41.0);
            let line = |color| Line::new(10.5, color).align(Align::Center);
            line(soft).draw(c, name, x, y, w);
            weather_picture(c, (x + w / 2.0, y + 32.0), 28.0, *code, true)?;
            line(TEXT).draw(c, range, x, y + 52.0, w);
        }
        let range = Line::new(11.0, soft).align(Align::Right);
        range.draw(
            c,
            &now.range,
            all.x + all.w - PAD_X - 100.0,
            y + 71.0,
            100.0,
        );
    }
    Ok(())
}

/// The degrees of the next hours, as a line, with some of them written.
fn hours(c: &Canvas, r: Rect, hours: &[(f32, String)], skin: &Skin) -> Result<()> {
    if hours.len() < 2 {
        return Ok(());
    }
    let ends = hours.iter().map(|h| h.0);
    let (low, high) = ends.fold((f32::MAX, f32::MIN), |(l, h), v| (l.min(v), h.max(v)));
    let (top, high_of_line) = (r.y + 14.0, r.h - 29.0);
    let point = |(i, h): (usize, &(f32, String))| {
        // A steady day is a line that is nearly flat.
        let part = (h.0 - low) / (high - low).max(4.0);
        let x = r.x + r.w * i as f32 / (hours.len() - 1) as f32;
        (x, top + high_of_line * (1.0 - part))
    };
    let points: Vec<Point> = hours.iter().enumerate().map(point).collect();
    curve(c, &points, r.y + r.h - 12.0, 2.0, skin)?;
    for (point, (degrees, name)) in points.iter().zip(hours) {
        if name.is_empty() {
            continue;
        }
        let (at_start, at_end) = (point.0 < r.x + 5.0, point.0 > r.x + r.w - 5.0);
        let (align, x) = match (at_start, at_end) {
            (true, _) => (Align::Left, r.x),
            (_, true) => (Align::Right, r.x + r.w - 40.0),
            _ => (Align::Center, point.0 - 20.0),
        };
        if at_start {
            c.circle(*point, 5.5, color(skin.from, 0.3));
            c.circle(*point, 3.2, TEXT);
        }
        let text = Line::new(10.0, TEXT).align(align);
        text.draw(
            c,
            &format!("{:.0}°", degrees.round() + 0.0),
            x,
            point.1 - 16.0,
            40.0,
        );
        let soft = Line::new(10.0, color(skin.soft, 1.0)).align(align);
        soft.draw(c, name, x, r.y + r.h - 11.0, 40.0);
    }
    Ok(())
}

/// A soft line through these points, over a light that fades down to `bottom`.
pub fn curve(c: &Canvas, points: &[Point], bottom: f32, width: f32, skin: &Skin) -> Result<()> {
    let [first, .., last] = points else {
        return Ok(());
    };
    let path = |closed: bool| -> Result<ID2D1PathGeometry> {
        unsafe {
            let path = c.target.GetFactory()?.CreatePathGeometry()?;
            let sink = path.Open()?;
            let begin = if closed {
                D2D1_FIGURE_BEGIN_FILLED
            } else {
                D2D1_FIGURE_BEGIN_HOLLOW
            };
            sink.BeginFigure(at(*first), begin);
            for pair in points.windows(2) {
                let half = (pair[0].0 + pair[1].0) / 2.0;
                sink.AddBezier(&D2D1_BEZIER_SEGMENT {
                    point1: at((half, pair[0].1)),
                    point2: at((half, pair[1].1)),
                    point3: at(pair[1]),
                });
            }
            if closed {
                sink.AddLines(&[at((last.0, bottom)), at((first.0, bottom))]);
            }
            sink.EndFigure(if closed {
                D2D1_FIGURE_END_CLOSED
            } else {
                D2D1_FIGURE_END_OPEN
            });
            sink.Close()?;
            Ok(path)
        }
    };
    let top = points.iter().map(|p| p.1).fold(f32::MAX, f32::min);
    let fade = [(0.0, color(skin.from, 0.32)), (1.0, color(skin.from, 0.0))];
    let under = linear(c, (0.0, top), (0.0, bottom.max(top + 1.0)), &fade)?;
    let ends = [(0.0, color(skin.from, 1.0)), (1.0, color(skin.to, 1.0))];
    let line = linear(c, *first, (last.0, first.1), &ends)?;
    unsafe {
        c.target.FillGeometry(&path(true)?, &under, None);
        c.target.DrawGeometry(&path(false)?, &line, width, None);
    }
    Ok(())
}

// ---- Rows as rings ----

pub fn rings(c: &Canvas, all: Rect, title: &str, rows: &[Row], skin: &Skin) -> Result<()> {
    let large = all.h > 150.0;
    let mut top = all.y + TOP - 2.0;
    if large {
        let name = Line::new(15.0, TEXT).bold();
        name.draw(c, title, all.x + PAD_X, top, all.w - 2.0 * PAD_X);
        top += 24.0;
    }
    let (columns, lines) = match (rows.len(), large, all.w > 200.0) {
        (n, _, false) => (n.clamp(1, 2), 1),
        (n, false, true) => (n.clamp(1, 4), 1),
        (n @ 0..=2, ..) => (n.max(1), 1),
        (n, ..) => (n.div_ceil(2).min(4), 2),
    };
    let side = if all.w > 200.0 { 12.0 } else { 6.0 };
    let (w, h) = (
        (all.w - 2.0 * side) / columns as f32,
        (all.y + all.h - 12.0 - top) / lines as f32,
    );
    // Under each ring, its name.
    let under = if large && lines == 1 { 24.0 } else { 17.0 };
    let radius = ((h - under) / 2.0 - 4.0).min(w / 2.0 - 7.0);
    let width = (radius * 0.2).clamp(5.0, 11.0);
    for (i, row) in rows.iter().take(columns * lines).enumerate() {
        let x = all.x + side + (i % columns) as f32 * w;
        let y = top + (i / columns) as f32 * h;
        let center = (x + w / 2.0, y + (h - under) / 2.0);
        ring(
            c,
            center,
            radius - width / 2.0 + 2.0,
            row.gauge.unwrap_or(0.0),
            width,
            skin,
        )?;
        let inside = Line::new(radius * 0.6, TEXT).align(Align::Center);
        let inside = inside.fit(c, &row.value, (radius - width) * 1.75);
        let half = inside.size * 0.675;
        inside.draw(c, &row.value, x, center.1 - half, w);
        let name = Line::new(
            if under > 20.0 { 14.0 } else { 11.5 },
            color(skin.soft, 1.0),
        );
        let name = name.align(Align::Center);
        let size = name.size * 1.35;
        name.draw(c, &row.label, x + 2.0, y + h - size, w - 4.0);
    }
    Ok(())
}

// ---- The day ----

/// Width of the date.
const TODAY: f32 = 78.0;

fn today(c: &Canvas, (left, y): Point, day: &Day, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let accent = Line::new(12.0, color(skin.from, 1.0)).bold();
    let center = accent.align(Align::Center);
    center
        .fit(c, &day.weekday, TODAY)
        .draw(c, &day.weekday, left, y, TODAY);
    let number = Line::new(46.0, TEXT).align(Align::Center);
    number.draw(c, &day.number, left, y + 10.0, TODAY);
    let month = Line::new(12.0, soft).align(Align::Center);
    month.draw(c, &day.month, left, y + 67.0, TODAY);
}

/// The days after, under today.
fn coming(c: &Canvas, r: Rect, lines: &[[String; 3]], skin: &Skin) -> Result<()> {
    let (heading, high) = (17.0, 18.0);
    let (mut y, bottom) = (r.y, r.y + r.h);
    let mut before = "";
    for [day, time, title] in lines {
        let new = day != before;
        // A day never stands without what it holds.
        if y + high + if new { heading } else { 0.0 } > bottom {
            break;
        }
        if new {
            let name = Line::new(11.5, color(skin.from, 1.0)).bold();
            name.draw(c, day, r.x, y + 1.5, r.w);
            y += heading;
            before = day;
        }
        Line::new(12.0, color(skin.soft, 1.0)).draw(c, time, r.x, y + 1.0, 52.0);
        // Without an hour, it only says that there is nothing.
        let (left, tone) = match time.is_empty() {
            true => (0.0, color(skin.soft, 1.0)),
            false => (54.0, TEXT),
        };
        Line::new(13.0, tone).draw(c, title, r.x + left, y, r.w - left);
        y += high;
    }
    Ok(())
}

pub fn day(c: &Canvas, all: Rect, card: &Card, day: &Day, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    if all.h > 150.0 {
        if day.events.is_empty() && day.coming.is_empty() {
            // The date alone fills the card.
            let line = |size, tone| Line::new(size, tone).align(Align::Center);
            let (x, w) = (all.x + PAD_X, all.w - 2.0 * PAD_X);
            let name = line(14.0, color(skin.from, 1.0)).bold();
            name.draw(c, &day.weekday, x, all.y + 30.0, w);
            line(84.0, TEXT).draw(c, &day.number, x, all.y + 42.0, w);
            line(15.0, soft).draw(c, &day.month, x, all.y + 146.0, w);
            let words = line(13.0, soft).fit(c, &card.detail, w);
            words.draw(c, &card.detail, x, all.y + 186.0, w);
            return Ok(());
        }
        let top = Rect { h: 112.0, ..all };
        self::day(c, top, card, day, skin)?;
        let under = Rect {
            x: all.x + PAD_X,
            y: all.y + 118.0,
            w: all.w - 2.0 * PAD_X,
            h: all.h - 118.0 - 8.0,
        };
        c.fill(
            Rect {
                y: all.y + 111.0,
                h: 1.0,
                ..under
            },
            0.5,
            TRACK,
        );
        return coming(c, under, &day.coming, skin);
    }
    let bottom = all.y + all.h - TOP;
    let y = all.y + TOP;
    let left = all.x + PAD_X - 6.0;
    today(c, (left, y), day, skin);
    let x = left + TODAY + 12.0;
    let w = all.x + all.w - PAD_X - x;
    let line = [
        (0.0, color(0xffffff, 0.0)),
        (0.5, color(0xffffff, 0.22)),
        (1.0, color(0xffffff, 0.0)),
    ];
    let top = all.y + TOP;
    let split = linear(c, (0.0, top), (0.0, bottom), &line)?;
    pill(
        c,
        Rect {
            x: x - 6.0,
            y: top,
            w: 1.0,
            h: bottom - top,
        },
        &split,
    );
    let x = x + 6.0;
    let w = w - 6.0;
    if day.events.is_empty() {
        let words = Text {
            wrap: true,
            ..style(13.0, soft)
        };
        let h = c.measure(&card.detail, w, &words).1.min(bottom - y);
        let top = y + (84.0 - h) / 2.0;
        c.text(&card.detail, Rect { x, y: top, w, h }, &words);
        return Ok(());
    }
    if let [(time, title)] = &day.events[..] {
        // One alone is in the middle of the date, with two lines for its name.
        let words = Text {
            wrap: true,
            bold: true,
            ..style(14.0, TEXT)
        };
        let room = w - 11.0;
        let line = c.measure("A", room, &words).1;
        let high = c.measure(title, room, &words).1.min(2.0 * line + 0.5);
        let y = y + (84.0 - 16.0 - high) / 2.0;
        let mark = Rect {
            x,
            y,
            w: 3.0,
            h: 16.0 + high,
        };
        pill(c, mark, &shine(c, skin, mark, 1.0)?);
        Line::new(12.0, soft).draw(c, time, x + 11.0, y - 1.0, room);
        let place = Rect {
            x: x + 11.0,
            y: y + 16.0,
            w: room,
            h: high,
        };
        c.text(title, place, &words);
        return Ok(());
    }
    let mut y = y + 1.0;
    for (time, title) in &day.events {
        let mark = Rect {
            x,
            y: y + 1.0,
            w: 3.0,
            h: 34.0,
        };
        pill(c, mark, &shine(c, skin, mark, 1.0)?);
        Line::new(12.0, soft).draw(c, time, x + 11.0, y, w - 11.0);
        Line::new(14.0, TEXT)
            .bold()
            .draw(c, title, x + 11.0, y + 16.0, w - 11.0);
        y += 44.0;
    }
    Ok(())
}

pub fn month(c: &Canvas, all: Rect, card: &Card, month: &Month, skin: &Skin) -> Result<()> {
    let large = all.h > 150.0;
    let (x, w, mut y) = if large {
        let name = Line::new(15.0, TEXT).bold();
        name.draw(
            c,
            &card.title,
            all.x + PAD_X,
            all.y + 12.0,
            all.w - 2.0 * PAD_X,
        );
        (all.x + 14.0, all.w - 28.0, all.y + 38.0)
    } else {
        let left = all.x + PAD_X - 6.0;
        today(c, (left, all.y + TOP), &month.day, skin);
        let x = left + TODAY + 14.0;
        (x, all.x + all.w - 14.0 - x, all.y + 8.0)
    };
    let weeks = (month.first + month.count).div_ceil(7) as f32;
    let (cell, line) = (w / 7.0, (all.y + all.h - 8.0 - y) / (weeks + 1.0));
    let size = (line * 0.55).clamp(8.5, 13.0);
    let center = |tone| Line::new(size, tone).align(Align::Center);
    let top = |y: f32| y + (line - size * 1.35) / 2.0;
    for (i, letter) in month.letters.iter().enumerate() {
        let text = center(color(skin.from, 1.0)).bold();
        text.draw(c, letter, x + i as f32 * cell, top(y), cell);
    }
    y += line;
    for day in 1..=month.count {
        let place = month.first + day - 1;
        let (x, y) = (x + (place % 7) as f32 * cell, y + (place / 7) as f32 * line);
        let text = if day == month.today {
            let radius = line.min(cell) / 2.0 - 0.5;
            let middle = (x + cell / 2.0, y + line / 2.0);
            let square = Rect {
                x: middle.0 - radius,
                y: middle.1 - radius,
                w: 2.0 * radius,
                h: 2.0 * radius,
            };
            disc(c, middle, radius, &shine(c, skin, square, 1.0)?);
            center(color(skin.bottom, 1.0)).bold()
        } else {
            center(TEXT)
        };
        text.draw(c, &day.to_string(), x, top(y), cell);
    }
    Ok(())
}

// ---- The network ----

pub fn network(c: &Canvas, all: Rect, card: &Card, bars: Option<u8>, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (large, wide) = (all.h > 150.0, all.w > 200.0);
    let (x, y, w) = (all.x + PAD_X, all.y + TOP, all.w - 2.0 * PAD_X);
    if let Some(bars) = bars {
        for i in 0..5 {
            let h = 4.0 + i as f32 * 2.2;
            let bar = Rect {
                x: x + w - 22.0 + i as f32 * 4.6,
                y: y + 14.0 - h,
                w: 3.0,
                h,
            };
            c.fill(bar, 1.5, if i < bars as usize { TEXT } else { TRACK });
        }
    }
    let name = Line::new(if wide { 15.0 } else { 13.5 }, TEXT).bold();
    let room = if bars.is_some() { w - 28.0 } else { w };
    name.draw(c, &card.title, x, y - 2.0, room);
    let column = if wide && !large { 122.0 } else { w };
    let down = Line::new(if large { 40.0 } else { 25.0 }, TEXT).fit(c, &card.value, column);
    let up = Line::new(if large { 16.0 } else { 13.0 }, soft);
    let (first, second) = if large {
        (y + 22.0, y + 78.0)
    } else {
        (y + 22.0, y + 58.0)
    };
    down.draw(c, &card.value, x, first, column + 2.0);
    up.draw(c, &card.detail, x, second, column);
    let bottom = all.y + all.h - TOP;
    let test = card.rows.first().map_or("", |r| &r.value);
    let line = Line::new(11.0, color(skin.from, 1.0));
    if large {
        line.draw(c, test, x, y + 98.0, w);
    } else if wide {
        let line = line.align(Align::Right).fit(c, test, w - 134.0);
        line.draw(c, test, x + 134.0, y + 19.0, w - 134.0);
    }
    let room = match (large, wide) {
        (true, _) => Rect {
            x,
            y: y + 118.0,
            w,
            h: bottom - y - 118.0,
        },
        (_, true) => Rect {
            x: x + 134.0,
            y: y + 38.0,
            w: w - 134.0,
            h: bottom - y - 38.0,
        },
        // Too small for more than the figures.
        _ => return Ok(()),
    };
    c.fill(
        Rect {
            y: room.y + room.h,
            h: 1.0,
            ..room
        },
        0.5,
        TRACK,
    );
    // A quiet line stays low.
    let high = card
        .history
        .iter()
        .flatten()
        .max()
        .map_or(100, |m| *m.max(&100)) as f32;
    let step = room.w / (super::live::PINGS - 1) as f32;
    let last = card.history.len().saturating_sub(1);
    let point = |(i, v): (usize, &Option<u32>)| {
        let part = v.unwrap_or(0) as f32 / high;
        (
            room.x + room.w - (last - i) as f32 * step,
            room.y + room.h * (1.0 - part * 0.92),
        )
    };
    let points: Vec<Point> = card.history.iter().enumerate().map(point).collect();
    curve(c, &points, room.y + room.h, 2.0, skin)
}

// ---- Music ----

/// The bars of the sound, the newest in the middle.
pub fn waves(c: &Canvas, r: Rect, levels: &Levels, skin: &Skin) -> Result<()> {
    let ends = [(0.0, color(skin.from, 1.0)), (1.0, color(skin.to, 1.0))];
    let brush = linear(c, (0.0, r.y), (0.0, r.y + r.h), &ends)?;
    for (shape, _) in music::visual(Visual::Bars, levels, r) {
        if let Shape::Pill(r) = shape {
            pill(c, r, &brush);
        }
    }
    Ok(())
}

fn record(c: &Canvas, center: Point, radius: f32, song: &Music, skin: &Skin) -> Result<()> {
    c.circle(
        (center.0, center.1 + 2.0),
        radius + 1.5,
        color(0x000000, 0.28),
    );
    let body = [
        (0.0, color(0x34343a, 1.0)),
        (0.7, color(0x131316, 1.0)),
        (1.0, color(0x08080a, 1.0)),
    ];
    let lit = (-radius * 0.4, -radius * 0.5);
    disc(
        c,
        center,
        radius,
        &radial(c, center, lit, radius * 1.4, &body)?,
    );
    let groove = |r: f32, a: f32| {
        let brush = c.paint(color(0xffffff, a));
        unsafe { c.target.DrawEllipse(&ellipse(center, r), brush, 0.6, None) };
    };
    let label = radius * 0.6;
    for i in 1..6 {
        groove(label + (radius - label) * i as f32 / 6.0, 0.08);
    }
    groove(radius - 0.5, 0.22);
    // The light stays while the record turns.
    let glint = [
        (0.0, color(0xffffff, 0.0)),
        (0.42, color(0xffffff, 0.0)),
        (0.5, color(0xffffff, 0.2)),
        (0.58, color(0xffffff, 0.0)),
        (1.0, color(0xffffff, 0.0)),
    ];
    let (from, to) = (
        (center.0 - radius, center.1 + radius * 0.4),
        (center.0 + radius, center.1 - radius * 0.4),
    );
    disc(c, center, radius, &linear(c, from, to, &glint)?);
    let place = Rect {
        x: center.0 - label,
        y: center.1 - label,
        w: 2.0 * label,
        h: 2.0 * label,
    };
    let mut before = Matrix3x2::default();
    unsafe {
        c.target.GetTransform(&mut before);
        let turn = Matrix3x2::rotation_around(song.turn * std::f32::consts::TAU, at(center));
        c.target.SetTransform(&(turn * before));
    }
    let drawn = match &song.picture {
        Some(picture) => fill_picture(c, place, label, picture),
        None => shine(c, skin, place, 1.0).map(|brush| disc(c, center, label, &brush)),
    };
    unsafe { c.target.SetTransform(&before) };
    c.circle(center, radius * 0.075, color(0x0c0c0e, 1.0));
    groove(label, 0.25);
    drawn
}

pub fn song(c: &Canvas, all: Rect, song: &Music, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let large = all.h > 150.0;
    let radius = if large { 62.0 } else { all.h / 2.0 - 13.0 };
    let center = (all.x + 14.0 + radius, all.y + 14.0 + radius);
    record(c, center, radius, song, skin)?;
    let x = center.0 + radius + 16.0;
    let right = all.x + all.w - PAD_X;
    let title = Line::new(if large { 16.0 } else { 14.5 }, TEXT).bold();
    let artist = Line::new(12.5, soft);
    let (left, wave, line) = if large {
        let wrap = Text {
            wrap: true,
            ..title.style()
        };
        let room = right - x;
        // Two lines at most.
        let h = c.measure(&song.title, room, &wrap).1.min(43.0);
        let y = center.1 - (h + 20.0) / 2.0;
        c.text(&song.title, Rect { x, y, w: room, h }, &wrap);
        artist.draw(c, &song.artist, x, y + h + 3.0, room);
        (all.x + PAD_X, all.y + 142.0, all.y + 177.0)
    } else {
        title.draw(c, &song.title, x, all.y + 10.0, right - x);
        artist.draw(c, &song.artist, x, all.y + 28.0, right - x);
        (x, all.y + 48.0, all.y + 72.0)
    };
    let (w, high) = (right - left, line - wave - 8.0);
    waves(
        c,
        Rect {
            x: left,
            y: wave,
            w,
            h: high,
        },
        &song.levels,
        skin,
    )?;
    if let Some((part, from, whole)) = &song.played {
        bar(
            c,
            Rect {
                x: left,
                y: line,
                w,
                h: 4.0,
            },
            *part,
            skin,
        )?;
        let time = Line::new(10.0, soft);
        time.draw(c, from, left, line + 6.0, w);
        time.align(Align::Right).draw(c, whole, left, line + 6.0, w);
    }
    super::scenes::song_controls(c, all, song.playing);
    Ok(())
}

// ---- The dial ----

pub fn dial(
    c: &Canvas,
    all: Rect,
    (hour, minute, second): (f32, f32, Option<f32>),
    (day, date): (&str, &str),
    skin: &Skin,
) -> Result<()> {
    let large = all.h > 150.0;
    let wide = all.w > 200.0 && !large;
    let radius = all.h / 2.0 - if large { 16.0 } else { 9.0 };
    let middle = all.y + all.h / 2.0;
    let center = (
        all.x + if wide { radius + 16.0 } else { all.w / 2.0 },
        middle,
    );
    let face = [
        (0.0, color(0x000000, 0.12)),
        (0.75, color(0x000000, 0.3)),
        (1.0, color(0x000000, 0.5)),
    ];
    disc(
        c,
        center,
        radius,
        &radial(c, center, (0.0, 0.0), radius, &face)?,
    );
    let square = Rect {
        x: center.0 - radius,
        y: center.1 - radius,
        w: 2.0 * radius,
        h: 2.0 * radius,
    };
    // The rim, and its light on both sides.
    for (width, a) in [
        (radius * 0.22, 0.1),
        (radius * 0.12, 0.2),
        (radius * 0.045, 1.0),
    ] {
        let rim = radius - radius * 0.05;
        let brush = shine(c, skin, square, a)?;
        unsafe {
            c.target
                .DrawEllipse(&ellipse(center, rim), &brush, width, None)
        };
    }
    let point = |turn: f32, length: f32| {
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        (
            center.0 + sin * length * radius,
            center.1 - cos * length * radius,
        )
    };
    let small = if large { 60 } else { 12 };
    for i in 0..small {
        let (turn, hours) = (i as f32 / small as f32, i * 12 % small == 0);
        let quarter = i * 4 % small == 0;
        // The numbers are there.
        if large && quarter {
            continue;
        }
        let (from, width, tone) = match (hours, quarter) {
            (false, _) => (0.82, 0.008, color(0xffffff, 0.35)),
            (_, true) => (0.7, 0.03, TEXT),
            _ => (0.76, 0.02, color(skin.soft, 1.0)),
        };
        c.line(
            point(turn, from),
            point(turn, 0.86),
            (radius * width).max(0.8),
            tone,
        );
    }
    if large {
        for (turn, number) in [(0.0, "12"), (0.25, "3"), (0.5, "6"), (0.75, "9")] {
            let (x, y) = point(turn, 0.75);
            let text = Line::new(radius * 0.17, TEXT).align(Align::Center);
            text.draw(c, number, x - 30.0, y - text.size * 0.675, 60.0);
        }
    }
    let shadow = color(0x000000, 0.3);
    let hand = |turn: f32, length: f32, width: f32, brush: &ID2D1Brush| {
        let ends = [point(turn + 0.5, 0.1), point(turn, length)];
        let under = ends.map(|(x, y)| (x + 0.8, y + 1.6));
        stroke(c, &under, width * radius, c.paint(shadow));
        stroke(c, &ends, width * radius, brush);
    };
    let white = linear(c, (0.0, 0.0), (1.0, 0.0), &[(0.0, TEXT), (1.0, TEXT)])?;
    hand(hour, 0.46, 0.075, &white);
    hand(minute, 0.7, 0.05, &shine(c, skin, square, 1.0)?);
    if let Some(second) = second {
        let ends = [point(second + 0.5, 0.18), point(second, 0.8)];
        for (width, a) in [(0.13, 0.12), (0.075, 0.25), (0.022, 1.0)] {
            let tone = color(skin.from, a);
            stroke(c, &ends, width * radius, c.paint(tone));
        }
    }
    c.circle(center, radius * 0.075, TEXT);
    c.circle(center, radius * 0.035, color(skin.bottom, 1.0));
    if wide {
        let x = center.0 + radius + 20.0;
        let w = all.x + all.w - PAD_X - x;
        let day_line = Line::new(20.0, TEXT).fit(c, day, w);
        day_line.draw(c, day, x, middle - 25.0, w);
        Line::new(13.5, color(skin.soft, 1.0)).draw(c, date, x, middle + 4.0, w);
    }
    Ok(())
}
