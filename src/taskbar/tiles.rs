//! What the quick settings show and where: pure, so that it is tested everywhere.

use crate::controls::{State, texts};
use crate::levels::State as Level;
use crate::logic::Rect;
use crate::widgets::t;

pub const W: f32 = 300.0;
pub const PAD: f32 = 14.0;
const COLUMNS: usize = 3;
const GAP: f32 = 8.0;
const TILE: f32 = 40.0;
/// The part of a tile that opens a page.
const UNFOLD: f32 = 32.0;
/// From one row of tiles to the next, with the label.
const ROW: f32 = 68.0;
const LEVEL: f32 = 38.0;
pub const FOOT: f32 = 46.0;
/// Under the title of a page.
const HEAD: f32 = 50.0;
pub const LINE: f32 = 34.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tile {
    Wifi,
    Bluetooth,
    Plane,
    Night,
    Quiet,
    Power,
    Access,
    Captions,
}

impl Tile {
    const ALL: [Tile; 8] = [
        Tile::Wifi,
        Tile::Bluetooth,
        Tile::Plane,
        Tile::Night,
        Tile::Quiet,
        Tile::Power,
        Tile::Access,
        Tile::Captions,
    ];

    fn known(self, s: &State) -> bool {
        match self {
            Tile::Wifi => s.wifi.is_some(),
            Tile::Bluetooth => s.bluetooth.is_some(),
            Tile::Plane => s.wifi.or(s.bluetooth).is_some(),
            Tile::Night => s.night.is_some(),
            Tile::Quiet => s.quiet.is_some(),
            Tile::Power => s.power.is_some(),
            Tile::Access | Tile::Captions => true,
        }
    }

    pub fn page(self) -> Option<Page> {
        match self {
            Tile::Wifi => Some(Page::Wifi),
            Tile::Bluetooth => Some(Page::Bluetooth),
            _ => None,
        }
    }

    /// The page of the settings of Windows, for what no app can switch.
    pub fn opens(self) -> Option<&'static str> {
        match self {
            Tile::Plane => Some("ms-settings:network-airplanemode"),
            Tile::Access => Some("ms-settings:easeofaccess"),
            Tile::Captions => Some("ms-settings:easeofaccess-closedcaptioning"),
            _ => None,
        }
    }
}

/// What this PC has, and what is in `keep`: a radio says nothing while it starts.
pub fn tiles(s: &State, keep: &[Tile]) -> Vec<Tile> {
    let shown = |t: &Tile| t.known(s) || keep.contains(t);
    Tile::ALL.into_iter().filter(shown).collect()
}

/// A list inside of the panel.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    Wifi,
    Bluetooth,
    Output,
}

impl Page {
    pub fn title(self, fr: bool) -> &'static str {
        match self {
            Page::Wifi => texts(fr).networks,
            Page::Bluetooth => texts(fr).bluetooth,
            Page::Output => t(fr, "Sortie audio", "Sound output"),
        }
    }

    pub fn address(self) -> &'static str {
        match self {
            Page::Wifi => "ms-settings:network-wifi",
            Page::Bluetooth => "ms-settings:bluetooth",
            Page::Output => "ms-settings:sound",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Slider {
    Brightness,
    Volume,
}

impl Slider {
    pub fn value(self, level: &Level) -> Option<u8> {
        match self {
            Slider::Brightness => level.brightness,
            Slider::Volume => level.volume.map(|v| v.percent),
        }
    }
}

/// What the pointer or the keyboard can be on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Spot {
    Tile(Tile),
    Unfold(Page),
    Slider(Slider),
    Mute,
    /// The settings of Windows.
    Gear,
    Back,
    Line(usize),
    /// The page of Windows about the list.
    More,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Way {
    Left,
    Right,
    Up,
    Down,
}

/// What decides of the size of the panel. A page takes the one of the tiles: nothing moves.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Shape {
    pub tiles: Vec<Tile>,
    pub brightness: bool,
    pub volume: bool,
    /// More than one output to choose from.
    pub outputs: bool,
}

const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Shape {
    fn sliders(&self) -> impl Iterator<Item = Slider> {
        let light = self.brightness.then_some(Slider::Brightness);
        light
            .into_iter()
            .chain(self.volume.then_some(Slider::Volume))
    }

    fn below_tiles(&self) -> f32 {
        PAD + self.tiles.len().div_ceil(COLUMNS) as f32 * ROW
    }

    pub fn height(&self) -> f32 {
        let main = self.below_tiles() + self.sliders().count() as f32 * LEVEL;
        // A page needs a few lines, however little this PC has.
        main.max(HEAD + 3.0 * LINE) + FOOT
    }

    /// Everything of the first page that can be pressed, in the order of the Tab key.
    pub fn main(&self) -> Vec<(Spot, Rect)> {
        let mut spots = Vec::new();
        let (n, rows) = (self.tiles.len(), self.tiles.len().div_ceil(COLUMNS));
        let mut left = self.tiles.iter();
        for row in 0..rows {
            // Rows of 3, 2 and 2 rather than of 3, 3 and 1.
            let count = n / rows + usize::from(row < n % rows);
            let w = (W - 2.0 * PAD + GAP) / count as f32 - GAP;
            for (i, tile) in left.by_ref().take(count).enumerate() {
                let x = PAD + i as f32 * (w + GAP);
                let y = PAD + row as f32 * ROW;
                let part = if tile.page().is_some() { UNFOLD } else { 0.0 };
                spots.push((Spot::Tile(*tile), rect(x, y, w - part, TILE)));
                if let Some(page) = tile.page() {
                    let r = rect(x + w - part, y, part, TILE);
                    spots.push((Spot::Unfold(page), r));
                }
            }
        }
        let mut y = self.below_tiles();
        for slider in self.sliders() {
            if slider == Slider::Volume {
                spots.push((Spot::Mute, rect(PAD - 4.0, y + 3.0, 32.0, 32.0)));
            }
            let track = self.track(slider);
            let r = rect(track.x - 8.0, y + 3.0, track.w + 16.0, 32.0);
            spots.push((Spot::Slider(slider), r));
            if slider == Slider::Volume && self.outputs {
                let r = rect(W - PAD - 28.0, y + 3.0, 32.0, 32.0);
                spots.push((Spot::Unfold(Page::Output), r));
            }
            y += LEVEL;
        }
        let gear = rect(W - PAD - 28.0, self.height() - FOOT + 7.0, 32.0, 32.0);
        spots.push((Spot::Gear, gear));
        spots
    }

    /// The line a slider runs on.
    pub fn track(&self, slider: Slider) -> Rect {
        let i = self.sliders().position(|s| s == slider).unwrap_or(0) as f32;
        let button = if self.outputs { 36.0 } else { 0.0 };
        let y = self.below_tiles() + i * LEVEL + LEVEL / 2.0 - 2.5;
        rect(54.0, y, W - 54.0 - PAD - 36.0 - button, 5.0)
    }

    pub fn percent(&self, slider: Slider, x: f32) -> u8 {
        let track = self.track(slider);
        let part = (x - track.x) / track.w;
        (part * 100.0).clamp(0.0, 100.0).round() as u8
    }

    /// How many lines a page has room for.
    pub fn room(&self) -> usize {
        ((self.height() - HEAD - FOOT) / LINE) as usize
    }

    pub fn page(&self, lines: &[Line]) -> Vec<(Spot, Rect)> {
        let mut spots = vec![(Spot::Back, rect(PAD - 4.0, 10.0, 32.0, 32.0))];
        let able = lines.iter().enumerate().filter(|(_, l)| l.act.is_some());
        spots.extend(able.map(|(i, _)| (Spot::Line(i), line(i))));
        let more = rect(
            PAD - 6.0,
            self.height() - FOOT + 6.0,
            W - 2.0 * PAD + 12.0,
            LINE,
        );
        spots.push((Spot::More, more));
        spots
    }
}

pub fn line(i: usize) -> Rect {
    let y = HEAD + i as f32 * LINE;
    rect(PAD - 6.0, y, W - 2.0 * PAD + 12.0, LINE)
}

pub fn hit<S: Copy>(spots: &[(S, Rect)], x: f32, y: f32) -> Option<S> {
    spots.iter().find(|(_, r)| r.contains(x, y)).map(|s| s.0)
}

/// Where Tab goes, in a circle.
pub fn next<S: Copy + PartialEq>(spots: &[(S, Rect)], from: Option<S>, back: bool) -> Option<S> {
    let n = spots.len().max(1);
    let i = match spots.iter().position(|s| Some(s.0) == from) {
        None => 0,
        Some(i) if back => (i + n - 1) % n,
        Some(i) => (i + 1) % n,
    };
    spots.get(i).map(|s| s.0)
}

/// Where an arrow goes: the nearest row that way, then what is the closest in it. At an edge it
/// stays.
pub fn go<S: Copy + PartialEq>(spots: &[(S, Rect)], from: Option<S>, way: Way) -> Option<S> {
    let middle = |r: &Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
    let Some((_, here)) = spots.iter().find(|s| Some(s.0) == from) else {
        return spots.first().map(|s| s.0);
    };
    let (x, y) = middle(here);
    let far = |r: &Rect| {
        let (dx, dy) = (middle(r).0 - x, middle(r).1 - y);
        let same = dy.abs() < 1.0;
        let (ahead, aside) = match way {
            Way::Left if same => (-dx, 0.0),
            Way::Right if same => (dx, 0.0),
            Way::Up => (-dy, dx.abs()),
            Way::Down => (dy, dx.abs()),
            _ => (0.0, 0.0),
        };
        (ahead >= 1.0).then_some((ahead, aside))
    };
    let found = spots.iter().filter_map(|(s, r)| Some((far(r)?, *s)));
    let best = found.min_by(|(a, _), (b, _)| a.0.total_cmp(&b.0).then(a.1.total_cmp(&b.1)));
    best.map(|b| b.1).or(from)
}

#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Connect(String),
    Output(String),
    Find,
}

/// A line of a page. Without `act` nothing happens when it is pressed.
#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    pub text: String,
    /// In use now.
    pub on: bool,
    pub detail: String,
    /// A sentence, not a thing of the list.
    pub note: bool,
    pub act: Option<Act>,
}

fn note(text: impl Into<String>) -> Line {
    Line {
        text: text.into(),
        on: false,
        detail: String::new(),
        note: true,
        act: None,
    }
}

/// At most `room` lines: the page of Windows has the rest.
pub fn lines(page: Page, s: &State, room: usize, fr: bool) -> Vec<Line> {
    let words = texts(fr);
    let reading = t(fr, "Lecture des réglages…", "Reading the settings…");
    let mut all = Vec::new();
    match page {
        Page::Wifi => {
            match s.wifi {
                None => return vec![note(reading)],
                Some(false) => return vec![note(t(fr, "Le Wi-Fi est coupé", "Wi-Fi is off"))],
                Some(true) => {}
            }
            if let Some(a) = &s.attempt {
                let state = if a.failed {
                    words.failed
                } else {
                    words.connecting
                };
                let between = t(fr, " : ", ": ");
                all.push(note(format!("{}{between}{state}", a.name)));
            }
            let last = if s.location_refused {
                Some(note(words.location))
            } else {
                (!s.nearby).then(|| Line {
                    note: false,
                    act: Some(Act::Find),
                    ..note(words.find)
                })
            };
            let left = room.saturating_sub(all.len() + usize::from(last.is_some()));
            all.extend(s.networks.iter().take(left).map(|n| {
                // Without the location, which one is connected is not known.
                let on = s.nearby && n.connected;
                let space = t(fr, " %", "%");
                Line {
                    on,
                    detail: n.signal.map_or(String::new(), |p| format!("{p}{space}")),
                    note: false,
                    act: (!on).then(|| Act::Connect(n.name.clone())),
                    ..note(&*n.name)
                }
            }));
            if s.networks.is_empty() {
                let none = t(fr, "Aucun réseau enregistré", "No saved network");
                all.push(note(none));
            }
            all.extend(last);
        }
        Page::Bluetooth => match s.bluetooth {
            None => all.push(note(reading)),
            Some(false) => {
                let off = t(fr, "Le Bluetooth est coupé", "Bluetooth is off");
                all.push(note(off));
            }
            Some(true) if s.paired.is_empty() => {
                all.push(note(t(fr, "Aucun appareil associé", "No paired device")));
            }
            // Those connected come first.
            Some(true) => all.extend(s.paired.iter().map(|p| Line {
                on: p.connected,
                note: false,
                ..note(&*p.name)
            })),
        },
        Page::Output => {
            if s.outputs.is_empty() {
                all.push(note(t(fr, "Aucune sortie", "No output")));
            }
            // The one in use is always there, however many there are.
            let mut outputs: Vec<_> = s.outputs.iter().collect();
            if outputs.iter().position(|o| o.default) >= Some(room) {
                outputs.sort_by_key(|o| !o.default);
            }
            all.extend(outputs.iter().map(|o| Line {
                on: o.default,
                note: false,
                act: (!o.default).then(|| Act::Output(o.id.clone())),
                ..note(&*o.name)
            }));
        }
    }
    all.truncate(room);
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::controls::{Attempt, Audio, Network, Paired, Power};

    fn laptop() -> State {
        State {
            wifi: Some(true),
            bluetooth: Some(true),
            quiet: Some(false),
            power: Some(Power::Balanced),
            nearby: true,
            ..Default::default()
        }
    }

    fn full() -> Shape {
        Shape {
            tiles: Tile::ALL.to_vec(),
            brightness: true,
            volume: true,
            outputs: true,
        }
    }

    #[test]
    fn only_what_the_pc_has_is_shown() {
        let none = tiles(&State::default(), &[]);
        assert_eq!(none, [Tile::Access, Tile::Captions]);
        let all = tiles(&laptop(), &[]);
        assert!(all.contains(&Tile::Plane) && !all.contains(&Tile::Night));
        // What was there a moment ago keeps its place.
        assert_eq!(tiles(&State::default(), &all), all);
    }

    #[test]
    fn everything_fits_and_nothing_overlaps() {
        for n in 2..=Tile::ALL.len() {
            for on in 0..8 {
                let shape = Shape {
                    tiles: Tile::ALL[..n].to_vec(),
                    brightness: on & 1 > 0,
                    volume: on & 2 > 0,
                    outputs: on & 4 > 0,
                };
                let spots = shape.main();
                let (w, h) = (W, shape.height());
                for (i, (spot, r)) in spots.iter().enumerate() {
                    assert!(r.x >= 0.0 && r.x + r.w <= w && r.y >= 0.0 && r.y + r.h <= h);
                    let middle = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                    assert_eq!(hit(&spots, middle.0, middle.1), Some(*spot));
                    let apart = |o: &Rect| {
                        o.x >= r.x + r.w - 0.01
                            || o.x + o.w <= r.x + 0.01
                            || o.y >= r.y + r.h
                            || o.y + o.h <= r.y
                    };
                    assert!(spots[i + 1..].iter().all(|(_, o)| apart(o)), "{shape:?}");
                }
                let last = line(shape.room() - 1);
                assert!(last.y + last.h <= h - FOOT);
            }
        }
        // No tile is alone in its row.
        let mut shape = full();
        shape.tiles.truncate(7);
        let y = shape
            .main()
            .iter()
            .rfind(|s| matches!(s.0, Spot::Tile(_)))
            .unwrap()
            .1
            .y;
        let tile = |s: &&(Spot, Rect)| matches!(s.0, Spot::Tile(_)) && s.1.y == y;
        assert_eq!(shape.main().iter().filter(tile).count(), 2);
    }

    #[test]
    fn the_keyboard_goes_through_the_grid() {
        let spots = full().main();
        let at = |from, way| go(&spots, Some(from), way).unwrap();
        assert_eq!(go(&spots, None, Way::Down), Some(Spot::Tile(Tile::Wifi)));
        let wifi = Spot::Tile(Tile::Wifi);
        assert_eq!(at(wifi, Way::Left), wifi);
        assert_eq!(at(wifi, Way::Up), wifi);
        assert_eq!(at(wifi, Way::Right), Spot::Unfold(Page::Wifi));
        assert_eq!(at(wifi, Way::Down), Spot::Tile(Tile::Night));
        assert_eq!(
            at(Spot::Tile(Tile::Power), Way::Up),
            Spot::Tile(Tile::Plane)
        );
        let light = Spot::Slider(Slider::Brightness);
        assert_eq!(at(Spot::Tile(Tile::Access), Way::Down), light);
        assert_eq!(at(light, Way::Down), Spot::Slider(Slider::Volume));
        assert_eq!(at(Spot::Gear, Way::Down), Spot::Gear);
        // Tab goes through everything and comes back.
        let mut from = None;
        for (spot, _) in spots.iter().chain(&spots[..1]) {
            from = next(&spots, from, false);
            assert_eq!(from, Some(*spot));
        }
        assert_eq!(next(&spots, from, true), Some(Spot::Gear));
    }

    #[test]
    fn a_slider_goes_from_end_to_end() {
        let shape = full();
        let r = shape.track(Slider::Volume);
        assert_eq!(shape.percent(Slider::Volume, r.x - 5.0), 0);
        assert_eq!(shape.percent(Slider::Volume, r.x + r.w / 2.0), 50);
        assert_eq!(shape.percent(Slider::Volume, r.x + r.w + 5.0), 100);
    }

    #[test]
    fn pages_are_bounded_and_say_what_happens() {
        let network = |i: usize| Network {
            name: format!("n{i}"),
            connected: i == 0,
            signal: Some(50),
        };
        let mut s = State {
            networks: (0..20).map(network).collect(),
            attempt: Some(Attempt {
                name: "n3".into(),
                failed: true,
            }),
            ..laptop()
        };
        let all = lines(Page::Wifi, &s, 6, false);
        assert_eq!(all.len(), 6);
        assert_eq!(all[0].text, "n3: Could not connect");
        assert!(all[1].on && all[1].act.is_none());
        assert_eq!(all[2].act, Some(Act::Connect("n1".into())));
        s.nearby = false;
        let all = lines(Page::Wifi, &s, 6, true);
        assert_eq!((all.len(), &all[5].act), (6, &Some(Act::Find)));
        assert!(!all[1].on);
        s.wifi = Some(false);
        assert_eq!(lines(Page::Wifi, &s, 6, true).len(), 1);

        s.paired = vec![Paired {
            name: "p".into(),
            connected: true,
        }];
        let all = lines(Page::Bluetooth, &s, 6, true);
        assert!(all[0].on && all[0].act.is_none());
        s.outputs = (0..9)
            .map(|i| Audio {
                id: i.to_string(),
                name: "o".into(),
                default: i == 8,
            })
            .collect();
        let all = lines(Page::Output, &s, 6, true);
        assert!(all.len() == 6 && all[0].on);
        assert_eq!(all[1].act, Some(Act::Output("0".into())));
    }
}
