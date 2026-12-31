//! The drawings of the newer cards: buttons, lights, the moon, the path of the sun, a turbine, the
//! digits that fall, a knob, a day of weather, the globe and the cube of pictures.

use super::art::{
    Line, Point, at, curve, disc, linear, moon, radial, ring, shine, sun, weather_picture,
};
use super::draw::{PAD_X, TEXT, TRACK, credit_rect, draw_rows, picture_brush, style};
use super::moves::{cube as faces_of, leaf};
use super::skin::Skin;
use super::{
    Card, Flip, Globe, Picture, Row, Scene, SunPath, TOP, care_buttons, globe as earth, hours_line,
    knob,
};
use crate::fonts::Font;
use crate::logic::Rect;
use crate::panel::{Align, Canvas, Color, Text, color};
use crate::panes::stroke;
use std::f32::consts::TAU;
use std::sync::Arc;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::core::Result;
use windows_numerics::Matrix3x2;

/// The shape of a card, as every drawing here asks for it.
fn shape(all: Rect) -> (bool, bool) {
    (all.w > 200.0, all.h > 150.0)
}

fn polygon(c: &Canvas, points: &[Point], brush: &ID2D1Brush) -> Result<()> {
    let [first, rest @ ..] = points else {
        return Ok(());
    };
    unsafe {
        let path = c.target.GetFactory()?.CreatePathGeometry()?;
        let sink = path.Open()?;
        sink.BeginFigure(at(*first), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddLines(&rest.iter().map(|p| at(*p)).collect::<Vec<_>>());
        sink.EndFigure(D2D1_FIGURE_END_CLOSED);
        sink.Close()?;
        c.target.FillGeometry(&path, brush, None);
    }
    Ok(())
}

/// What `content` draws, moved by `place`.
fn moved(c: &Canvas, place: Matrix3x2, content: impl FnOnce()) {
    let mut before = Matrix3x2::default();
    unsafe {
        c.target.GetTransform(&mut before);
        c.target.SetTransform(&(place * before));
        content();
        c.target.SetTransform(&before);
    }
}

fn square(center: Point, radius: f32) -> Rect {
    Rect {
        x: center.0 - radius,
        y: center.1 - radius,
        w: 2.0 * radius,
        h: 2.0 * radius,
    }
}

fn credit(c: &Canvas, all: Rect, card: &Card, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    c.text(card.credit, credit_rect(all), &style(10.0, soft));
}

// ---- The memory and the files ----

pub fn care(
    c: &Canvas,
    all: Rect,
    card: &Card,
    said: &[(&str, String); 2],
    skin: &Skin,
) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let part = card.ring.map_or(0.0, |r| r.0);
    let (center, radius) = match (wide, large) {
        (_, true) => ((all.x + 62.0, all.y + 62.0), 40.0),
        (true, _) => ((all.x + 56.0, all.y + 56.0), 34.0),
        _ => ((all.x + all.w / 2.0, all.y + 47.0), 31.0),
    };
    ring(c, center, radius, part, 7.0, skin)?;
    let inside = Line::new(radius * 0.58, TEXT).align(Align::Center);
    inside.draw(
        c,
        &card.value,
        center.0 - radius,
        center.1 - radius * 0.4,
        2.0 * radius,
    );
    if !wide {
        let line = Line::new(11.0, soft).align(Align::Center);
        let line = line.fit(c, &said[0].1, all.w - 14.0);
        line.draw(c, &said[0].1, all.x, all.y + 89.0, all.w);
        return Ok(());
    }
    if large {
        let (x, w) = (all.x + 122.0, all.w - 122.0 - PAD_X);
        let name = Line::new(16.0, TEXT).bold();
        name.draw(c, &card.title, x, all.y + 40.0, w);
        Line::new(13.0, soft).draw(c, &card.detail, x, all.y + 63.0, w);
    }
    for (button, (name, result)) in care_buttons(all.w, all.h).into_iter().zip(said) {
        let button = Rect {
            x: all.x + button.x,
            y: all.y + button.y,
            ..button
        };
        c.fill(button, 11.0, color(0xffffff, 0.09));
        c.outline(button, 11.0, 1.0, color(skin.from, 0.35));
        let (x, w) = (button.x + 12.0, button.w - 18.0);
        let y = button.y + (button.h - 36.0) / 2.0;
        Line::new(13.0, TEXT).bold().draw(c, name, x, y + 1.0, w);
        let line = Line::new(11.5, soft).fit(c, result, w);
        line.draw(c, result, x, y + 18.0, w);
    }
    Ok(())
}

// ---- The processors ----

pub fn cores(c: &Canvas, all: Rect, card: &Card, loads: &[f32], skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let (x, y, w) = (all.x + PAD_X, all.y + TOP, all.w - 2.0 * PAD_X);
    let bottom = all.y + all.h - TOP;
    let name = Line::new(if wide { 15.0 } else { 13.0 }, TEXT).bold();
    let room = if wide && !large {
        name.draw(c, &card.title, x, y - 2.0, 104.0);
        Line::new(36.0, TEXT).draw(c, &card.value, x - 1.0, y + 17.0, 104.0);
        let line = Line::new(11.5, soft).fit(c, &card.detail, 100.0);
        line.draw(c, &card.detail, x, y + 67.0, 104.0);
        Rect {
            x: x + 112.0,
            y,
            w: w - 112.0,
            h: bottom - y,
        }
    } else {
        let value = Line::new(if large { 30.0 } else { 19.0 }, TEXT);
        value
            .align(Align::Right)
            .draw(c, &card.value, x, y - 5.0, w);
        // The value alone in a small one: both would be cut.
        let top = if large {
            name.draw(c, &card.title, x, y - 2.0, w - 80.0);
            Line::new(12.5, soft).draw(c, &card.detail, x, y + 19.0, w - 80.0);
            y + 48.0
        } else {
            Line::new(12.0, soft).draw(c, "CPU", x, y, w);
            y + 26.0
        };
        Rect {
            x,
            y: top,
            w,
            h: bottom - top,
        }
    };
    let count = loads.len().max(1);
    let side = |columns: usize| {
        let lines = count.div_ceil(columns) as f32;
        (room.w / columns as f32).min(room.h / lines)
    };
    // Full lines look better than slightly larger lights.
    let good = |n: usize| side(n) * if count.is_multiple_of(n) { 1.3 } else { 1.0 };
    let most = |a: &usize, b: &usize| good(*a).total_cmp(&good(*b));
    let columns = (1..=count).max_by(most).unwrap_or(1);
    let side = side(columns).min(40.0);
    let left = room.x + (room.w - side * columns as f32) / 2.0;
    let top = room.y + (room.h - side * count.div_ceil(columns) as f32) / 2.0;
    for (i, load) in loads.iter().enumerate() {
        let gap = (side * 0.16).max(1.0);
        let light = Rect {
            x: left + (i % columns) as f32 * side + gap / 2.0,
            y: top + (i / columns) as f32 * side + gap / 2.0,
            w: side - gap,
            h: side - gap,
        };
        c.fill(light, side * 0.24, TRACK);
        if *load > 0.0 {
            // Its halo, then the light itself.
            let halo = Rect {
                x: light.x - gap / 2.0,
                y: light.y - gap / 2.0,
                w: side,
                h: side,
            };
            c.fill(halo, side * 0.3, color(skin.from, 0.22 * load));
            c.fill(light, side * 0.24, color(skin.from, 0.15 + 0.85 * load));
        }
    }
    Ok(())
}

fn pill_of(c: &Canvas, r: Rect, radius: f32, brush: &ID2D1Brush) {
    unsafe {
        c.target
            .FillRoundedRectangle(&super::art::round(r, radius), brush);
    }
}

// ---- The moon ----

/// What is full of light goes from the right to the left as `phase` grows.
fn moon_at(c: &Canvas, center: Point, radius: f32, phase: f32) -> Result<()> {
    let edge = (phase * TAU).cos();
    moon(c, center, radius, 0.15 + 0.85 * (1.0 - edge) / 2.0)?;
    // The dark side, then the line where the night starts.
    let side = if phase < 0.5 { -1.0 } else { 1.0 };
    let place = |i: i32, across: f32| {
        let (sin, cos) = (i as f32 / 40.0 * TAU / 2.0).sin_cos();
        (
            center.0 + across * sin * (radius + 0.4),
            center.1 - cos * (radius + 0.4),
        )
    };
    let dark = c.paint(color(0x141833, 0.4));
    // Soft: several nights that end one after the other, but on the limb itself.
    for step in -2..=2 {
        let shift = step as f32 * 0.035 * (1.0 - edge * edge).max(0.0).sqrt();
        let limb = (0..=40).map(|i| place(i, side));
        let line = (0..=40).rev().map(|i| place(i, -side * edge + shift));
        polygon(c, &limb.chain(line).collect::<Vec<_>>(), dark)?;
    }
    Ok(())
}

/// Facts side by side: what each one is, then its value under it.
fn facts(c: &Canvas, r: Rect, rows: &[Row], skin: &Skin) {
    let w = r.w / rows.len().max(1) as f32;
    for (i, row) in rows.iter().enumerate() {
        let x = r.x + i as f32 * w;
        let label = Line::new(12.0, color(skin.soft, 1.0)).align(Align::Center);
        let label = label.fit(c, &row.label, w - 6.0);
        label.draw(c, &row.label, x, r.y, w);
        let value = Line::new(15.0, TEXT).align(Align::Center);
        value.draw(c, &row.value, x, r.y + 18.0, w);
    }
}

pub fn moon_card(c: &Canvas, all: Rect, card: &Card, phase: f32, skin: &Skin) -> Result<()> {
    let (wide, large) = shape(all);
    let (x, w) = (all.x + PAD_X, all.w - 2.0 * PAD_X);
    if large {
        moon_at(c, (all.x + all.w / 2.0, all.y + 76.0), 54.0, phase)?;
        let name = Line::new(16.0, TEXT).bold().align(Align::Center);
        name.draw(c, &card.title, x, all.y + 144.0, w);
        let y = all.y + 177.0;
        facts(c, Rect { x, y, w, h: 40.0 }, &card.rows, skin);
        return Ok(());
    }
    if wide {
        moon_at(c, (all.x + 58.0, all.y + 56.0), 34.0, phase)?;
        let (x, w) = (all.x + 112.0, all.w - 112.0 - PAD_X);
        let name = Line::new(15.0, TEXT).bold().fit(c, &card.title, w);
        name.draw(c, &card.title, x, all.y + 13.0, w);
        let y = all.y + 38.0;
        let room = Rect {
            x,
            y,
            w,
            h: all.h - 48.0,
        };
        draw_rows(c, room, &card.rows, skin);
        return Ok(());
    }
    moon_at(c, (all.x + all.w / 2.0, all.y + 46.0), 28.0, phase)?;
    let name = Line::new(11.5, TEXT).align(Align::Center);
    let name = name.fit(c, &card.title, all.w - 16.0);
    name.draw(c, &card.title, all.x, all.y + 86.0, all.w);
    Ok(())
}

// ---- The path of the sun ----

fn path(c: &Canvas, r: Rect, sky: &SunPath, skin: &Skin) -> Result<()> {
    let soft = Line::new(11.0, color(skin.soft, 1.0));
    // Room for the hours under the line.
    let high = r.h - 17.0;
    let day_top = sky.heights.iter().copied().fold(0.0, f32::max);
    // The night matters less than the day: the lower, the flatter.
    let deep = 0.4 * day_top.max(20.0);
    let bend = |v: f32| {
        if v < 0.0 {
            deep * ((v / deep).exp() - 1.0)
        } else {
            v
        }
    };
    let ends = sky.heights.iter().map(|v| bend(*v));
    let (low, top) = ends.fold((0.0f32, 0.0f32), |(l, t), v| (l.min(v), t.max(v)));
    // A sun that never rises still leaves some sky above the horizon.
    let top = top.max(deep);
    let (radius, span) = (5.5, top - low);
    let y = |v: f32| r.y + radius + (high - 2.0 * radius) * (top - bend(v)) / span;
    let last = sky.heights.len().saturating_sub(1).max(1) as f32;
    let place = |(i, v): (usize, &f32)| (r.x + r.w * i as f32 / last, y(*v));
    let points: Vec<Point> = sky.heights.iter().enumerate().map(place).collect();
    let line = y(0.0);
    let day = Rect {
        y: r.y,
        h: line - r.y,
        ..r
    };
    let night = Rect {
        y: line,
        h: r.y + high - line + 1.0,
        ..r
    };
    let mut drawn = Ok(());
    c.clip(day, || drawn = curve(c, &points, line, 2.2, skin));
    drawn?;
    c.clip(night, || {
        stroke(c, &points, 1.6, c.paint(color(0xffffff, 0.22)));
    });
    c.line((r.x, line), (r.x + r.w, line), 1.0, color(0xffffff, 0.28));
    let now = sky.now.clamp(0.0, 1.0);
    let before = ((now * last) as usize).min(sky.heights.len().saturating_sub(2));
    if let [a, b] = sky.heights.get(before..before + 2).unwrap_or_default() {
        let height = a + (b - a) * (now * last - before as f32);
        let center = (r.x + r.w * now, y(height));
        if height > -0.9 {
            sun(c, center, radius)?;
        } else {
            c.circle(center, 4.0, color(skin.bottom, 1.0));
            c.circle(center, 3.0, color(0xffffff, 0.7));
        }
    }
    let y = r.y + r.h - 14.0;
    let [rise, set] = &sky.ends;
    if set.is_empty() {
        soft.align(Align::Center).draw(c, rise, r.x, y, r.w);
    } else {
        soft.draw(c, &format!("↑ {rise}"), r.x, y, r.w);
        soft.align(Align::Right)
            .draw(c, &format!("↓ {set}"), r.x, y, r.w);
    }
    Ok(())
}

pub fn sun_path(c: &Canvas, all: Rect, card: &Card, sky: &SunPath, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let (x, y, w) = (all.x + PAD_X, all.y + TOP, all.w - 2.0 * PAD_X);
    credit(c, all, card, skin);
    let bottom = if card.credit.is_empty() {
        all.y + all.h - 12.0
    } else {
        credit_rect(all).y
    };
    let name = Line::new(if wide { 15.0 } else { 13.0 }, TEXT).bold();
    if !wide {
        name.draw(c, &card.title, x, y - 3.0, w);
        let room = Rect {
            x,
            y: y + 16.0,
            w,
            h: bottom - y - 18.0,
        };
        return path(c, room, sky, skin);
    }
    if !large {
        // Over the path, which is low where a long name ends.
        let name = name.fit(c, &card.title, 156.0);
        name.draw(c, &card.title, x, y - 2.0, 158.0);
        let value = Line::new(26.0, TEXT).fit(c, &card.value, 90.0);
        value.draw(c, &card.value, x, y + 20.0, 92.0);
        Line::new(12.0, soft).draw(c, &card.detail, x, y + 56.0, 92.0);
        let room = Rect {
            x: x + 102.0,
            y: y + 12.0,
            w: w - 102.0,
            h: all.y + all.h - 12.0 - y - 12.0,
        };
        return path(c, room, sky, skin);
    }
    name.draw(c, &card.title, x, y - 2.0, w);
    let under = 50.0;
    let room = Rect {
        x,
        y: y + 28.0,
        w,
        h: bottom - under - y - 30.0,
    };
    path(c, room, sky, skin)?;
    let top = bottom - under + 8.0;
    let Some(phase) = sky.moon else {
        let h = bottom - top;
        facts(c, Rect { x, y: top, w, h }, &card.rows, skin);
        return Ok(());
    };
    moon_at(c, (x + 16.0, top + 18.0), 13.0, phase)?;
    let name = Line::new(14.0, TEXT);
    name.draw(c, &card.detail, x + 44.0, top + 8.0, w - 90.0);
    let lit = card.rows.last().map_or("", |r| &r.value);
    let lit_line = Line::new(14.0, soft).align(Align::Right);
    lit_line.draw(c, lit, x, top + 8.0, w);
    Ok(())
}

// ---- The wind ----

fn turbine(c: &Canvas, hub: Point, blade: f32, floor: f32, turn: f32) -> Result<()> {
    let light = [(0.0, color(0xffffff, 1.0)), (1.0, color(0x9fb4c8, 1.0))];
    let across = |half: f32| linear(c, (hub.0 - half, 0.0), (hub.0 + half, 0.0), &light);
    let (top, foot) = (blade * 0.035, blade * 0.075);
    let tower = [
        (hub.0 - top, hub.1),
        (hub.0 + top, hub.1),
        (hub.0 + foot, floor),
        (hub.0 - foot, floor),
    ];
    polygon(c, &tower, &across(foot)?)?;
    for i in 0..3 {
        let (sin, cos) = ((turn + i as f32 / 3.0) * TAU).sin_cos();
        // Along the blade, then across it.
        let place = |(along, across): Point| {
            (
                hub.0 + (sin * along + cos * across) * blade,
                hub.1 + (-cos * along + sin * across) * blade,
            )
        };
        let shape = [
            (0.0, -0.03),
            (0.18, -0.085),
            (0.45, -0.055),
            (1.0, -0.005),
            (1.0, 0.01),
            (0.2, 0.035),
            (0.0, 0.03),
        ]
        .map(place);
        polygon(c, &shape, &linear(c, hub, place((1.0, 0.0)), &light)?)?;
    }
    c.circle(hub, blade * 0.085, color(0xffffff, 1.0));
    c.circle(hub, blade * 0.04, color(0x8fa5ba, 1.0));
    Ok(())
}

pub fn wind(
    c: &Canvas,
    all: Rect,
    card: &Card,
    (turn, from): (f32, f32),
    skin: &Skin,
) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let (x, y) = (all.x + PAD_X, all.y + TOP);
    let bottom = all.y + all.h;
    let (hub, blade) = match (wide, large) {
        (_, true) => ((all.x + 196.0, all.y + 98.0), 66.0),
        (true, _) => ((all.x + 226.0, all.y + 50.0), 36.0),
        _ => ((all.x + 109.0, all.y + 49.0), 20.0),
    };
    // The ground is under the edge of the card.
    turbine(c, hub, blade, bottom - 3.0, turn)?;
    credit(c, all, card, skin);
    let w = if wide { 130.0 } else { 84.0 };
    let name = Line::new(if wide { 15.0 } else { 13.0 }, TEXT).bold();
    // Over the blades, except in a medium one, where they go as high.
    let room = match (wide, large) {
        (true, false) => 164.0,
        _ => all.w - 2.0 * PAD_X,
    };
    let name = if wide {
        name.fit(c, &card.title, room)
    } else {
        name
    };
    name.draw(c, &card.title, x, y - 2.0, room + 2.0);
    let size = match (wide, large) {
        (_, true) => 52.0,
        (true, _) => 34.0,
        _ => 29.0,
    };
    let value = Line::new(size, TEXT);
    let top = if large { y + 26.0 } else { y + 14.0 };
    value.draw(c, &card.value, x - 1.0, top, w);
    let used = c.measure(&card.value, f32::MAX, &style(size, TEXT)).0;
    let unit = Line::new(if wide { 14.0 } else { 10.0 }, soft);
    let gap = if wide { 5.0 } else { 2.0 };
    unit.draw(c, card.unit, x + used + gap, top + size * 0.62, 50.0);
    // Where it goes, as an arrow.
    let y = top + size * 1.35 + if wide { 4.0 } else { 10.0 };
    let middle = (x + 6.0, y + 8.0);
    let (sin, cos) = ((from + 180.0) / 360.0 * TAU).sin_cos();
    let place = |along: f32, across: f32| {
        (
            middle.0 + sin * along + cos * across,
            middle.1 - cos * along + sin * across,
        )
    };
    let arrow = [
        place(6.5, 0.0),
        place(-5.0, 4.5),
        place(-2.5, 0.0),
        place(-5.0, -4.5),
    ];
    polygon(c, &arrow, &shine(c, skin, square(middle, 6.0), 1.0)?)?;
    // The tower of a small one is right after.
    let room = if wide { w - 14.0 } else { 68.0 };
    let line = Line::new(12.5, soft).fit(c, &card.detail, room);
    line.draw(c, &card.detail, x + 18.0, y - 0.5, room + 2.0);
    let Some(gusts) = card.rows.first().filter(|_| wide) else {
        return Ok(());
    };
    if large {
        Line::new(13.0, soft).draw(c, &gusts.label, x, y + 38.0, w);
        Line::new(18.0, TEXT).draw(c, &gusts.value, x, y + 55.0, w);
    } else {
        let x = x + 106.0;
        Line::new(11.0, soft).draw(c, &gusts.label, x, top + 5.0, 66.0);
        let line = Line::new(14.0, TEXT).fit(c, &gusts.value, 60.0);
        line.draw(c, &gusts.value, x, top + 20.0, 66.0);
    }
    Ok(())
}

// ---- The digits that fall ----

/// One digit on its two leaves.
fn digit(c: &Canvas, r: Rect, (before, after): (char, char), part: f32, skin: &Skin) -> Result<()> {
    let radius = r.w * 0.14;
    let middle = r.y + r.h / 2.0;
    let half = |down: bool| Rect {
        y: if down { middle } else { r.y },
        h: r.h / 2.0,
        ..r
    };
    let text = Text {
        bold: true,
        align: Align::Center,
        ..style(r.h * 0.78, TEXT)
    };
    // Each leaf has its own light, paler than any card.
    let tones = [0x5a5d6b, 0x454854, 0x3a3c47, 0x292b33].map(|t| color(t, 1.0));
    let ends = [
        (0.0, tones[0]),
        (0.5, tones[1]),
        (0.5, tones[2]),
        (1.0, tones[3]),
    ];
    let body = linear(c, (0.0, r.y), (0.0, r.y + r.h), &ends)?;
    let under = Rect {
        y: r.y + r.h * 0.03,
        ..r
    };
    c.fill(under, radius, color(0x000000, 0.35));
    let leaf_of = |letter: char, down: bool, dark: f32| {
        c.clip(half(down), || {
            pill_of(c, r, radius, &body);
            c.text(&letter.to_string(), r, &text);
            c.fill(half(down), 0.0, color(0x000000, dark));
        });
    };
    leaf_of(after, false, 0.0);
    leaf_of(before, true, 0.0);
    let (new, height) = leaf(part);
    // The leaf that moves, darker when it is seen from its edge.
    let turned = Matrix3x2 {
        m11: 1.0,
        m12: 0.0,
        m21: 0.0,
        m22: height.max(0.01),
        m31: 0.0,
        m32: middle * (1.0 - height.max(0.01)),
    };
    moved(c, turned, || {
        leaf_of(if new { after } else { before }, new, (1.0 - height) * 0.45);
    });
    c.line(
        (r.x, middle),
        (r.x + r.w, middle),
        (r.h * 0.018).max(1.0),
        color(skin.bottom, 1.0),
    );
    c.outline(r, radius, 1.0, color(0xffffff, 0.1));
    Ok(())
}

pub fn flip(c: &Canvas, all: Rect, card: &Card, flip: &Flip, skin: &Skin) -> Result<()> {
    let (wide, large) = shape(all);
    let side = if wide { 18.0 } else { 9.0 };
    let gap = if wide { 5.0 } else { 3.0 };
    let points = if wide { 20.0 } else { 9.0 };
    let w = (all.w - 2.0 * side - points - 2.0 * gap) / 4.0;
    let under = if large { 40.0 } else { 24.0 };
    let h = (all.h - under - 14.0).min(w * 1.75);
    let y = all.y + (all.h - under - h) / 2.0 + 4.0;
    for i in 0..4 {
        let x = all.x + side + i as f32 * (w + gap) + if i > 1 { points - gap } else { 0.0 };
        let digits = (flip.before[i], flip.digits[i]);
        // The ones that stay do not move.
        let part = if digits.0 == digits.1 { 1.0 } else { flip.part };
        digit(c, Rect { x, y, w, h }, digits, part, skin)?;
    }
    for part in [0.36, 0.64] {
        let center = (all.x + all.w / 2.0, y + h * part);
        c.circle(center, w * 0.055, color(skin.soft, 1.0));
    }
    let size = if large { 15.0 } else { 11.5 };
    let date = Line::new(size, color(skin.soft, 1.0)).align(Align::Center);
    let date = date.fit(c, &card.detail, all.w - 20.0);
    let y = y + h + (all.y + all.h - y - h - size * 1.35) / 2.0 - 1.0;
    date.draw(c, &card.detail, all.x, y, all.w);
    Ok(())
}

// ---- The volume ----

pub fn volume(c: &Canvas, all: Rect, card: &Card, part: f32, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let ((x, y), radius) = knob(all.w, all.h);
    let center = (all.x + x, all.y + y);
    let point = |part: f32, length: f32| {
        // Three quarters of a turn, open at the bottom.
        let (sin, cos) = ((part - 0.5) * 0.75 * TAU).sin_cos();
        (center.0 + sin * length, center.1 - cos * length)
    };
    let arc = |part: f32| -> Vec<Point> {
        let count = (part * 60.0).ceil().max(1.0);
        let place = |i: i32| point(part * i as f32 / count, radius);
        (0..=count as i32).map(place).collect()
    };
    let width = radius * 0.12;
    stroke(c, &arc(1.0), width, c.paint(TRACK));
    if part > 0.0 {
        let around = square(center, radius);
        stroke(c, &arc(part), width + 5.0, &shine(c, skin, around, 0.16)?);
        stroke(c, &arc(part), width, &shine(c, skin, around, 1.0)?);
    }
    let body = radius * 0.76;
    c.circle(
        (center.0, center.1 + 3.0),
        body + 1.0,
        color(0x000000, 0.35),
    );
    let metal = [
        (0.0, color(0x6a6c78, 1.0)),
        (0.6, color(0x3a3b44, 1.0)),
        (1.0, color(0x222329, 1.0)),
    ];
    let lit = (-body * 0.4, -body * 0.6);
    disc(
        c,
        center,
        body,
        &radial(c, center, lit, body * 1.5, &metal)?,
    );
    c.outline(square(center, body), body, 1.0, color(0xffffff, 0.2));
    let mark = [point(part, body * 0.72), point(part, body * 0.9)];
    stroke(c, &mark, body * 0.09, c.paint(color(skin.from, 1.0)));
    let number = card.value.trim_end_matches(" %");
    let inside = Line::new(body * 0.62, TEXT).align(Align::Center);
    let inside = inside.fit(c, number, body * 1.25);
    inside.draw(
        c,
        number,
        center.0 - body,
        center.1 - inside.size * 0.675,
        2.0 * body,
    );
    if large {
        let name = Line::new(15.0, TEXT).bold();
        name.draw(c, &card.title, all.x + PAD_X, all.y + 12.0, 100.0);
        let line = Line::new(13.0, soft).align(Align::Center);
        let (x, w) = (all.x + PAD_X, all.w - 2.0 * PAD_X);
        line.draw(c, &card.detail, x, all.y + 190.0, w);
    } else if wide {
        let x = center.0 + radius + 22.0;
        let w = all.x + all.w - PAD_X - x;
        let middle = center.1;
        Line::new(16.0, TEXT)
            .bold()
            .draw(c, &card.title, x, middle - 23.0, w);
        Line::new(13.0, soft).draw(c, &card.detail, x, middle + 2.0, w);
    }
    Ok(())
}

// ---- A day of weather ----

pub fn scene(c: &Canvas, all: Rect, card: &Card, sky: &Scene, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let (wide, large) = shape(all);
    let (x, y, w) = (all.x + PAD_X, all.y + TOP, all.w - 2.0 * PAD_X);
    let line = hours_line(all.w, all.h);
    let line = Rect {
        x: all.x + line.x,
        y: all.y + line.y,
        ..line
    };
    credit(c, all, card, skin);
    let words = &card.detail;
    let title = |size, room| {
        let line = Line::new(size, TEXT).bold().fit(c, &card.title, room);
        line.draw(c, &card.title, x, y - 2.0, room + 2.0);
    };
    if large {
        weather_picture(c, (all.x + 204.0, all.y + 72.0), 108.0, sky.code, sky.day)?;
        title(15.0, w);
        Line::new(13.0, color(skin.from, 1.0)).draw(c, &sky.when, x, y + 18.0, 130.0);
        Line::new(52.0, TEXT).draw(c, &card.value, x - 2.0, y + 29.0, 130.0);
        Line::new(14.0, soft)
            .fit(c, words, 140.0)
            .draw(c, words, x, y + 93.0, 142.0);
        Line::new(12.0, soft).draw(c, &sky.feels, x, y + 111.0, 120.0);
        let range = Line::new(12.0, soft).align(Align::Right);
        range.draw(c, &sky.range, x, y + 111.0, w);
    } else {
        let side = if wide { 66.0 } else { 42.0 };
        let middle = (all.x + all.w - PAD_X - side * 0.42, y + 24.0);
        weather_picture(c, middle, side, sky.code, sky.day)?;
        let when = Line::new(12.0, color(skin.from, 1.0));
        if wide {
            title(13.5, 170.0);
            let value = Line::new(34.0, TEXT);
            value.draw(c, &card.value, x - 1.0, y + 11.0, 80.0);
            let x = x + c.measure(&card.value, f32::MAX, &style(34.0, TEXT)).0 + 10.0;
            let w = middle.0 - side * 0.5 - x;
            when.draw(c, &sky.when, x, y + 15.0, w);
            let line = Line::new(12.0, soft).fit(c, words, w);
            line.draw(c, words, x, y + 30.0, w + 2.0);
        } else {
            when.draw(c, &sky.when, x, y - 4.0, 74.0);
            Line::new(32.0, TEXT).draw(c, &card.value, x - 1.0, y + 10.0, 62.0);
        }
    }
    let high = if large { line.h - 16.0 } else { line.h };
    let ends = sky.hours.iter().map(|h| h.0);
    let (low, top) = ends.fold((f32::MAX, f32::MIN), |(l, t), v| (l.min(v), t.max(v)));
    // As long as what is known: the pointer finds each hour where it is drawn.
    let last = 24.0;
    let place = |(i, h): (usize, &(f32, String))| {
        let part = (h.0 - low) / (top - low).max(4.0);
        let y = line.y + 5.0 + (high - 10.0) * (1.0 - part);
        (line.x + line.w * i as f32 / last, y)
    };
    let points: Vec<Point> = sky.hours.iter().enumerate().map(place).collect();
    curve(c, &points, line.y + high, 2.0, skin)?;
    if large {
        for (point, (_, name)) in points.iter().zip(&sky.hours) {
            let first = point.0 < line.x + 1.0;
            let (x, align) = match first {
                true => (line.x, Align::Left),
                false => (point.0 - 25.0, Align::Center),
            };
            let text = Line::new(10.0, soft).align(align);
            text.draw(c, name, x, line.y + line.h - 13.0, 50.0);
        }
    }
    // The handle.
    if let Some(&(x, y)) = points.get(sky.at) {
        let (top, foot) = ((x, line.y), (x, line.y + high));
        c.line(top, foot, 1.0, color(0xffffff, 0.35));
        let size = if large { 5.5 } else { 4.2 };
        c.circle((x, y), size * 1.7, color(skin.from, 0.35));
        c.circle((x, y), size, TEXT);
    }
    Ok(())
}

// ---- The globe ----

fn draw_globe(c: &Canvas, center: Point, radius: f32, globe: &Globe, skin: &Skin) -> Result<()> {
    let air = [
        (0.0, color(skin.to, 0.4)),
        (0.8, color(skin.to, 0.3)),
        (1.0, color(skin.to, 0.0)),
    ];
    let reach = radius * 1.16;
    disc(
        c,
        center,
        reach,
        &radial(c, center, (0.0, 0.0), reach, &air)?,
    );
    // The light comes from where the sun is; behind, only the edge keeps some.
    let ahead = earth::facing(globe.sun, globe.center);
    let to_sun = earth::toward(globe.sun, globe.center);
    let light = 0.55 + 0.45 * ahead;
    let sea = |rgb: u32| Color {
        a: 1.0,
        ..mix(color(0x0a1430, 1.0), color(rgb, 1.0), light.max(0.15))
    };
    let lit = (to_sun.0 * radius * 0.7, to_sun.1 * radius * 0.7);
    let body = [
        (0.0, sea(0x3f8fe0)),
        (0.55, sea(0x1d4f9c)),
        (1.0, color(0x0a1430, 1.0)),
    ];
    disc(
        c,
        center,
        radius,
        &radial(c, center, lit, radius * 1.45, &body)?,
    );
    let place = |(x, y): Point| (center.0 + x * radius, center.1 + y * radius);
    for spot in earth::land() {
        let Some(seen) = earth::project(spot, globe.center) else {
            continue;
        };
        // From the night to the day, across the dusk.
        let day = (earth::facing(spot, globe.sun) * 4.0 + 0.5).clamp(0.0, 1.0);
        let tone = mix(color(0x4a5b86, 1.0), color(0xcdf3c0, 1.0), day);
        // Seen from the side near the edge, thus smaller.
        let near = (1.0 - seen.0 * seen.0 - seen.1 * seen.1).max(0.0).sqrt();
        c.circle(place(seen), radius * (0.012 + 0.02 * near), tone);
    }
    for city in &globe.cities {
        if let Some(seen) = earth::project(*city, globe.center) {
            c.circle(place(seen), radius * 0.1, color(0xffc54a, 0.4));
            c.circle(place(seen), (radius * 0.05).max(2.0), color(0xffd97a, 1.0));
        }
    }
    Ok(())
}

fn mix(a: Color, b: Color, part: f32) -> Color {
    let one = |a: f32, b: f32| a + (b - a) * part;
    Color {
        r: one(a.r, b.r),
        g: one(a.g, b.g),
        b: one(a.b, b.b),
        a: one(a.a, b.a),
    }
}

pub fn globe(c: &Canvas, all: Rect, card: &Card, globe: &Globe, skin: &Skin) -> Result<()> {
    let soft = color(skin.soft, 1.0);
    let large = shape(all).1;
    let count = card.rows.len() as f32;
    let (center, radius, room) = if large {
        // The globe takes what the cities leave.
        let under = match card.rows.len() {
            0 => 76.0,
            n => n as f32 * if n > 4 { 18.0 } else { 21.0 },
        };
        let radius = (all.h - under - 34.0) / 2.0;
        let y = all.y + all.h - under - 9.0;
        let room = Rect {
            x: all.x + PAD_X,
            y,
            w: all.w - 2.0 * PAD_X,
            h: under,
        };
        ((all.x + all.w / 2.0, all.y + 13.0 + radius), radius, room)
    } else {
        let x = all.x + 112.0;
        let room = Rect {
            x,
            y: all.y + 12.0,
            w: all.x + all.w - PAD_X - x,
            h: all.h - 24.0,
        };
        ((all.x + 57.0, all.y + 56.0), 41.0, room)
    };
    draw_globe(c, center, radius, globe, skin)?;
    if !card.rows.is_empty() {
        // Those of a few cities stand in the middle.
        let pitch = (room.h / count).min(21.5);
        let top = room.y + (room.h - pitch * count) / 2.0;
        for (i, row) in card.rows.iter().enumerate() {
            let y = top + i as f32 * pitch;
            let value = Line::new(14.0, TEXT).align(Align::Right);
            value.draw(c, &row.value, room.x, y, room.w);
            let left = room.w - c.measure(&row.value, f32::MAX, &style(14.0, TEXT)).0 - 8.0;
            let name = Line::new(14.0, soft).fit(c, &row.label, left);
            name.draw(c, &row.label, room.x, y, left + 2.0);
        }
        return Ok(());
    }
    // One city alone.
    let align = if large { Align::Center } else { Align::Left };
    let y = room.y + (room.h - 74.0) / 2.0;
    let line = |size, tone| Line::new(size, tone).align(align);
    let title = line(14.0, TEXT).bold();
    title.draw(c, &card.title, room.x, y - 1.0, room.w);
    line(30.0, TEXT).draw(c, &card.value, room.x, y + 15.0, room.w);
    let detail = line(12.0, soft).fit(c, &card.detail, room.w);
    detail.draw(c, &card.detail, room.x, y + 56.0, room.w);
    Ok(())
}

// ---- The cube ----

pub fn cube(c: &Canvas, all: Rect, faces: &[Arc<Picture>], (yaw, pitch): (f32, f32)) -> Result<()> {
    let side = all.w.min(all.h) * 0.57;
    let center = (all.x + all.w / 2.0, all.y + all.h / 2.0);
    let place = |(x, y): Point| (center.0 + x * side, center.1 + y * side);
    for face in faces_of(yaw, pitch) {
        let Some(picture) = faces.get(face.index % faces.len().max(1)) else {
            continue;
        };
        let [a, b, d] = face.corners.map(place);
        // The middle of the picture, as a square.
        let side = picture.w.min(picture.h);
        let brush = picture_brush(c, picture, (side, side))?;
        let short = side.max(1) as f32;
        let (right, down) = (
            ((b.0 - a.0) / short, (b.1 - a.1) / short),
            ((d.0 - a.0) / short, (d.1 - a.1) / short),
        );
        let turned = Matrix3x2 {
            m11: right.0,
            m12: right.1,
            m21: down.0,
            m22: down.1,
            m31: a.0,
            m32: a.1,
        };
        let corners = [a, b, (b.0 + d.0 - a.0, b.1 + d.1 - a.1), d];
        unsafe { brush.SetTransform(&turned) };
        polygon(c, &corners, &windows::core::Interface::cast(&brush)?)?;
        let dark = color(0x000000, (1.0 - face.light) * 0.45);
        let shade = linear(c, (0.0, 0.0), (1.0, 0.0), &[(0.0, dark), (1.0, dark)])?;
        polygon(c, &corners, &shade)?;
        let edge = [corners[0], corners[1], corners[2], corners[3], corners[0]];
        stroke(c, &edge, 1.0, c.paint(color(0xffffff, 0.25)));
    }
    Ok(())
}

// ---- Under the song ----

pub fn song_controls(c: &Canvas, all: Rect, playing: bool) {
    use crate::icons::{PAUSE, PLAY, SKIP_BACK, SKIP_FORWARD};
    let names = [SKIP_BACK, if playing { PAUSE } else { PLAY }, SKIP_FORWARD];
    for (i, (r, name)) in super::song_buttons(all.w, all.h)
        .into_iter()
        .zip(names)
        .enumerate()
    {
        let r = Rect {
            x: all.x + r.x,
            y: all.y + r.y,
            ..r
        };
        if i == 1 {
            c.fill(r, r.h / 2.0, color(0xffffff, 0.16));
        }
        let icon = Text {
            font: Font::Icon,
            align: Align::Center,
            ..style(r.h * 0.6, TEXT)
        };
        c.text(name, r, &icon);
    }
}

/// A block for each thing left, then how many more there are.
pub fn blocks(c: &Canvas, r: Rect, left: usize, skin: &Skin) -> Result<()> {
    const MOST: usize = 6;
    let (side, step) = (9.0, 12.0);
    let count = left.min(MOST);
    let mut r = r;
    if left > MOST {
        let more = format!("+{}", left - MOST);
        let line = Line::new(12.0, color(skin.soft, 1.0)).align(Align::Right);
        line.draw(c, &more, r.x, r.y + (r.h - 12.0 * 1.35) / 2.0, r.w);
        r.w -= c.measure(&more, r.w, &style(12.0, TEXT)).0 + 6.0;
    }
    for i in 0..count {
        let block = Rect {
            x: r.x + r.w - (count - i) as f32 * step + step - side,
            y: r.y + (r.h - side) / 2.0,
            w: side,
            h: side,
        };
        pill_of(c, block, 2.5, &shine(c, skin, block, 1.0)?);
    }
    Ok(())
}
