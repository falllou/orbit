//! A widget of the desktop in the height of the bar, from the same `View`: which kinds the bar
//! offers, and how each size draws them.

#[cfg(windows)]
use crate::icons;
use crate::perf::Load;
use crate::widgets::{Kind, Row, Size, View, t};

/// The picture of a kind in the bar. `None` for those the bar does not offer.
#[cfg(windows)]
pub fn picture(kind: Kind) -> Option<&'static str> {
    Some(match kind {
        // The bar already has the time, and the music with its cover.
        Kind::Clock | Kind::Dial | Kind::Flip | Kind::Cover => return None,
        // Its buttons need more room.
        Kind::Calculator => return None,
        // The note does the same.
        Kind::Text => return None,
        // Counted by the desktop, while one of them is on it.
        Kind::ScreenTime | Kind::GameTime => return None,
        Kind::World => icons::GLOBE,
        Kind::Timer => icons::TIMER,
        Kind::Countdown => icons::ALARM_CLOCK,
        Kind::Progress => icons::CIRCLE_DOT,
        Kind::Tasks => icons::CIRCLE_CHECK,
        Kind::Agenda => icons::CALENDAR_DAYS,
        Kind::Note => icons::PENCIL,
        Kind::Photos | Kind::Cube | Kind::Gif => icons::IMAGE,
        Kind::Batteries => icons::BATTERY,
        Kind::Pc => icons::CPU,
        Kind::Disk => icons::HARD_DRIVE,
        Kind::Weather => icons::CLOUD_SUN,
        Kind::Air => icons::WIND,
        Kind::Sky => icons::SUN,
        Kind::Currency => icons::REPEAT,
        Kind::Ping => icons::ACTIVITY,
        Kind::Site => icons::LINK,
        Kind::ClaudePlan => icons::SPARKLES,
        Kind::CodexPlan => icons::TERMINAL,
        Kind::GitHub => icons::LAYOUT_GRID,
        Kind::Followers => icons::USER,
        Kind::Stocks => icons::PRESENTATION,
        Kind::Month => icons::CALENDAR,
        Kind::Network => icons::ETHERNET_PORT,
        Kind::Volume => icons::VOLUME_2,
        Kind::Spectrum => icons::AUDIO_LINES,
        Kind::Bin => icons::TRASH_2,
        Kind::Performance => icons::ROCKET,
        Kind::Heat => icons::THERMOMETER,
        Kind::Cores => icons::CPU,
        Kind::Gpu => icons::GAUGE,
        Kind::Memory => icons::MEMORY_STICK,
        Kind::Crypto => icons::DATABASE,
        Kind::Scene => icons::CLOUD_SUN,
        Kind::Moon => icons::MOON,
        Kind::SunPath => icons::SUN,
        Kind::Wind => icons::WIND,
        Kind::Stopwatch => icons::CLOCK,
    })
}

/// How long a large one is along the bar, which is `flat` at the bottom of the screen.
pub fn long(kind: Kind, flat: bool) -> f32 {
    match (kind, flat) {
        (Kind::Pc, true) => 390.0,
        (Kind::Pc, false) => 36.0 + 5.0 * LINE,
        (_, true) => 240.0,
        (_, false) => 36.0 + 2.0 * LINE,
    }
}

/// From one figure to the next in a large widget of a narrow bar.
const LINE: f32 = 28.0;

/// What this PC does, one figure for each part that it can measure.
pub fn specs(load: &Load, disk: Option<f32>, fr: bool) -> Vec<Row> {
    let part = |label: &str, percent: Option<f32>| {
        percent.map(|p| Row {
            label: label.into(),
            value: format!("{:.0} %", p),
            gauge: Some(p / 100.0),
        })
    };
    let heat = load.gpu_heat.or(load.zone_heat).map(|heat| Row {
        label: t(fr, "Temp.", "Temp.").into(),
        value: format!("{heat:.0}°"),
        gauge: None,
    });
    let down = load.down.map(|down| Row {
        label: t(fr, "Réseau", "Network").into(),
        value: crate::band::speed(down, fr),
        gauge: None,
    });
    let all = [
        part("CPU", load.cpu),
        part("GPU", load.gpu),
        part(t(fr, "Mém.", "RAM"), load.ram),
        part(t(fr, "Disque", "Disk"), disk),
        heat,
        down,
    ];
    all.into_iter().flatten().collect()
}

/// The figures of a view, the one that matters most apart.
#[derive(Clone, Debug, Default, PartialEq)]
struct Brief {
    value: String,
    label: String,
    /// From 0 to 1, drawn as a ring.
    part: Option<f32>,
    /// Of the ring, when the widget has its own.
    tone: Option<u32>,
    rest: Vec<Row>,
}

/// `None` for what is a drawing.
fn brief(view: &View) -> Option<Brief> {
    let words = |value: &str, label: &str| Brief {
        value: value.into(),
        label: label.into(),
        ..Default::default()
    };
    Some(match view {
        View::Card(card) => {
            let mut rest = card.rows.clone();
            // A bar without a text is the gauge of the value.
            let bare = rest
                .iter()
                .position(|r| r.label.is_empty() && r.value.is_empty());
            let bare = bare.and_then(|i| rest.remove(i).gauge);
            if card.value.is_empty() && !rest.is_empty() {
                let first = rest.remove(0);
                return Some(Brief {
                    value: first.value,
                    label: first.label,
                    part: first.gauge.or(bare),
                    tone: None,
                    rest,
                });
            }
            // Some large cards spell the value out again as their first row.
            if rest.first().is_some_and(|r| r.value == card.value) {
                rest.remove(0);
            }
            let mut said = words(&card.value, &card.detail);
            let name = card.title.as_str();
            match card.ring {
                Some((part, tone)) => {
                    (said.part, said.tone) = (Some(part), Some(tone));
                    said.label = format!("{name} · {}", card.unit);
                }
                None => {
                    said.part = bare.or(percent(&card.value));
                    if !card.unit.is_empty() && !card.value.is_empty() {
                        said.value = format!("{} {}", card.value, card.unit);
                    }
                    if said.label.is_empty() {
                        said.label = name.into();
                    } else if rest.is_empty() && !name.is_empty() && !card.value.is_empty() {
                        said.label = format!("{} · {name}", card.detail);
                    }
                }
            }
            Brief { rest, ..said }
        }
        View::Tasks { tasks, .. } => {
            let left = tasks.iter().filter(|t| !t.0);
            let next = left.clone().next().map_or("", |t| &t.1);
            words(&left.count().to_string(), next)
        }
        View::Text { text, .. } => words("", text.lines().next().unwrap_or_default()),
        _ => return None,
    })
}

/// A value that says a share of something: "42 %", or "~42 %" when it is old.
fn percent(value: &str) -> Option<f32> {
    let number = value.trim_start_matches('~').strip_suffix('%')?.trim();
    let number: f32 = number.parse().ok()?;
    (0.0..=100.0).contains(&number).then_some(number / 100.0)
}

/// A long value on two lines, cut before its last word: "1,2 Mo/s". Two spaces are between two
/// values.
fn two(value: &str) -> (&str, &str) {
    if let Some(parts) = value.split_once("  ") {
        return parts;
    }
    match value.rsplit_once(' ') {
        Some(parts) if value.chars().count() > 6 => parts,
        _ => (value, ""),
    }
}

#[cfg(windows)]
pub use win::{Meter, draw};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{Align, Canvas, Text, color};
    use crate::panes::{stroke, turned};
    use crate::perf::{Sampler, Wanted};
    use crate::taskbar::quick::{self, EDGE, SOFT, TEXT, accent, icon, style};
    use crate::widgets::skin::Skin;
    use crate::widgets::{Card, draw as desktop};
    use std::sync::mpsc::{Sender, channel};
    use std::time::{Duration, Instant};
    use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
    use windows::core::HSTRING;

    /// Reads all the figures of this PC, each time it is asked. Some take a while: on its thread,
    /// which ends with this.
    pub struct Meter(Sender<()>);

    impl Meter {
        /// `tell` gets the figures, and the part of the disk of Windows that is used.
        pub fn start(tell: impl Fn(Load, Option<f32>) + Send + 'static) -> Meter {
            // What Windows measured since a sight older than this says nothing of now.
            const OLD: Duration = Duration::from_secs(15);
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let wanted = Wanted {
                    gpu: true,
                    heat: true,
                    network: true,
                    cores: false,
                };
                let sampler = Sampler::new(wanted)
                    .inspect_err(|e| crate::log(&format!("taskbar, figures of the PC: {e}")));
                let Ok(mut sampler) = sampler else { return };
                let mut last: Option<Instant> = None;
                while rx.recv().is_ok() {
                    if last.is_none_or(|t| t.elapsed() > OLD) {
                        sampler.read();
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    let load = sampler.read();
                    last = Some(Instant::now());
                    tell(load, disk());
                }
            });
            Meter(tx)
        }

        pub fn read(&self) {
            let _ = self.0.send(());
        }
    }

    fn disk() -> Option<f32> {
        let drive = std::env::var("SystemDrive").unwrap_or("C:".into());
        let root = HSTRING::from(format!("{drive}\\"));
        let (mut free, mut total) = (0, 0);
        unsafe { GetDiskFreeSpaceExW(&root, Some(&mut free), Some(&mut total), None) }.ok()?;
        (total > 0).then(|| 100.0 - (free as f64 / total as f64 * 100.0) as f32)
    }

    const RING: f32 = 11.0;

    /// In the place `r` of a bar, `flat` at the bottom of the screen.
    pub fn draw(c: &Canvas, r: Rect, flat: bool, kind: Kind, size: Size, view: &View, lit: bool) {
        // The cards of two of them do not touch.
        let card = Rect {
            x: r.x + 6.0,
            w: r.w - 6.0,
            ..r
        };
        if flat {
            crate::taskbar::win::draw_card(c, card, lit);
        }
        let inside = |left: f32, right: f32| Rect {
            x: card.x + left,
            w: (card.w - left - right).max(0.0),
            ..r
        };
        let sign = picture(kind).unwrap_or_default();
        match (brief(view), size) {
            (Some(b), Size::Small) if flat => small(c, inside(9.0, 8.0), &b, sign),
            (Some(b), Size::Small) => narrow(c, r, &b, sign),
            (Some(b), Size::Large) if flat => large(c, inside(12.0, 12.0), &b, sign),
            (Some(b), Size::Large) => tall(c, r, &b, sign),
            (Some(b), Size::Medium) if flat => medium(c, inside(14.0, 12.0), &b, view),
            (Some(b), Size::Medium) if b.value.is_empty() => narrow(c, r, &b, sign),
            (Some(b), Size::Medium) => {
                let room = Rect {
                    x: r.x + 3.0,
                    w: r.w - 6.0,
                    ..r
                };
                fit(c, two(&b.value).0, room, Align::Center, &bold(13.0));
            }
            (None, _) => {
                let around = if size == Size::Small { 6.0 } else { 14.0 };
                let room = if flat { inside(around, around) } else { r };
                // The waves keep room around them, which a small one does not have.
                let room = match view {
                    View::Spectrum(_) => Rect {
                        x: room.x - 14.0,
                        w: room.w + 28.0,
                        ..room
                    },
                    _ => room,
                };
                desktop::draw(c, room, view, &Skin::PLAIN);
            }
        }
    }

    /// One line, as cards are drawn where they are low.
    fn medium(c: &Canvas, r: Rect, b: &Brief, view: &View) {
        if b.value.is_empty() {
            return sentence(c, r, &b.label);
        }
        let view = in_one_line(view);
        if let View::Card(card) = &view
            && card.ring.is_none()
            && !card.value.is_empty()
        {
            let value = format!("{} {}", card.value, card.unit);
            let bold = bold(13.0);
            if c.measure(value.trim_end(), f32::MAX, &bold).0 > r.w * 0.55 {
                return lines(c, r, value.trim_end(), &card.detail, Align::Left);
            }
        }
        desktop::draw(c, r, &view, &Skin::PLAIN);
    }

    /// A list says its first line.
    fn in_one_line(view: &View) -> View {
        let mut view = view.clone();
        if let View::Card(card) = &mut view
            && card.value.is_empty()
            && let Some(row) = card.rows.first()
        {
            let (value, detail) = (row.value.clone(), row.label.clone());
            *card = Card {
                value,
                detail,
                ..std::mem::take(card)
            };
        }
        view
    }

    fn bold(size: f32) -> Text {
        Text {
            bold: true,
            ..style(size, TEXT)
        }
    }

    /// Smaller letters rather than a cut text, up to a point.
    fn fit(c: &Canvas, text: &str, r: Rect, align: Align, look: &Text) {
        let w = c.measure(text, f32::MAX, look).0 + 1.0;
        let size = look.size * (r.w / w).clamp(0.68, 1.0);
        c.text(
            text,
            r,
            &Text {
                size,
                align,
                ..*look
            },
        );
    }

    /// Two lines around the middle of `r`, or one when there is nothing under it.
    fn lines(c: &Canvas, r: Rect, value: &str, label: &str, align: Align) {
        if label.is_empty() {
            return fit(c, value, r, align, &bold(13.0));
        }
        let middle = r.y + r.h / 2.0;
        let line = |y: f32, h: f32| Rect {
            y: middle + y,
            h,
            ..r
        };
        fit(c, value, line(-15.5, 17.0), align, &bold(12.5));
        let under = Text {
            align,
            ..style(10.5, SOFT)
        };
        c.text(label, line(0.5, 14.0), &under);
    }

    /// The ring of the figure around the picture of the widget, or the picture alone.
    fn mark(c: &Canvas, (x, y): (f32, f32), b: &Brief, sign: &str, size: f32) {
        let around = Rect {
            x: x - RING,
            y: y - RING,
            w: 2.0 * RING,
            h: 2.0 * RING,
        };
        let Some(part) = b.part else {
            return icon(c, sign, around, size, SOFT);
        };
        ring(c, (x, y), RING, part, b.tone);
        icon(c, sign, around, 10.0, SOFT);
    }

    fn ring(c: &Canvas, at: (f32, f32), radius: f32, part: f32, tone: Option<u32>) {
        stroke(c, &turned(at, radius, 1.0), 2.5, c.paint(EDGE));
        // Even an empty one shows where it starts.
        let full = turned(at, radius, part.clamp(0.02, 1.0));
        let tone = tone.map_or(accent(), |t| color(t, 1.0));
        stroke(c, &full, 2.5, c.paint(tone));
    }

    /// Such as what to type, on two lines at most.
    fn sentence(c: &Canvas, r: Rect, text: &str) {
        let look = Text {
            wrap: true,
            ..style(11.0, SOFT)
        };
        let text = quick::cut(c, text, r.w, 30.0, &look);
        let h = c.measure(&text, r.w, &look).1;
        let y = r.y + (r.h - h) / 2.0;
        c.text(&text, Rect { y, h, ..r }, &look);
    }

    fn small(c: &Canvas, r: Rect, b: &Brief, sign: &str) {
        let middle = r.y + r.h / 2.0;
        if b.value.is_empty() {
            // Nothing to say yet, or something to type: a click tells.
            return icon(c, sign, r, 17.0, SOFT);
        }
        mark(c, (r.x + RING, middle), b, sign, 15.0);
        let text = Rect {
            x: r.x + 2.0 * RING + 5.0,
            w: r.w - 2.0 * RING - 5.0,
            ..r
        };
        let (value, unit) = two(&b.value);
        lines(c, text, value, unit, Align::Left);
    }

    fn narrow(c: &Canvas, r: Rect, b: &Brief, sign: &str) {
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        if b.value.is_empty() {
            return icon(c, sign, r, 16.0, SOFT);
        }
        if let Some(part) = b.part {
            let radius = 14.5;
            ring(c, (x, y), radius, part, b.tone);
            let inside = Rect {
                x: x - 10.5,
                w: 21.0,
                ..r
            };
            let number = percent(&b.value).map(|p| format!("{:.0}", p * 100.0));
            return match number {
                Some(number) => fit(c, &number, inside, Align::Center, &bold(11.0)),
                None => icon(c, sign, inside, 12.0, SOFT),
            };
        }
        let above = Rect {
            y: y - 16.0,
            h: 14.0,
            ..r
        };
        icon(c, sign, above, 12.0, SOFT);
        let under = Rect {
            x: r.x + 3.0,
            y: y - 0.5,
            w: r.w - 6.0,
            h: 15.0,
        };
        fit(c, two(&b.value).0, under, Align::Center, &bold(11.0));
    }

    fn large(c: &Canvas, r: Rect, b: &Brief, sign: &str) {
        let middle = r.y + r.h / 2.0;
        mark(c, (r.x + RING, middle), b, sign, 16.0);
        let mut x = r.x + 2.0 * RING + 8.0;
        let end = r.x + r.w;
        let wide = |value: &str, label: &str| {
            let value = c.measure(value, f32::MAX, &bold(12.5)).0;
            let label = c.measure(label, f32::MAX, &style(10.5, SOFT)).0;
            // As wide as most percents, so that the others do not move with each measure.
            value.max(label).max(26.0).ceil() + 1.0
        };
        let first = Rect { x, w: end - x, ..r };
        if b.value.is_empty() {
            return sentence(c, first, &b.label);
        }
        let most = if b.rest.is_empty() { first.w } else { 96.0 };
        let w = wide(&b.value, &b.label).min(most);
        lines(c, Rect { w, ..first }, &b.value, &b.label, Align::Left);
        x += w;
        // As many as fit whole, spread over the room.
        let mut widths = Vec::new();
        let mut left = end - x;
        for row in &b.rest {
            let w = wide(&row.value, &row.label);
            if left < w + 12.0 {
                break;
            }
            left -= w + 12.0;
            widths.push(w);
        }
        let more = left / widths.len().max(1) as f32;
        for (row, w) in b.rest.iter().zip(widths) {
            x += 12.0 + more;
            lines(c, Rect { x, w, ..r }, &row.value, &row.label, Align::Left);
            x += w;
        }
    }

    fn tall(c: &Canvas, r: Rect, b: &Brief, sign: &str) {
        let head = Rect { h: 36.0, ..r };
        narrow(c, head, b, sign);
        let mut y = r.y + head.h;
        for row in &b.rest {
            if y + LINE > r.y + r.h + 0.5 {
                break;
            }
            let line = Rect {
                x: r.x + 3.0,
                y,
                w: r.w - 6.0,
                h: LINE,
            };
            // With its unit when it fits.
            let value = match two(&row.value).0 {
                cut if row.value.chars().count() > 8 => cut,
                _ => &row.value,
            };
            lines(c, line, value, &row.label, Align::Center);
            y += LINE;
        }
        // Without a list, the words that go with the value.
        if b.rest.is_empty() && !b.label.is_empty() {
            let text = Rect {
                x: r.x + 3.0,
                y: y + 2.0,
                w: r.w - 6.0,
                h: r.y + r.h - y - 4.0,
            };
            let look = Text {
                wrap: true,
                align: Align::Center,
                ..quick::style(10.0, SOFT)
            };
            c.text(&quick::cut(c, &b.label, text.w, text.h, &look), text, &look);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::widgets::Card;

    fn row(label: &str, value: &str, gauge: Option<f32>) -> Row {
        Row {
            label: label.into(),
            value: value.into(),
            gauge,
        }
    }

    fn card(card: Card) -> Brief {
        brief(&View::Card(card)).unwrap()
    }

    #[test]
    fn a_card_says_its_figure_first() {
        let plan = card(Card {
            value: "~42 %".into(),
            detail: "Claude 5 h".into(),
            rows: vec![row("7 j", "20 %", Some(0.2))],
            ..Default::default()
        });
        assert_eq!((plan.part, plan.label.as_str()), (Some(0.42), "Claude 5 h"));
        assert_eq!(plan.rest.len(), 1);
        let ring = card(Card {
            title: "Claude".into(),
            value: "42 %".into(),
            unit: "5 h",
            ring: Some((0.42, 0xff0000)),
            ..Default::default()
        });
        assert_eq!((&*ring.value, &*ring.label), ("42 %", "Claude · 5 h"));
        assert_eq!(ring.tone, Some(0xff0000));
        let list = card(Card {
            title: "Disques".into(),
            rows: vec![row("C:", "12 Go", Some(0.9)), row("D:", "1 Go", None)],
            ..Default::default()
        });
        assert_eq!(
            (&*list.value, &*list.label, list.part),
            ("12 Go", "C:", Some(0.9))
        );
        assert_eq!(list.rest[0].label, "D:");
        let volume = card(Card {
            title: "Volume".into(),
            value: "Coupé".into(),
            rows: vec![row("", "", Some(0.0))],
            ..Default::default()
        });
        assert_eq!((volume.part, &*volume.label), (Some(0.0), "Volume"));
        assert!(volume.rest.is_empty());
        let ping = card(Card {
            value: "12".into(),
            unit: "ms",
            ..Default::default()
        });
        assert_eq!((&*ping.value, ping.part), ("12 ms", None));
        let moon = card(Card {
            value: "41 %".into(),
            detail: "Dernier quartier".into(),
            rows: vec![
                row("Éclairée", "41 %", None),
                row("Pleine lune", "7 j", None),
            ],
            ..Default::default()
        });
        assert_eq!(moon.rest.len(), 1);
    }

    #[test]
    fn values_are_read_and_cut() {
        assert_eq!(percent("100 %"), Some(1.0));
        assert_eq!(
            (percent("120 %"), percent("12°"), percent("%")),
            (None, None, None)
        );
        assert_eq!(two("182,30  +1,2 %"), ("182,30", "+1,2 %"));
        assert_eq!(two("↓ 1,2 Mo/s"), ("↓ 1,2", "Mo/s"));
        assert_eq!(
            (two("42 %"), two("Aujourd'hui")),
            (("42 %", ""), ("Aujourd'hui", ""))
        );
    }

    #[test]
    fn only_what_is_measured_is_shown() {
        let load = Load {
            cpu: Some(12.4),
            gpu_heat: None,
            zone_heat: Some(48.6),
            ..Default::default()
        };
        let shown = specs(&load, Some(71.0), true);
        let shown: Vec<_> = shown.iter().map(|r| (&*r.label, &*r.value)).collect();
        assert_eq!(
            shown,
            [("CPU", "12 %"), ("Disque", "71 %"), ("Temp.", "49°")]
        );
    }
}
