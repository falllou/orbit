//! Paints a `View` in any room: a widget of the desktop, or one line in a bar.

use super::art;
use super::chrome;
use super::clock::{Face, Style};
use super::scenes;
use super::skin::Skin;
use super::{Art, Card, KEYS_FROM, PAD, Picture, Row, TASK, TOP, View, keys, tasks_shown};
use crate::fonts::{self, Font};
use crate::logic::Rect;
use crate::panel::{Align, Canvas, Color, Text, color};
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::DirectWrite::*;
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
use windows::core::{Interface, Result};
use windows_numerics::Matrix3x2;

const BACK: Color = color(0x28282a, 0.95);
const EDGE: Color = color(0xffffff, 0.1);
pub const TEXT: Color = color(0xf5f3ee, 1.0);
pub const PAD_X: f32 = PAD;
pub const TRACK: Color = color(0xffffff, 0.12);
const RADIUS: f32 = 22.0;
/// From one row to the next.
const ROW: f32 = 21.5;
/// Under this height, only one line of text is shown.
const BAND: f32 = 70.0;
const CREDIT: f32 = 14.0;

pub fn style(size: f32, color: Color) -> Text {
    Text {
        size,
        color,
        ..Default::default()
    }
}

/// What a drawing lacks is worth a line in the log, not stopping for.
fn tried(drawn: Result<()>) {
    if let Err(e) = drawn {
        crate::log(&format!("widget drawing: {e}"));
    }
}

/// The background of a widget of the desktop. A bar has its own.
pub fn back(c: &Canvas, r: Rect, view: &View, skin: &Skin) {
    if matches!(
        view,
        View::Card(Card { clock: Some(_), .. }) | View::Text { chrome: true, .. }
    ) {
        // Nothing to see, but the pointer goes through a pixel that is wholly clear.
        c.fill(r, RADIUS, color(0x000000, 1.5 / 255.0));
        return;
    }
    if *skin != Skin::PLAIN {
        return tried(art::ground(c, r, RADIUS, skin));
    }
    c.fill(r, RADIUS, BACK);
    let edge = Rect {
        x: r.x + 0.5,
        y: r.y + 0.5,
        w: r.w - 1.0,
        h: r.h - 1.0,
    };
    c.outline(edge, RADIUS - 0.5, 1.0, EDGE);
}

/// `skin` is `PLAIN` in a bar.
pub fn draw(c: &Canvas, r: Rect, view: &View, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let inner = Rect {
        x: r.x + PAD,
        y: r.y + TOP,
        w: r.w - 2.0 * PAD,
        h: r.h - 2.0 * TOP,
    };
    match view {
        View::Card(card) if card.ring.is_some() && !matches!(card.art, Art::Care(_)) => {
            draw_ring(c, r, card, skin);
        }
        View::Card(card) if r.h < BAND => {
            let value = format!("{} {}", card.value, card.unit);
            band(c, r, value.trim_end(), &card.detail, skin);
        }
        View::Card(Card { clock: Some(f), .. }) => draw_clock(c, r, f),
        View::Card(card) => match &card.art {
            Art::Weather(now) => tried(art::weather(c, r, card, now, skin)),
            Art::Rings if !card.rows.is_empty() => {
                tried(art::rings(c, r, &card.title, &card.rows, skin));
            }
            Art::Day(day) => tried(art::day(c, r, card, day, skin)),
            Art::Month(month) => tried(art::month(c, r, card, month, skin)),
            Art::Network(bars) => tried(art::network(c, r, card, *bars, skin)),
            Art::Care(said) => tried(scenes::care(c, r, card, said, skin)),
            Art::Cores(loads) => tried(scenes::cores(c, r, card, loads, skin)),
            Art::Moon(phase) => tried(scenes::moon_card(c, r, card, *phase, skin)),
            Art::SunPath(path) => tried(scenes::sun_path(c, r, card, path, skin)),
            Art::Wind { turn, from } => tried(scenes::wind(c, r, card, (*turn, *from), skin)),
            Art::Flip(flip) => tried(scenes::flip(c, r, card, flip, skin)),
            Art::Knob(part) => tried(scenes::volume(c, r, card, *part, skin)),
            Art::Scene(sky) => tried(scenes::scene(c, r, card, sky, skin)),
            Art::Globe(globe) => tried(scenes::globe(c, r, card, globe, skin)),
            Art::Rings | Art::None => draw_card(c, r, inner, card, skin),
        },
        View::Dial { hour, minute, .. } if r.h < BAND => dial(c, r, *hour, *minute, skin),
        View::Dial {
            hour,
            minute,
            second,
            day,
            date,
        } => tried(art::dial(
            c,
            r,
            (*hour, *minute, *second),
            (day, date),
            skin,
        )),
        View::Music(song) if r.h < BAND => band(c, r, &song.title, &song.artist, skin),
        View::Music(song) => tried(art::song(c, r, song, skin)),
        View::Spectrum(levels) => {
            let high = inner.h.min(110.0);
            let middle = Rect {
                y: r.y + (r.h - high) / 2.0,
                h: high,
                ..inner
            };
            tried(art::waves(c, middle, levels, skin));
        }
        View::Tasks { tasks, .. } if r.h < BAND => {
            let left = tasks.iter().filter(|t| !t.0);
            let next = left.clone().next().map_or("", |t| &t.1);
            band(c, r, &left.count().to_string(), next, skin);
        }
        View::Tasks { tasks, first, add } => {
            let shown = tasks.iter().skip(*first).take(tasks_shown(r.h));
            for (i, (done, task)) in shown.enumerate() {
                let line = Rect {
                    y: inner.y + i as f32 * TASK,
                    h: TASK,
                    ..inner
                };
                draw_task(c, line, *done, task, skin);
            }
            let last = Rect {
                y: inner.y + tasks_shown(r.h) as f32 * TASK,
                h: TASK,
                ..inner
            };
            c.text(add, last, &style(13.0, soft));
            let left = tasks.iter().filter(|t| !t.0).count();
            if r.w > 200.0 {
                tried(scenes::blocks(c, last, left, skin));
            }
        }
        View::Picture { picture, title, .. } if r.h < BAND && title.is_empty() => {
            // Whole, in the middle.
            let (w, h) = (picture.w.max(1) as f32, picture.h.max(1) as f32);
            let scale = (r.w / w).min((r.h - 8.0) / h);
            let place = Rect {
                x: r.x + (r.w - w * scale) / 2.0,
                y: r.y + (r.h - h * scale) / 2.0,
                w: w * scale,
                h: h * scale,
            };
            if let Err(e) = fill_picture(c, place, 5.0, picture) {
                crate::log(&format!("widget picture: {e}"));
            }
        }
        View::Cube { faces, turn } => tried(scenes::cube(c, r, faces, *turn)),
        View::Picture { title, detail, .. } if r.h < BAND => band(c, r, title, detail, skin),
        View::Picture {
            picture,
            title,
            detail,
        } => draw_picture(c, r, picture, title, detail, soft),
        View::Text { text, .. } if r.h < BAND => c.text(text, r, &style(14.0, TEXT)),
        View::Text { text, big, chrome } => draw_text(c, inner, text, *big, *chrome),
        View::Calculator { expression, result } if r.h < BAND => {
            band(c, r, result, expression, skin)
        }
        View::Calculator { expression, result } => {
            let right = Text {
                align: Align::Right,
                ..style(14.0, soft)
            };
            // The end is what is being typed: the start goes out first.
            let mut shown = expression.as_str();
            while c.measure(shown, f32::MAX, &right).0 > inner.w && shown.len() > 1 {
                shown = &shown[shown.char_indices().nth(1).map_or(0, |c| c.0)..];
            }
            c.text(shown, Rect { h: 18.0, ..inner }, &right);
            let mut big = Text {
                bold: true,
                ..right
            };
            (big.size, big.color) = (28.0, TEXT);
            let w = c.measure(result, f32::MAX, &big).0;
            big.size *= (inner.w / w.max(1.0)).min(1.0);
            let place = Rect {
                y: inner.y + 18.0,
                h: 34.0,
                ..inner
            };
            c.text(result, place, &big);
            if r.h > KEYS_FROM {
                let center = Text {
                    align: Align::Center,
                    ..style(15.0, TEXT)
                };
                for (key, place) in keys(r.w, r.h) {
                    let place = Rect {
                        x: r.x + place.x,
                        y: r.y + place.y,
                        ..place
                    };
                    c.fill(place, 10.0, TRACK);
                    c.text(key, place, &center);
                }
            }
        }
    }
}

fn band(c: &Canvas, r: Rect, value: &str, detail: &str, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let bold = Text {
        bold: true,
        ..style(14.0, TEXT)
    };
    let w = c.measure(value, r.w, &bold).0.min(r.w);
    c.text(value, Rect { w, ..r }, &bold);
    let left = Rect {
        x: r.x + w + 8.0,
        w: (r.w - w - 8.0).max(0.0),
        ..r
    };
    c.text(detail, left, &style(12.0, soft));
}

/// The place of the credit, to open its page when clicked.
pub fn credit_rect(r: Rect) -> Rect {
    Rect {
        x: r.x + PAD,
        y: r.y + r.h - CREDIT - 5.0,
        w: r.w - PAD - 8.0,
        h: CREDIT,
    }
}

fn draw_card(c: &Canvas, all: Rect, r: Rect, card: &Card, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let mut bottom = r.y + r.h;
    if !card.credit.is_empty() {
        c.text(card.credit, credit_rect(all), &style(10.0, soft));
        bottom = credit_rect(all).y;
    }
    let wide = r.w > 200.0;
    let bold = |size| Text {
        bold: true,
        ..style(size, TEXT)
    };
    let nothing_under = card.rows.is_empty() && card.history.is_empty() && card.days.is_empty();
    let mut y = r.y;
    if r.h > 150.0 && nothing_under && !card.value.is_empty() {
        // Alone in a large card, the value fills it.
        c.text(&card.title, Rect { h: 18.0, ..r }, &bold(15.0));
        let under = Rect {
            y: bottom - 20.0,
            h: 18.0,
            ..r
        };
        c.text(&card.detail, under, &style(14.0, soft));
        let mut big = style(92.0, TEXT);
        let w = c.measure(&card.value, f32::MAX, &big).0;
        big.size *= (r.w / w.max(1.0)).min(1.0);
        c.text(
            &card.value,
            Rect {
                h: bottom - r.y,
                ..r
            },
            &big,
        );
        return;
    }
    if wide && !card.value.is_empty() {
        // The value on the left, what it is on the right.
        if nothing_under {
            y += (bottom - r.y - 44.0) / 2.0;
        }
        let words = [(&card.title, bold(15.0)), (&card.detail, style(13.0, soft))];
        let widest = words.iter().map(|(t, s)| c.measure(t, f32::MAX, s).0);
        let right = widest.fold(0.0, f32::max).min(r.w * 0.6);
        let unit = style(17.0, soft);
        let unit_w = match card.unit {
            "" => 0.0,
            text => c.measure(text, f32::MAX, &unit).0 + 8.0,
        };
        let mut big = style(46.0, TEXT);
        let room = r.w - right - 14.0 - unit_w;
        let w = c.measure(&card.value, f32::MAX, &big).0;
        big.size *= (room / w.max(1.0)).clamp(0.4, 1.0);
        let w = (w * big.size / 46.0).min(room);
        let head = Rect { y, h: 40.0, ..r };
        // A little more than measured, or rounding could cut the last letter.
        c.text(&card.value, Rect { w: w + 1.0, ..head }, &big);
        let after = Rect {
            x: r.x + w + 8.0,
            y: y + 8.0,
            w: unit_w,
            h: 32.0,
        };
        c.text(card.unit, after, &unit);
        let mut line = Rect {
            x: r.x + r.w - right - 1.0,
            y: y - 1.0,
            w: right + 1.0,
            h: 20.0,
        };
        // One text alone stands in the middle of the value.
        if card.title.is_empty() || card.detail.is_empty() {
            line.y += 11.0;
        }
        for (text, mut style) in words {
            if text.is_empty() {
                continue;
            }
            style.align = Align::Right;
            c.text(text, line, &style);
            line.y += 22.0;
        }
        y += 48.0;
    } else {
        let beside = wide && !card.title.is_empty() && !card.rows.is_empty();
        if !card.title.is_empty() {
            let line = Rect { y, h: 18.0, ..r };
            c.text(&card.title, line, &bold(14.0));
            if beside {
                let right = Text {
                    align: Align::Right,
                    ..style(13.0, soft)
                };
                let w = c.measure(&card.title, r.w, &bold(14.0)).0 + 10.0;
                let line = Rect {
                    x: r.x + w,
                    w: r.w - w,
                    ..line
                };
                c.text(&card.detail, line, &right);
            }
            y += 22.0;
        }
        if !card.value.is_empty() {
            let mut big = style(33.0, TEXT);
            let value = format!("{} {}", card.value, card.unit);
            let w = c.measure(&value, f32::MAX, &big).0;
            big.size *= (r.w / w.max(1.0)).clamp(0.4, 1.0);
            c.text(value.trim_end(), Rect { y, h: 32.0, ..r }, &big);
            y += 35.0;
        }
        if !card.detail.is_empty() && !beside {
            let mut wrap = Text {
                wrap: true,
                ..style(13.0, soft)
            };
            if card.title.is_empty() && card.value.is_empty() {
                // A word or two, alone.
                wrap.align = Align::Center;
                let h = c.measure(&card.detail, r.w, &wrap).1.min(r.h);
                y += (r.h - h) / 2.0;
            }
            // Whole lines only. A single one ends with an ellipsis.
            let line = c.measure("A", r.w, &wrap).1.max(1.0);
            let lines = ((bottom + 4.0 - y) / line).floor().max(1.0);
            wrap.wrap = lines > 1.0;
            let h = c.measure(&card.detail, r.w, &wrap).1.min(lines * line);
            c.text(&card.detail, Rect { y, h, ..r }, &wrap);
            y += h + 6.0;
        }
    }
    draw_history(
        c,
        Rect {
            y,
            h: bottom - y,
            ..r
        },
        &card.history,
        skin,
    );
    draw_days(
        c,
        Rect {
            y,
            h: bottom - y,
            ..r
        },
        &card.days,
        skin,
    );
    draw_rows(
        c,
        Rect {
            y,
            h: bottom - y,
            ..r
        },
        &card.rows,
        skin,
    );
}

/// Small bars, each as high as its number against the highest one.
fn draw_history(c: &Canvas, r: Rect, history: &[Option<u32>], skin: &Skin) {
    const COUNT: usize = super::live::PINGS;
    const LOW: f32 = 2.5;
    // A short wait stays low, or a steady line would look rough.
    let highest = history.iter().flatten().max().map_or(40, |m| *m.max(&40));
    let step = (r.w + 1.0) / COUNT as f32;
    let high = r.h.min(24.0);
    for i in 0..if history.is_empty() { 0 } else { COUNT } {
        let known = (i + history.len()).checked_sub(COUNT);
        let (h, color) = match known.map(|k| history[k]) {
            None => (LOW, TRACK),
            // Lost: as high as the room, but dark.
            Some(None) => (high, TRACK),
            Some(Some(ms)) => (
                (high * ms as f32 / highest as f32 * 0.8).max(LOW),
                if *skin == Skin::PLAIN {
                    color(0x9a9893, 1.0)
                } else {
                    color(skin.to, 1.0)
                },
            ),
        };
        let bar = Rect {
            x: r.x + i as f32 * step,
            y: r.y + r.h - h,
            w: step - 1.0,
            h,
        };
        c.fill(bar, 1.0, color);
    }
}

/// Squares, as large as the room lets them, read as a text is: line after line.
fn draw_days(c: &Canvas, r: Rect, days: &[u32], skin: &Skin) {
    let side = |rows: usize| (r.w / days.len().div_ceil(rows) as f32).min(r.h / rows as f32);
    let Some(rows) = (1..=6).max_by(|a, b| side(*a).total_cmp(&side(*b))) else {
        return;
    };
    let (columns, side) = (days.len().div_ceil(rows), side(rows).min(26.0));
    // The count alone says it when they would be too small to see.
    if days.is_empty() || side < 7.0 {
        return;
    }
    let most = days.iter().max().map_or(1, |m| *m.max(&1)) as f32;
    for (i, count) in days.iter().enumerate() {
        let square = Rect {
            x: r.x + (i % columns) as f32 * side,
            y: r.y + (i / columns) as f32 * side,
            w: side - 2.0,
            h: side - 2.0,
        };
        let color = match count {
            0 => TRACK,
            n => Color {
                a: 0.35 + 0.65 * *n as f32 / most,
                ..color(skin.from, 1.0)
            },
        };
        c.fill(square, side * 0.2, color);
    }
}

/// As many as there is room for: in one column with bars, in two without when low and wide.
pub(super) fn draw_rows(c: &Canvas, r: Rect, rows: &[Row], skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    if r.h < 14.0 {
        return;
    }
    // A few rows alone in a large one are written larger.
    let roomy = r.h > 130.0 && rows.len() <= 4 && rows.iter().all(|r| r.gauge.is_none());
    let label = style(if roomy { 17.0 } else { 14.0 }, soft);
    let value = Text {
        align: Align::Right,
        ..style(
            match r.w > 120.0 {
                _ if roomy => 17.0,
                true => 14.0,
                false => 12.0,
            },
            TEXT,
        )
    };
    let widest = |texts: &mut dyn Iterator<Item = &String>, style| {
        let widths = texts.map(|t| c.measure(t, f32::MAX, style).0);
        widths.fold(0.0, f32::max).ceil()
    };
    let gauges = rows.iter().any(|r| r.gauge.is_some());
    let labels = widest(&mut rows.iter().map(|r| &r.label), &label);
    let values = widest(&mut rows.iter().map(|r| &r.value), &value);
    // A long value would leave no room for its label in half the width.
    let columns = if !gauges && r.w > 200.0 && r.h < 100.0 && values < 76.0 {
        2
    } else {
        1
    };
    // Beside the label, or under it when that would be too short to read.
    let bar_w = r.w - labels - values - 28.0;
    // What is under the last one may go: more of it below a bar.
    let slack = if gauges { 6.0 } else { 4.0 };
    let fits = |pitch: f32| rows.len() as f32 * pitch <= r.h + slack;
    let under = gauges && (bar_w < 40.0 || fits(34.0));
    let pitch = if roomy {
        (r.h / rows.len().max(1) as f32).min(44.0)
    } else if under && fits(34.0) {
        34.0f32.max((r.h / rows.len().max(1) as f32).min(if r.h > 150.0 { 64.0 } else { 46.0 }))
    } else if under && fits(28.0) {
        28.0
    } else {
        (r.h / rows.len().div_ceil(columns).max(1) as f32).clamp(18.0, ROW)
    };
    let shown = (((r.h + slack) / pitch) as usize).max(1) * columns;
    let used = rows.len().min(shown).div_ceil(columns) as f32 * pitch;
    let mut top = r.y;
    // Rows alone are in the middle.
    if r.h - used > 0.0 && (gauges || roomy) {
        top += (r.h - used) / 2.0;
    }
    let gap = 20.0;
    let w = (r.w - gap * (columns - 1) as f32) / columns as f32;
    for (i, row) in rows.iter().take(shown).enumerate() {
        let line = Rect {
            x: r.x + (i % columns) as f32 * (w + gap),
            y: top + (i / columns) as f32 * pitch,
            w,
            h: 20.0f32.min(pitch),
        };
        c.text(&row.value, line, &value);
        let taken = c.measure(&row.value, w, &value).0;
        let left = Rect {
            w: (w - taken - 4.0).max(0.0),
            ..line
        };
        c.text(&row.label, left, &label);
        let Some(part) = row.gauge else {
            continue;
        };
        let bar = if labels + values == 0.0 {
            // Alone, across the room.
            let h = 10.0;
            let y = r.y + (r.h - h) / 2.0;
            Rect { y, h, ..line }
        } else if !under {
            Rect {
                x: r.x + labels + 14.0,
                y: line.y + line.h / 2.0 - 3.0,
                w: bar_w,
                h: 6.0,
            }
        } else if pitch >= 28.0 {
            Rect {
                y: line.y + 21.0,
                h: if pitch >= 34.0 { 7.0 } else { 4.0 },
                ..line
            }
        } else {
            continue;
        };
        tried(art::bar(c, bar, part, skin));
    }
}

/// Letters set one by one with `space` between them, in a share of their size. Capitals and digits
/// are drawn around the height `y`.
struct Spaced {
    font: Font,
    bold: bool,
    size: f32,
    space: f32,
}

impl Spaced {
    fn places(&self, c: &Canvas, text: &str) -> (Vec<(String, f32)>, f32) {
        let one = Text {
            font: self.font,
            bold: self.bold,
            ..style(self.size, TEXT)
        };
        let mut x = 0.0;
        let place = |letter: char| {
            let letter = letter.to_string();
            let at = x;
            x += c.measure(&letter, f32::MAX, &one).0 + self.space * self.size;
            (letter, at)
        };
        let all = text.chars().map(place).collect();
        (all, (x - self.space * self.size).max(1.0))
    }

    /// The size that keeps `text` in `room`.
    fn fit(mut self, c: &Canvas, text: &str, room: f32) -> Spaced {
        self.size *= (room / self.places(c, text).1).min(1.0);
        self
    }

    fn draw(&self, c: &Canvas, text: &str, x: f32, y: f32, color: Color) {
        let one = Text {
            font: self.font,
            bold: self.bold,
            ..style(self.size, color)
        };
        for (letter, at) in self.places(c, text).0 {
            let place = Rect {
                x: x + at,
                y: y - self.size,
                w: self.size * 2.0,
                h: self.size * 2.0,
            };
            c.text(&letter, place, &one);
        }
    }

    /// The same from the shape of the letters: hollow, or full in the medium weight `Text` has not.
    fn shape(
        &self,
        c: &Canvas,
        text: &str,
        (x, y): (f32, f32),
        color: Color,
        hollow: bool,
    ) -> Result<()> {
        let weight = if hollow {
            DWRITE_FONT_WEIGHT_SEMI_BOLD
        } else {
            DWRITE_FONT_WEIGHT_MEDIUM
        };
        let format = fonts::format(c.write, self.font, weight, self.size)?;
        // SAFETY: the name has the length Windows gave and its zero, and one glyph is asked for
        // one character.
        unsafe {
            let fonts = format.GetFontCollection()?;
            let mut name = vec![0; format.GetFontFamilyNameLength() as usize + 1];
            format.GetFontFamilyName(&mut name)?;
            let (mut index, mut exists) = (0, Default::default());
            let name = windows::core::PCWSTR(name.as_ptr());
            fonts.FindFamilyName(name, &mut index, &mut exists)?;
            let family = fonts.GetFontFamily(index)?;
            let (stretch, slant) = (DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL);
            let font = family.GetFirstMatchingFont(weight, stretch, slant)?;
            let face = font.CreateFontFace()?;
            let mut metrics = DWRITE_FONT_METRICS::default();
            face.GetMetrics(&mut metrics);
            let capital = metrics.capHeight as f32 / metrics.designUnitsPerEm.max(1) as f32;
            let base = y + capital * self.size / 2.0;
            let factory = c.target.GetFactory()?;
            for (letter, at) in self.places(c, text).0 {
                let code = letter.chars().next().map_or(0, u32::from);
                let mut glyph = 0;
                face.GetGlyphIndices(&code, 1, &mut glyph)?;
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                let simple: ID2D1SimplifiedGeometrySink = sink.cast()?;
                face.GetGlyphRunOutline(self.size, &glyph, None, None, 1, false, false, &simple)?;
                sink.Close()?;
                let place = Matrix3x2::translation(x + at, base);
                let path = factory.CreateTransformedGeometry(&path, &place)?;
                if !hollow {
                    c.target.FillGeometry(&path, c.paint(color), None);
                    continue;
                }
                let width = (self.size * 0.02).max(1.0);
                let round = D2D1_STROKE_STYLE_PROPERTIES {
                    lineJoin: D2D1_LINE_JOIN_ROUND,
                    miterLimit: 1.0,
                    ..Default::default()
                };
                let stroke = factory.CreateStrokeStyle(&round, None)?;
                c.target.DrawGeometry(&path, c.paint(color), width, &stroke);
            }
        }
        Ok(())
    }
}

fn draw_clock(c: &Canvas, r: Rect, face: &Face) {
    // Measures are those of the middle size.
    let k = r.h / 200.0;
    let full = color(face.look.rgb, 1.0);
    let soft = color(face.look.rgb, 0.74);
    let room = r.w - 12.0 * k;
    let y = |at: f32| r.y + at * k;
    let middle = |s: &Spaced, text: &str| r.x + (r.w - s.places(c, text).1) / 2.0;
    let big = |size: f32, space| Spaced {
        font: Font::Text,
        bold: true,
        size: size * k,
        space,
    };
    let small = |size: f32| Spaced {
        bold: false,
        ..big(size, 0.2)
    };
    // Plain letters take their place when a shape cannot be had.
    let shaped = |s: &Spaced, text: &str, at, hollow| {
        s.shape(c, text, at, full, hollow)
            .inspect_err(|e| crate::log(&format!("clock: {e}")))
            .is_ok()
    };
    match face.look.style {
        Style::Mono => {
            let digits = Spaced {
                font: Font::Mono,
                bold: false,
                ..big(160.0, 0.0)
            };
            let x = middle(&digits, &face.time);
            if !shaped(&digits, &face.time, (x, y(72.0)), false) {
                digits.draw(c, &face.time, x, y(72.0), full);
            }
            let date = format!("{} · {}", face.weekday, face.date);
            let line = small(30.0).fit(c, &date, room);
            line.draw(c, &date, middle(&line, &date), y(174.0), soft);
        }
        Style::Classic | Style::Outline => {
            let word = big(118.0, 0.16).fit(c, &face.weekday, room);
            let x = middle(&word, &face.weekday);
            let hollow = face.look.style == Style::Outline;
            if !hollow || !shaped(&word, &face.weekday, (x, y(82.0)), true) {
                word.draw(c, &face.weekday, x, y(82.0), full);
            }
            let line = format!("{} · {}", face.date, face.time);
            let under = small(30.0).fit(c, &line, room);
            under.draw(c, &line, middle(&under, &line), y(168.0), soft);
        }
        Style::Day => {
            let number = big(232.0, -0.02);
            let number_w = number.places(c, &face.day).1;
            let gap = 34.0 * k;
            let left = room - number_w - gap;
            let lines = [
                (big(50.0, 0.06), &face.weekday, 45.0, full),
                (small(32.0), &face.month, 103.0, soft),
                (small(32.0), &face.time, 158.0, soft),
            ];
            let lines = lines.map(|(s, text, at, color)| (s.fit(c, text, left), text, at, color));
            let widths = lines.iter().map(|l| l.0.places(c, l.1).1);
            let all = number_w + gap + widths.fold(0.0, f32::max);
            let x = r.x + (r.w - all) / 2.0;
            number.draw(c, &face.day, x, y(100.0), full);
            for (line, text, at, color) in lines {
                line.draw(c, text, x + number_w + gap, y(at), color);
            }
        }
        Style::Stacked => {
            let lines = [
                (&face.weekday, 34.0, full),
                (&face.date, 100.0, soft),
                (&face.time, 166.0, full),
            ];
            for (text, at, color) in lines {
                let line = big(58.0, 0.02).fit(c, text, room);
                line.draw(c, text, r.x + 6.0 * k, y(at), color);
            }
        }
    }
}

fn draw_picture(c: &Canvas, r: Rect, picture: &Picture, title: &str, detail: &str, soft: Color) {
    // Beside the picture when there is room, over it otherwise.
    let beside = !title.is_empty() && r.w > 1.5 * r.h;
    let place = if beside {
        Rect {
            x: r.x + PAD,
            y: r.y + TOP,
            w: r.h - 2.0 * TOP,
            h: r.h - 2.0 * TOP,
        }
    } else {
        r
    };
    let radius = if beside { 12.0 } else { RADIUS };
    if let Err(e) = fill_picture(c, place, radius, picture) {
        crate::log(&format!("widget picture: {e}"));
    }
    if title.is_empty() {
        return;
    }
    let text = if beside {
        Rect {
            x: place.x + place.w + PAD,
            y: r.y + r.h / 2.0 - 24.0,
            w: r.w - place.w - 3.0 * PAD,
            h: 48.0,
        }
    } else {
        let text = Rect {
            x: r.x + PAD,
            y: r.y + r.h - 54.0,
            w: r.w - 2.0 * PAD,
            h: 48.0,
        };
        // Any picture may be behind: the texts bring their own background.
        let behind = Rect {
            x: r.x + 6.0,
            y: text.y,
            w: r.w - 12.0,
            h: 48.0,
        };
        c.fill(behind, 16.0, BACK);
        text
    };
    let bold = Text {
        bold: true,
        ..style(14.0, TEXT)
    };
    c.text(title, Rect { h: 26.0, ..text }, &bold);
    let under = Rect {
        y: text.y + 23.0,
        h: 20.0,
        ..text
    };
    c.text(detail, under, &style(12.0, soft));
}

/// The middle of a picture, `w` by `h`.
pub(super) fn picture_brush(
    c: &Canvas,
    picture: &Picture,
    (w, h): (u32, u32),
) -> Result<ID2D1BitmapBrush> {
    let (width, height) = (w.min(picture.w), h.min(picture.h));
    let size = D2D_SIZE_U { width, height };
    let (left, top) = ((picture.w - width) / 2, (picture.h - height) / 2);
    let first = (top as usize * picture.w as usize + left as usize) * 4;
    let format = D2D1_BITMAP_PROPERTIES {
        pixelFormat: D2D1_PIXEL_FORMAT {
            format: DXGI_FORMAT_B8G8R8A8_UNORM,
            alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
        },
        dpiX: 96.0,
        dpiY: 96.0,
    };
    // SAFETY: the worker made one line of `picture.w` pixels of four bytes for each of its lines, and
    // this part stays inside.
    unsafe {
        let pixels = picture.pixels.as_ptr().add(first).cast();
        let bitmap = c
            .target
            .CreateBitmap(size, Some(pixels), picture.w * 4, &format)?;
        c.target.CreateBitmapBrush(&bitmap, None, None)
    }
}

/// Fills `r` without distortion: what is too long is cut.
pub fn fill_picture(c: &Canvas, r: Rect, radius: f32, picture: &Picture) -> Result<()> {
    let (w, h) = (picture.w as f32, picture.h as f32);
    let scale = (r.w / w).max(r.h / h);
    let shape = D2D1_ROUNDED_RECT {
        rect: D2D_RECT_F {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        },
        radiusX: radius,
        radiusY: radius,
    };
    let place = Matrix3x2 {
        m11: scale,
        m12: 0.0,
        m21: 0.0,
        m22: scale,
        m31: r.x + (r.w - w * scale) / 2.0,
        m32: r.y + (r.h - h * scale) / 2.0,
    };
    let brush = picture_brush(c, picture, (picture.w, picture.h))?;
    unsafe {
        brush.SetTransform(&place);
        c.target.FillRoundedRectangle(&shape, &brush);
    }
    Ok(())
}

fn draw_task(c: &Canvas, r: Rect, done: bool, task: &str, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let center = (r.x + 8.0, r.y + r.h / 2.0);
    let ring = Rect {
        x: center.0 - 7.0,
        y: center.1 - 7.0,
        w: 14.0,
        h: 14.0,
    };
    if done {
        c.circle(center, 7.0, color(skin.from, 1.0));
        let (x, y) = center;
        c.line((x - 3.0, y), (x - 1.0, y + 3.0), 1.5, BACK);
        c.line((x - 1.0, y + 3.0), (x + 3.5, y - 3.0), 1.5, BACK);
    } else {
        c.outline(ring, 7.0, 1.5, soft);
    }
    let place = Rect {
        x: r.x + 24.0,
        w: r.w - 24.0,
        ..r
    };
    c.text(task, place, &style(14.0, if done { soft } else { TEXT }));
}

// shortcut: a note longer than its widget is cut, and read whole in its editor, add scrolling here
// if users ask
fn draw_text(c: &Canvas, r: Rect, text: &str, big: bool, chrome: bool) {
    let mut wrap = Text {
        wrap: true,
        bold: big,
        ..style(14.0, TEXT)
    };
    if !big {
        c.text(text, r, &wrap);
        return;
    }
    wrap.align = Align::Center;
    let mut h = 0.0;
    for size in [56.0, 44.0, 34.0, 26.0, 20.0, 15.0] {
        wrap.size = size;
        h = c.measure(text, r.w, &wrap).1;
        // A word is never cut in two.
        let mut words = text.split_whitespace();
        if h <= r.h && words.all(|w| c.measure(w, f32::MAX, &wrap).0 <= r.w) {
            break;
        }
    }
    let y = r.y + ((r.h - h) / 2.0).max(0.0);
    let place = Rect {
        y,
        h: h.min(r.h),
        ..r
    };
    let drawn = chrome
        && chrome::draw(c, text, place, &wrap)
            .inspect_err(|e| crate::log(&format!("chrome text: {e}")))
            .is_ok();
    if !drawn {
        c.text(text, place, &wrap);
    }
}

/// The value inside a ring, and what it is under it, or on its right in a wide room.
fn draw_ring(c: &Canvas, r: Rect, card: &Card, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let (part, tone) = card.ring.unwrap_or_default();
    // The colour tells how much is left: the same on every ground.
    let (from, to) = match tone {
        0 => (skin.from, skin.to),
        _ => (tone, tone),
    };
    let ring = |center, radius: f32, width: f32| {
        tried(art::ring(
            c,
            center,
            radius,
            part,
            width,
            &Skin { from, to, ..*skin },
        ));
    };
    let line = |text: &str, x: f32, y: f32, w: f32, size: f32, bold, align| {
        let (h, color) = (size * 1.4, if bold { TEXT } else { soft });
        let style = Text {
            bold,
            align,
            ..style(size, color)
        };
        c.text(text, Rect { x, y, w, h }, &style);
    };
    // In the middle of the ring.
    let inside = |center: (f32, f32), radius: f32, text: &str| {
        let mut big = Text {
            bold: r.h < BAND,
            align: Align::Center,
            ..style(radius * 0.62, TEXT)
        };
        let room = radius * 1.35;
        let w = c.measure(text, f32::MAX, &big).0;
        big.size *= (room / w.max(1.0)).min(1.0);
        let place = Rect {
            x: center.0 - radius,
            y: center.1 - radius,
            w: 2.0 * radius,
            h: 2.0 * radius,
        };
        c.text(text, place, &big);
    };
    let middle = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let name = match card.unit {
        "" => card.title.clone(),
        unit => format!("{} · {unit}", card.title),
    };
    if r.h < BAND {
        if r.w < BAND {
            // A narrow bar: the figure alone.
            let radius = r.w.min(r.h) / 2.0 - 3.0;
            ring(middle, radius, 3.0);
            return inside(middle, radius, card.value.trim_end_matches(" %"));
        }
        let radius = (r.h / 2.0 - 6.0).min(11.0);
        ring((r.x + radius + 2.0, middle.1), radius, 4.0);
        let x = r.x + 2.0 * radius + 12.0;
        let w = r.x + r.w - x;
        line(&card.value, x, middle.1 - 17.0, w, 13.0, true, Align::Left);
        return line(&name, x, middle.1 + 1.0, w, 10.5, false, Align::Left);
    }
    if r.w > 200.0 && r.h < 150.0 {
        let radius = r.h / 2.0 - 18.0;
        let center = (r.x + r.h / 2.0 + 2.0, middle.1);
        ring(center, radius, 8.0);
        inside(center, radius, &card.value);
        let x = center.0 + radius + 22.0;
        let w = r.x + r.w - PAD - x;
        if !card.rows.is_empty() {
            line(&card.title, x, r.y + 18.0, w, 15.0, true, Align::Left);
            let (y, h) = (r.y + 46.0, card.rows.len() as f32 * ROW);
            return draw_rows(c, Rect { x, y, w, h }, &card.rows, skin);
        }
        let y = middle.1 - if card.detail.is_empty() { 22.0 } else { 33.0 };
        if card.unit.is_empty() {
            line(&card.title, x, y + 11.0, w, 16.0, true, Align::Left);
            return line(&card.detail, x, y + 34.0, w, 13.0, false, Align::Left);
        }
        line(&card.title, x, y, w, 16.0, true, Align::Left);
        line(card.unit, x, y + 23.0, w, 14.0, false, Align::Left);
        return line(&card.detail, x, y + 44.0, w, 13.0, false, Align::Left);
    }
    let large = r.h > 150.0;
    // The room of the words, under the ring.
    let (under, width) = match (large, card.rows.is_empty()) {
        (true, true) => (52.0, 14.0),
        (true, false) => (76.0, 12.0),
        _ => (24.0, 7.0),
    };
    let room = r.h - under - TOP;
    let radius = (room - width) / 2.0;
    let center = (middle.0, r.y + TOP + room / 2.0 - 2.0);
    ring(center, radius, width);
    inside(center, radius, &card.value);
    let (x, w) = (r.x + 8.0, r.w - 16.0);
    let y = r.y + r.h - under;
    if large {
        line(&name, x, y + 2.0, w, 15.0, true, Align::Center);
        if !card.rows.is_empty() {
            let (x, w) = (r.x + PAD, r.w - 2.0 * PAD);
            let room = Rect {
                x,
                y: y + 25.0,
                w,
                h: under - 25.0 - 8.0,
            };
            draw_rows(c, room, &card.rows, skin);
            return;
        }
        line(&card.detail, x, y + 23.0, w, 13.0, false, Align::Center);
    } else {
        line(&name, x, y, w, 12.0, false, Align::Center);
    }
}

fn dial(c: &Canvas, r: Rect, hour: f32, minute: f32, skin: &Skin) {
    let soft = color(skin.soft, 1.0);
    let radius = r.w.min(r.h) / 2.0 - (r.h * 0.07).min(TOP);
    let center = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let point = |turn: f32, length: f32| {
        let (sin, cos) = (turn * std::f32::consts::TAU).sin_cos();
        (center.0 + sin * length, center.1 - cos * length)
    };
    c.circle(center, radius, TRACK);
    for i in 0..12 {
        let turn = i as f32 / 12.0;
        let (from, color) = if i % 3 == 0 {
            (0.82, TEXT)
        } else {
            (0.88, soft)
        };
        let width = radius * 0.03;
        c.line(
            point(turn, radius * from),
            point(turn, radius * 0.95),
            width,
            color,
        );
    }
    c.line(center, point(hour, radius * 0.5), radius * 0.08, TEXT);
    c.line(center, point(minute, radius * 0.76), radius * 0.05, TEXT);
    c.circle(center, radius * 0.07, color(skin.from, 1.0));
}
