//! What the user chose for the music, and the pure calculations it takes: which apps show, the
//! shapes of the progress bar and of the visualiser, and the colour of a cover.
//!
//! `sound.rs` measures the sound; `render/music.rs` paints the shapes.

use crate::logic::{BAR, Rect};
use crate::look::{Rgb, contrast};
use std::f32::consts::{PI, TAU};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Apps {
    #[default]
    All,
    Only,
    Except,
}

/// Which apps the island shows the music of.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Filter {
    apps: Apps,
    /// In lower case. Without any, all apps show.
    names: Vec<String>,
}

impl Filter {
    /// `list` is separated by commas.
    pub fn new(apps: Apps, list: &str) -> Filter {
        let names = list.split(',').map(|n| n.trim().to_lowercase());
        Filter {
            apps,
            names: names.filter(|n| !n.is_empty()).collect(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.apps == Apps::All || self.names.is_empty()
    }

    /// `id` is how Windows calls the app, such as `Spotify.exe`. Its `name` is only asked for when
    /// `id` holds none of the names: some apps have a number for an identifier.
    pub fn allows(&self, id: &str, name: impl FnOnce() -> String) -> bool {
        let listed = |text: String| {
            let text = text.to_lowercase();
            self.names.iter().any(|n| text.contains(n))
        };
        self.is_open() || (listed(id.into()) || listed(name())) == (self.apps == Apps::Only)
    }
}

/// Which session to show among those of the allowed apps, told whether each one plays.
pub fn pick(playing: &[bool]) -> Option<usize> {
    let first = playing.iter().position(|p| *p);
    first.or((!playing.is_empty()).then_some(0))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Bar {
    Line,
    Thick,
    Dots,
    #[default]
    Wave,
    Segments,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Visual {
    #[default]
    None,
    Bars,
    Wave,
}

/// Identifier in the settings, then name in French and in English.
pub const APPS: [(Apps, &str, &str, &str); 3] = [
    (Apps::All, "all", "Toutes", "All"),
    (Apps::Only, "only", "Seulement celles-ci", "Only these"),
    (
        Apps::Except,
        "except",
        "Toutes sauf celles-ci",
        "All but these",
    ),
];
pub const BARS: [(Bar, &str, &str, &str); 5] = [
    (Bar::Line, "line", "Trait", "Line"),
    (Bar::Thick, "thick", "Épaisse", "Thick"),
    (Bar::Dots, "dots", "Points", "Dots"),
    (Bar::Wave, "wave", "Vague", "Wave"),
    (Bar::Segments, "segments", "Segments", "Segments"),
];
pub const VISUALS: [(Visual, &str, &str, &str); 3] = [
    (Visual::None, "none", "Aucun", "None"),
    (Visual::Bars, "bars", "Barres", "Bars"),
    (Visual::Wave, "wave", "Onde", "Wave"),
];

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Style {
    pub bar: Bar,
    pub visual: Visual,
    /// Bar and visualiser take their colour from the cover.
    pub cover_color: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shape {
    /// With round ends.
    Pill(Rect),
    /// Its points, and its thickness.
    Line(Vec<(f32, f32)>, f32),
}

/// A piece of a drawing, and how lit it is, 0 to 1. `None` is the faint part still to play.
pub type Part = (Shape, Option<f32>);

fn centered(x: f32, w: f32, h: f32) -> Rect {
    let y = BAR.y + (BAR.h - h) / 2.0;
    Rect { x, y, w, h }
}

/// The progress bar, over `BAR`, for a part played of 0 to 1. The wave lies flat in a pause.
pub fn bar(style: Bar, done: f32, playing: bool) -> Vec<Part> {
    let done = done.clamp(0.0, 1.0);
    // `played` pixels of a groove. Never narrower than its round ends.
    let groove = |r: Rect, played: f32| {
        let w = played.min(r.w).max(r.h);
        let lit = (played > 0.0).then_some((Shape::Pill(Rect { w, ..r }), Some(1.0)));
        std::iter::once((Shape::Pill(r), None)).chain(lit)
    };
    match style {
        Bar::Line => groove(BAR, done * BAR.w).collect(),
        Bar::Thick => groove(centered(BAR.x, BAR.w, 11.0), done * BAR.w).collect(),
        Bar::Segments => {
            const N: usize = 8;
            const GAP: f32 = 4.0;
            let w = (BAR.w - GAP * (N - 1) as f32) / N as f32;
            let each = (0..N).map(|i| i as f32 * (w + GAP));
            each.flat_map(|x| groove(centered(BAR.x + x, w, 7.0), done * BAR.w - x))
                .collect()
        }
        Bar::Dots => {
            const N: usize = 24;
            let step = BAR.w / N as f32;
            let each = (0..N).flat_map(|i| {
                let dot = Shape::Pill(centered(BAR.x + (i as f32 + 0.5) * step - 3.0, 6.0, 6.0));
                let lit = (done * N as f32 - i as f32).clamp(0.0, 1.0);
                let lit = (lit > 0.0).then_some((dot.clone(), Some(lit)));
                std::iter::once((dot, None)).chain(lit)
            });
            each.collect()
        }
        Bar::Wave => {
            const KNOB: (f32, f32) = (4.0, 14.0);
            let swing = if playing { 4.0 } else { 0.0 };
            let mid = BAR.y + BAR.h / 2.0;
            let played = done * BAR.w;
            let mut parts = vec![];
            if done < 1.0 {
                parts.push((
                    Shape::Pill(centered(BAR.x + played, BAR.w - played, 3.0)),
                    None,
                ));
            }
            if done > 0.0 {
                let n = (played / 2.0).ceil() as usize;
                let curve = (0..=n).map(|i| {
                    let x = played * i as f32 / n as f32;
                    // It rises from the line, and comes back to it under the knob.
                    let height = swing * (x.min(played - x) / 12.0).min(1.0);
                    (BAR.x + x, mid + height * (x / 24.0 * TAU).sin())
                });
                parts.push((Shape::Line(curve.collect(), 3.0), Some(1.0)));
                let x = (played - KNOB.0 / 2.0).clamp(0.0, BAR.w - KNOB.0);
                parts.push((Shape::Pill(centered(BAR.x + x, KNOB.0, KNOB.1)), Some(1.0)));
            }
            parts
        }
    }
}

/// Measures kept, newest first: half of what the widest visualiser shows.
const KEPT: usize = 8;

/// The latest measures of the sound, each from 0 (silence) to 1.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levels {
    recent: [f32; KEPT],
    /// Moves the wave. Stops in silence, so that nothing has to be drawn again.
    step: u32,
}

impl Levels {
    /// The latest one.
    pub fn now(&self) -> f32 {
        self.recent[0]
    }
}

/// Turns the peaks of the sound into levels that move as much at any volume.
#[derive(Default)]
pub struct Ear {
    low: f32,
    high: f32,
    pub levels: Levels,
}

impl Ear {
    /// Below, it is taken for silence.
    const FLOOR: f32 = 0.001;

    pub fn hear(&mut self, peak: f32) {
        // Also turns down what is not a number.
        let peak = if peak > Self::FLOOR {
            peak.min(1.0)
        } else {
            0.0
        };
        let last = self.levels.recent[0];
        let mut level = 0.0;
        if peak > 0.0 {
            // Music stays near its loudest: only the range it moved in lately is shown.
            self.high = peak.max(self.high * 0.995);
            self.low = peak.min(self.low + (self.high - self.low) * 0.01);
            let range = (self.high - self.low).max(self.high * 0.2);
            level = 0.15 + 0.85 * ((peak - self.low) / range).clamp(0.0, 1.0);
        }
        // It rises at once and falls gently.
        level = level.max(last * 0.75);
        if level < 0.02 {
            level = 0.0;
        }
        self.levels.recent.rotate_right(1);
        self.levels.recent[0] = level;
        if self.levels.recent.iter().any(|l| *l > 0.0) {
            self.levels.step = self.levels.step.wrapping_add(1);
        }
    }
}

/// The visualiser: the newest sound in the middle of `area`, moving outwards.
pub fn visual(style: Visual, levels: &Levels, area: Rect) -> Vec<Part> {
    let mid = (area.x + area.w / 2.0, area.y + area.h / 2.0);
    // From the middle, 0, to an edge, 1, of an area that shows `ages` measures.
    let ages = (area.w / 10.0).clamp(2.0, KEPT as f32 - 1.0);
    let level = |x: f32| {
        let age = (x - mid.0).abs() / (area.w / 2.0) * ages;
        let (i, part) = ((age as usize).min(KEPT - 1), age.fract());
        let next = levels.recent[(i + 1).min(KEPT - 1)];
        levels.recent[i] + (next - levels.recent[i]) * part
    };
    match style {
        Visual::None => vec![],
        Visual::Bars => {
            const W: f32 = 3.0;
            let n = ((area.w + 2.0) / (W + 2.0)) as usize;
            let step = (area.w - W) / n.saturating_sub(1).max(1) as f32;
            let each = (0..n).map(|i| {
                let x = area.x + i as f32 * step;
                let h = (area.h * level(x + W / 2.0)).max(W);
                let y = mid.1 - h / 2.0;
                (Shape::Pill(Rect { x, y, w: W, h }), Some(1.0))
            });
            each.collect()
        }
        Visual::Wave => {
            // Whole turns every 1024 steps, so the angle stays small enough to be exact.
            let turn = (levels.step % 1024) as f32 / 1024.0 * 80.0 * TAU;
            let n = area.w.ceil() as usize;
            let curve = (0..=n).map(|i| {
                let part = i as f32 / n as f32;
                let x = area.x + area.w * part;
                let height = (area.h / 2.0 - 1.0) * (part * PI).sin() * level(x);
                (x, mid.1 + height * ((x - area.x) / 13.0 * TAU - turn).sin())
            });
            vec![(Shape::Line(curve.collect(), 2.0), Some(1.0))]
        }
    }
}

/// Side of a `backdrop`.
pub const BACKDROP: usize = 32;

/// A cover made small and soft, to be stretched behind the card. `pixels` is a square of `side`,
/// a multiple of `BACKDROP`, as for `main_color`. Dark enough for white text.
pub fn backdrop(pixels: &[u8], side: usize) -> Vec<u8> {
    let step = side / BACKDROP;
    let mut small = vec![[0.0f32; 3]; BACKDROP * BACKDROP];
    for (i, p) in pixels.as_chunks::<4>().0.iter().enumerate() {
        let (x, y) = (i % side / step, i / side / step);
        if let Some(sum) = small.get_mut(y * BACKDROP + x) {
            (0..3).for_each(|c| sum[c] += f32::from(p[c]) / 255.0 / (step * step) as f32);
        }
    }
    // Three times the mean of the neighbours is close to a Gaussian blur. Each pass turns the
    // picture around, so that the next one goes the other way.
    const R: usize = 3;
    for _ in 0..6 {
        let at = |x: usize, y: usize| {
            let near = x.saturating_sub(R)..=(x + R).min(BACKDROP - 1);
            let n = near.clone().count() as f32;
            let sum = near.map(|x| small[y * BACKDROP + x]);
            sum.fold([0.0; 3], |s, c| std::array::from_fn(|i| s[i] + c[i] / n))
        };
        let turned = (0..BACKDROP * BACKDROP).map(|i| at(i / BACKDROP, i % BACKDROP));
        small = turned.collect();
    }
    let each = small.into_iter().flat_map(|[b, g, r]| {
        let mut c = [r, g, b];
        while contrast(c, [1.0; 3]) < 6.5 {
            c = c.map(|v| v * 0.95);
        }
        let [r, g, b] = c.map(|v| (v * 255.0) as u8);
        [b, g, r, 255]
    });
    each.collect()
}

/// The colour that stands out in a picture, given as rows of blue, green, red and alpha.
/// `None` for one that is grey, or nearly.
pub fn main_color(pixels: &[u8]) -> Option<Rgb> {
    const HUES: usize = 12;
    // Red, green, blue and weight of each family of colours.
    let mut sums = [[0.0f32; 4]; HUES];
    let (pixels, _) = pixels.as_chunks::<4>();
    for [b, g, r, _] in pixels {
        let c = [*r, *g, *b].map(|v| v as f32 / 255.0);
        let [r, g, b] = c;
        let max = r.max(g).max(b);
        let vivid = max - r.min(g).min(b);
        if vivid < 0.1 {
            continue;
        }
        let sixth = if max == r {
            (g - b) / vivid
        } else if max == g {
            2.0 + (b - r) / vivid
        } else {
            4.0 + (r - g) / vivid
        };
        let family = (sixth * HUES as f32 / 6.0).round() as i32;
        let sum = &mut sums[family.rem_euclid(HUES as i32) as usize];
        // Squared: a small bright mark says more than a large dull ground.
        let weight = vivid * vivid;
        (0..3).for_each(|i| sum[i] += c[i] * weight);
        sum[3] += weight;
    }
    let [r, g, b, weight] = sums.into_iter().max_by(|a, b| a[3].total_cmp(&b[3]))?;
    (weight > pixels.len() as f32 * 0.002).then(|| [r, g, b].map(|v| (v / weight).min(1.0)))
}

/// What a click on play or pause asked. Players do it at once but may tell it seconds later, or
/// tell the opposite for a moment while they load.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Asked {
    pub playing: bool,
    pub at: Instant,
    /// When what the player says is shown again.
    pub until: Instant,
}

impl Asked {
    pub fn now(playing: bool) -> Asked {
        let at = Instant::now();
        Asked {
            playing,
            at,
            until: at + Duration::from_secs(5),
        }
    }

    /// Whether what the player says now is not to be shown.
    pub fn holds(&mut self, playing: bool, now: Instant) -> bool {
        if playing == self.playing {
            self.until = self.until.min(now + Duration::from_secs(1));
        }
        playing != self.playing && now < self.until
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{Look, THEMES};

    #[test]
    fn the_filter_knows_apps_by_either_name() {
        let shows = |apps, list: &str| {
            let f = Filter::new(apps, list);
            [
                f.allows("SpotifyAB.SpotifyMusic_zp!Spotify", String::new),
                f.allows("chrome.exe", String::new),
                f.allows("308046B0AF4A39CB", || "Firefox".into()),
            ]
        };
        assert_eq!(shows(Apps::All, "spotify"), [true; 3]);
        assert_eq!(
            shows(Apps::Only, " SPOTIFY , firefox,"),
            [true, false, true]
        );
        assert_eq!(shows(Apps::Except, "Chrome,firefox"), [true, false, false]);
        // Nothing listed yet: the music must not vanish while the user types.
        assert_eq!(shows(Apps::Only, " , "), [true; 3]);
        assert_eq!(shows(Apps::Except, ""), [true; 3]);
    }

    #[test]
    fn a_session_that_plays_comes_first() {
        assert_eq!(pick(&[]), None);
        assert_eq!(pick(&[false, false]), Some(0));
        assert_eq!(pick(&[false, true, true]), Some(1));
    }

    fn bounds(shape: &Shape) -> [f32; 4] {
        match shape {
            Shape::Pill(r) => [r.x, r.y, r.x + r.w, r.y + r.h],
            Shape::Line(points, w) => points.iter().fold(
                [f32::MAX, f32::MAX, f32::MIN, f32::MIN],
                |[l, t, r, b], (x, y)| {
                    [l.min(*x), t.min(y - w / 2.0), r.max(*x), b.max(y + w / 2.0)]
                },
            ),
        }
    }

    #[test]
    fn every_bar_stays_where_it_is_clicked_and_tells_the_truth() {
        for (style, id, ..) in BARS {
            for done in [0.0, 0.001, 0.02, 0.25, 0.5, 0.77, 1.0, 7.0] {
                let parts = bar(style, done, true);
                let mut end = BAR.x;
                for (shape, lit) in &parts {
                    let [l, t, r, b] = bounds(shape);
                    // The zone `logic::hit` accepts.
                    assert!(t >= BAR.y - 8.0 && b <= BAR.y + BAR.h + 8.0, "{id} {done}");
                    assert!(
                        l >= BAR.x - 0.01 && r <= BAR.x + BAR.w + 0.01,
                        "{id} {done}"
                    );
                    assert!([l, t, r, b].iter().all(|v| v.is_finite()));
                    if lit.is_some() {
                        end = end.max(r);
                    }
                }
                let shown = (end - BAR.x) / BAR.w;
                // A dot lights up as a whole, a gap counts as played, round ends take room.
                assert!(
                    (shown - done.min(1.0)).abs() < 0.045,
                    "{id} {done}: {shown}"
                );
                assert_eq!(done == 0.0, parts.iter().all(|p| p.1.is_none()), "{id}");
            }
        }
    }

    #[test]
    fn the_sound_moves_the_same_at_any_volume() {
        let spread = |volume: f32| {
            let mut ear = Ear::default();
            let mut seen = vec![];
            for i in 0..200 {
                ear.hear(volume * if i % 10 < 2 { 0.9 } else { 0.6 });
                seen.push(ear.levels.recent[0]);
            }
            let late = &seen[100..];
            let (min, max) = late
                .iter()
                .fold((1.0f32, 0.0f32), |m, v| (m.0.min(*v), m.1.max(*v)));
            assert!(min >= 0.15 && max <= 1.0);
            max - min
        };
        assert!(spread(1.0) > 0.5, "{}", spread(1.0));
        assert!((spread(1.0) - spread(0.05)).abs() < 0.05);
    }

    #[test]
    fn silence_asks_for_no_picture() {
        let mut ear = Ear::default();
        ear.hear(0.8);
        for _ in 0..40 {
            ear.hear(0.0);
        }
        let quiet = ear.levels;
        for bad in [0.0, f32::NAN, -1.0, 0.0005] {
            ear.hear(bad);
            assert_eq!(ear.levels, quiet);
        }
        ear.hear(f32::INFINITY);
        assert!(ear.levels.recent[0] <= 1.0);
    }

    #[test]
    fn visualisers_stay_in_their_place() {
        let loud = Levels {
            recent: [1.0; KEPT],
            step: u32::MAX,
        };
        for (style, id, ..) in VISUALS {
            for (w, h) in [(26.0, 16.0), (70.0, 30.0)] {
                let area = Rect {
                    x: 5.0,
                    y: 7.0,
                    w,
                    h,
                };
                for levels in [Levels::default(), loud] {
                    let parts = visual(style, &levels, area);
                    assert_eq!(parts.is_empty(), style == Visual::None);
                    for (shape, _) in &parts {
                        let [l, t, r, b] = bounds(shape);
                        assert!(l >= 4.99 && r <= 5.01 + w, "{id}");
                        assert!(t >= 6.99 && b <= 7.01 + h, "{id} {t} {b}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_cover_gives_its_colour() {
        let picture = |parts: &[([u8; 3], usize)]| {
            let each = parts.iter();
            each.flat_map(|([r, g, b], n)| [*b, *g, *r, 255].repeat(*n))
                .collect::<Vec<u8>>()
        };
        // Mostly black and white, with an orange mark.
        let found = main_color(&picture(&[
            ([0; 3], 500),
            ([255; 3], 400),
            ([240, 120, 20], 60),
        ]));
        let [r, g, b] = found.unwrap();
        assert!(r > 0.9 && (0.4..0.55).contains(&g) && b < 0.1);
        // Reds on both sides of the start of the circle are one family.
        let red = main_color(&picture(&[
            ([200, 0, 10], 50),
            ([200, 10, 0], 50),
            ([0, 0, 200], 70),
        ]));
        assert!(red.unwrap()[0] > 0.7);
        for grey in [&[][..], &[([128; 3], 100)], &[([30, 28, 33], 100)]] {
            assert_eq!(main_color(&picture(grey)), None);
        }
    }

    #[test]
    fn a_backdrop_is_soft_and_carries_white_text() {
        const SIDE: usize = BACKDROP * 2;
        // White above, red below.
        let half = SIDE * SIDE / 2;
        let cover = [[255; 4].repeat(half), [0, 0, 255, 255].repeat(half)].concat();
        let soft = backdrop(&cover, SIDE);
        let rows: Vec<_> = soft.as_chunks::<4>().0.iter().collect();
        assert_eq!(rows.len(), BACKDROP * BACKDROP);
        for [b, g, r, _] in &rows {
            let c = [*r, *g, *b].map(|v| f32::from(v) / 255.0);
            assert!(contrast(c, [1.0; 3]) >= 6.4);
        }
        // The orientation is kept, and the middle holds a part of both.
        let blue = |y: usize| rows[y * BACKDROP][0];
        assert!(blue(0) > 60 && blue(BACKDROP - 1) < 5);
        assert!(blue(BACKDROP / 2) > 5);
        assert_eq!(backdrop(&[], SIDE).len(), rows.len() * 4);
    }

    #[test]
    fn the_colour_of_a_cover_shows_on_every_theme() {
        for (theme, id, ..) in THEMES {
            let look = Look::new(theme, None);
            for c in [[10, 0, 60], [250, 250, 100], [90, 0, 0], [200, 90, 160]] {
                let [r, g, b] = c;
                let c = main_color(&[b, g, r, 255].repeat(10)).unwrap();
                let shown = look.visible(c);
                assert!(contrast(shown, look.top) >= 3.0, "{id} {c:?}");
                assert!(contrast(shown, look.bottom) >= 3.0, "{id} {c:?}");
            }
        }
    }

    #[test]
    fn a_click_holds_until_the_player_follows() {
        let mut asked = Asked::now(true);
        let start = asked.at;
        let after = |ms| start + Duration::from_millis(ms);
        let (soon, done, blink, late) = (after(100), after(3000), after(3500), after(4100));
        let mut other = asked;
        assert!(asked.holds(false, soon), "not yet");
        assert!(!asked.holds(true, done), "it plays");
        assert!(asked.holds(false, blink), "it loads");
        assert!(!asked.holds(false, late), "paused in the player");
        assert!(other.holds(false, late));
        assert!(!other.holds(false, after(5000)), "refused");
    }
}
