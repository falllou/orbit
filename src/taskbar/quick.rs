//! Quick settings that open from the bar: tiles, brightness, volume, and lists of networks, Bluetooth
//! devices and audio outputs. `tiles` decides what is where.

use super::layout::{self, Area, Side};
use super::shell;
use super::tiles::{self, Act, Line, PAD, Page, Shape, Slider, Spot, Tile, W, Way};
use crate::ambience;
use crate::config::Config;
use crate::controls::{Controls, Power, State, texts};
use crate::fonts::Font;
use crate::icons;
use crate::levels::State as Level;
use crate::logic::Rect;
use crate::look::Look;
use crate::panel::{Align, Canvas, Color, Input, Options, Panel, Text, color};
use crate::widgets::t;
use std::cell::{Cell, RefCell};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::core::Result;

pub const BACK: Color = color(0x0a0a0b, 1.0);
pub const CARD: Color = color(0x1c1c1e, 1.0);
/// Under the pointer.
pub const FAINT: Color = color(0x262628, 1.0);
/// The thin line around a window, a card or a button.
pub const EDGE: Color = color(0xffffff, 0.1);
pub const TEXT: Color = color(0xf5f3ee, 1.0);
pub const SOFT: Color = color(0xa8a7a3, 1.0);
/// A text on `accent`.
pub const DARK: Color = color(0x0a0a0b, 1.0);

thread_local! {
    static LOOK: Cell<Option<Look>> = const { Cell::new(None) };
    static ACCENT: Cell<Color> = const { Cell::new(color(0xf0eee8, 1.0)) };
    /// What the last panel had: the next one opens at its size, before Windows answers.
    static BEFORE: RefCell<(Vec<Tile>, bool)> = const { RefCell::new((Vec::new(), false)) };
}

/// What is on or chosen: off-white, or the colour the user chose for the island.
pub fn accent() -> Color {
    ACCENT.get()
}

/// For `Options::look`, in all that the bar and the menus draw: black without an ambience.
pub fn look() -> Option<Look> {
    LOOK.get()
}

/// Reads the colours again.
// shortcut: a new colour shows once something of the bar opens; a note from the island would be
// at once.
pub fn read_accent() {
    let now = ambience::current();
    LOOK.set(now.map(|a| Look::new(a.theme, None)));
    let accent = match now {
        // As it is for the black theme: `look` turns it with the rest.
        Some(a) => Some(a.accent()),
        None => Config::load(crate::store::path("")).island().look.accent,
    };
    if let Some([r, g, b]) = accent {
        ACCENT.set(Color { r, g, b, a: 1.0 });
    } else {
        ACCENT.set(color(0xf0eee8, 1.0));
    }
}

pub enum Answer {
    Nothing,
    Close,
    Volume(u8),
    Mute,
    Brightness(u8),
}

pub struct Quick {
    pub panel: Panel,
    pub bar: usize,
    controls: Controls,
    /// Where the bar is, and the pixel it opens from.
    from: (Side, Area, f32, i32),
    placed: Option<(i32, i32, f32)>,
    /// What Windows gave since the panel opened.
    known: Vec<Tile>,
    view: View,
    pressed: Option<Spot>,
}

/// All that is drawn, but for the levels.
#[derive(Default)]
struct View {
    state: State,
    shape: Shape,
    page: Option<Page>,
    lines: Vec<Line>,
    spots: Vec<(Spot, Rect)>,
    hover: Option<Spot>,
    /// What the keyboard is on, once it was used.
    focus: Option<Spot>,
    /// The slider that is held, and where: Windows follows a little later.
    drag: Option<(Slider, u8)>,
    fr: bool,
}

impl View {
    fn update(&mut self, state: State, level: &Level, outputs: bool) {
        self.shape.tiles = tiles::tiles(&state, &self.shape.tiles);
        self.shape.brightness = level.brightness.is_some();
        self.shape.volume = level.volume.is_some();
        self.shape.outputs = outputs;
        self.state = state;
        self.lay();
    }

    fn lay(&mut self) {
        (self.lines, self.spots) = match self.page {
            None => (Vec::new(), self.shape.main()),
            Some(page) => {
                let lines = tiles::lines(page, &self.state, self.shape.room(), self.fr);
                let spots = self.shape.page(&lines);
                (lines, spots)
            }
        };
        let there = |s: &Spot| self.spots.iter().any(|(o, _)| o == s);
        self.focus = self.focus.filter(there);
        self.hover = self.hover.filter(there);
    }

    fn turn(&mut self, page: Option<Page>) {
        let before = std::mem::replace(&mut self.page, page);
        self.hover = None;
        self.focus = self.focus.and(match page {
            Some(_) => Some(Spot::Back),
            None => before.map(Spot::Unfold),
        });
        self.lay();
    }
}

impl Drop for Quick {
    fn drop(&mut self) {
        BEFORE.set((self.known.clone(), self.view.shape.outputs));
    }
}

impl Quick {
    /// `notify` runs on another thread when `show` has something new to draw.
    pub fn open(
        bar: usize,
        from: (Side, Area, f32, i32),
        fr: bool,
        notify: impl Fn() + Send + 'static,
    ) -> Result<Quick> {
        let (tiles, outputs) = BEFORE.with_borrow(Clone::clone);
        Ok(Quick {
            panel: Panel::new(Options {
                keyboard: true,
                look: look(),
                ..Default::default()
            })?,
            bar,
            controls: Controls::open(notify),
            from,
            placed: None,
            known: Vec::new(),
            view: View {
                shape: Shape {
                    tiles,
                    outputs,
                    ..Default::default()
                },
                fr,
                ..Default::default()
            },
            pressed: None,
        })
    }

    pub fn show(&mut self, level: &Level) -> Result<()> {
        let state = self.controls.state();
        self.known = tiles::tiles(&state, &self.known);
        // Before they are read, the button of the last time keeps its place.
        let unread = state.outputs.is_empty() && self.view.shape.outputs;
        let outputs = state.outputs.len() > 1 || unread;
        self.view.update(state, level, outputs);
        self.draw(level)
    }

    fn draw(&mut self, level: &Level) -> Result<()> {
        let h = self.view.shape.height();
        let (side, screen, scale, at) = self.from;
        let (x, y) = layout::flyout(side, screen, scale, at, W, h);
        if self.placed != Some((x, y, h)) {
            self.panel.place(x, y, W, h)?;
            self.placed = Some((x, y, h));
        }
        let view = &self.view;
        self.panel.draw(|c| paint(c, view, level))
    }

    pub fn input(&mut self, input: Input, level: &Level) -> Answer {
        let before = (
            self.view.hover,
            self.view.focus,
            self.view.page,
            self.view.drag,
        );
        let answer = self.react(input, level);
        let view = &self.view;
        // Nothing to draw for a slider let go: the news of Windows follows, and would come too late.
        let let_go = before.3.is_some() && view.drag.is_none();
        if !let_go && before != (view.hover, view.focus, view.page, view.drag) {
            let _ = self.draw(level);
        }
        answer
    }

    fn react(&mut self, input: Input, level: &Level) -> Answer {
        let v = &mut self.view;
        match input {
            Input::Blur | Input::Close => return Answer::Close,
            Input::Key(VK_ESCAPE) if v.page.is_some() => v.turn(None),
            Input::Key(VK_ESCAPE) => return Answer::Close,
            Input::Move(x, y) => match v.drag {
                Some((slider, old)) => {
                    let new = v.shape.percent(slider, x);
                    v.drag = Some((slider, new));
                    if new != old {
                        return set(slider, new);
                    }
                }
                None => v.hover = tiles::hit(&v.spots, x, y),
            },
            Input::Leave => v.hover = None,
            Input::Down(x, y) => {
                v.focus = None;
                self.pressed = tiles::hit(&v.spots, x, y);
                if let Some(Spot::Slider(slider)) = self.pressed {
                    let new = v.shape.percent(slider, x);
                    v.drag = Some((slider, new));
                    return set(slider, new);
                }
            }
            Input::Up(x, y) => {
                let pressed = self.pressed.take();
                if v.drag.take().is_none() && pressed == tiles::hit(&v.spots, x, y) {
                    return pressed.map_or(Answer::Nothing, |s| self.press(s));
                }
            }
            Input::Wheel(delta) => {
                let slider = match v.hover {
                    Some(Spot::Slider(slider)) => slider,
                    _ => Slider::Volume,
                };
                return nudge(slider, level, -delta.signum());
            }
            Input::Key(VK_TAB) => v.focus = tiles::next(&v.spots, v.focus, shift()),
            Input::Key(key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)) => {
                let (way, by) = match key {
                    VK_LEFT => (Way::Left, -1),
                    VK_RIGHT => (Way::Right, 1),
                    VK_UP => (Way::Up, 0),
                    _ => (Way::Down, 0),
                };
                match v.focus {
                    Some(Spot::Slider(slider)) if by != 0 => return nudge(slider, level, by),
                    _ => v.focus = tiles::go(&v.spots, v.focus, way),
                }
            }
            Input::Key(VK_RETURN | VK_SPACE) => match v.focus {
                Some(Spot::Slider(Slider::Volume)) => return Answer::Mute,
                Some(spot) => return self.press(spot),
                None => {}
            },
            _ => {}
        }
        Answer::Nothing
    }

    fn press(&mut self, spot: Spot) -> Answer {
        let (v, c) = (&mut self.view, &self.controls);
        let s = &v.state;
        let page = |address| {
            shell::open_page(address);
            Answer::Close
        };
        match spot {
            Spot::Mute => return Answer::Mute,
            Spot::Gear => return page("ms-settings:"),
            Spot::More => return v.page.map_or(Answer::Nothing, |p| page(p.address())),
            Spot::Back => v.turn(None),
            Spot::Unfold(to) => v.turn(Some(to)),
            Spot::Line(i) => match v.lines.get(i).and_then(|l| l.act.as_ref()) {
                Some(Act::Connect(name)) => c.connect(name),
                Some(Act::Output(id)) => c.set_default(id),
                Some(Act::Find) => c.find_networks(),
                None => {}
            },
            Spot::Tile(tile) => {
                if let Some(address) = tile.opens() {
                    return page(address);
                }
                // Nothing before Windows tells how it is.
                match tile {
                    Tile::Wifi => _ = s.wifi.map(|on| c.set_wifi(!on)),
                    Tile::Bluetooth => _ = s.bluetooth.map(|on| c.set_bluetooth(!on)),
                    Tile::Night => _ = s.night.map(|n| c.set_night(!n.on)),
                    Tile::Quiet => _ = s.quiet.map(|on| c.set_quiet(!on)),
                    Tile::Power => _ = s.power.map(|now| c.set_power(after(now))),
                    Tile::Plane | Tile::Access | Tile::Captions => {}
                }
            }
            Spot::Slider(_) => {}
        }
        Answer::Nothing
    }
}

fn after(power: Power) -> Power {
    match power {
        Power::Efficiency => Power::Balanced,
        Power::Balanced => Power::Performance,
        Power::Performance => Power::Efficiency,
    }
}

fn set(slider: Slider, percent: u8) -> Answer {
    match slider {
        Slider::Brightness => Answer::Brightness(percent),
        Slider::Volume => Answer::Volume(percent),
    }
}

/// One notch of the wheel, or one press of an arrow.
fn nudge(slider: Slider, level: &Level, way: i32) -> Answer {
    match (slider, level.brightness) {
        (Slider::Volume, _) => step(level, way * 2),
        (_, Some(b)) => Answer::Brightness((b as i32 + way * 5).clamp(0, 100) as u8),
        _ => Answer::Nothing,
    }
}

pub fn step(level: &Level, by: i32) -> Answer {
    match level.volume {
        Some(v) => Answer::Volume((v.percent as i32 + by).clamp(0, 100) as u8),
        None => Answer::Nothing,
    }
}

pub fn shift() -> bool {
    unsafe { GetKeyState(VK_SHIFT.0 as i32) < 0 }
}

pub fn style(size: f32, color: Color) -> Text {
    Text {
        size,
        color,
        ..Default::default()
    }
}

/// As much of a long text as fits, with dots where it is cut.
pub fn cut(c: &Canvas, text: &str, w: f32, h: f32, look: &Text) -> String {
    let start = |n: usize| {
        text.chars()
            .take(n)
            .collect::<String>()
            .trim_end()
            .to_string()
    };
    let fits = |text: &str| c.measure(text, w, look).1 <= h + 1.0;
    if text.is_empty() || fits(text) {
        return text.into();
    }
    let (mut some, mut all) = (0, text.chars().count());
    while all - some > 1 {
        let middle = (some + all) / 2;
        if fits(&(start(middle) + "…")) {
            some = middle;
        } else {
            all = middle;
        }
    }
    start(some) + "…"
}

/// The background of a window of the bar, with its thin line.
pub fn back(c: &Canvas, r: Rect, radius: f32) {
    c.fill(r, radius, BACK);
    line_around(c, r, radius, EDGE);
}

/// A line one unit wide, inside of the edge.
pub fn line_around(c: &Canvas, r: Rect, radius: f32, color: Color) {
    let inside = Rect {
        x: r.x + 0.5,
        y: r.y + 0.5,
        w: r.w - 1.0,
        h: r.h - 1.0,
    };
    c.outline(inside, radius - 0.5, 1.0, color);
}

/// A text of `icons` in the middle of `r`.
pub fn icon(c: &Canvas, picture: &str, r: Rect, size: f32, color: Color) {
    let look = Text {
        font: Font::Icon,
        align: Align::Center,
        ..style(size, color)
    };
    c.text(picture, r, &look);
}

/// How loud it is.
pub fn speaker(level: &Level) -> &'static str {
    match level.volume {
        None => icons::VOLUME_X,
        Some(v) if v.muted => icons::VOLUME_X,
        Some(v) => match v.percent {
            0 => icons::VOLUME,
            1..=50 => icons::VOLUME_1,
            _ => icons::VOLUME_2,
        },
    }
}

fn paint(c: &Canvas, v: &View, level: &Level) {
    let all = Rect {
        x: 0.0,
        y: 0.0,
        w: c.w,
        h: c.h,
    };
    back(c, all, 20.0);
    let foot = c.h - tiles::FOOT;
    c.line((PAD, foot), (c.w - PAD, foot), 1.0, EDGE);
    for (spot, r) in &v.spots {
        let over = v.hover == Some(*spot);
        match spot {
            Spot::Tile(tile) => draw_tile(c, v, *tile, *r),
            Spot::Slider(slider) => draw_slider(c, v, level, *slider),
            Spot::Line(_) | Spot::More if over => c.fill(*r, 10.0, CARD),
            Spot::Unfold(Page::Output) => button(c, icons::SPEAKER, *r, over),
            Spot::Mute => button(c, speaker(level), *r, over),
            Spot::Gear => button(c, icons::SETTINGS, *r, over),
            Spot::Back => button(c, icons::ARROW_LEFT, *r, over),
            _ => {}
        }
    }
    match v.page {
        Some(page) => draw_page(c, v, page),
        None => draw_battery(c, level, v.fr),
    }
    if let Some((spot, r)) = v.spots.iter().find(|s| Some(s.0) == v.focus) {
        let radius = match spot {
            Spot::Tile(_) | Spot::Unfold(Page::Wifi | Page::Bluetooth) => 14.0,
            _ => 10.0,
        };
        let around = Rect {
            x: r.x - 2.5,
            y: r.y - 2.5,
            w: r.w + 5.0,
            h: r.h + 5.0,
        };
        c.outline(around, radius + 2.5, 2.0, TEXT);
    }
}

fn button(c: &Canvas, picture: &str, r: Rect, over: bool) {
    if over {
        c.fill(r, 10.0, FAINT);
    }
    icon(c, picture, r, 17.0, TEXT);
}

/// `r` is the part that switches: the one that unfolds is at its right.
fn draw_tile(c: &Canvas, v: &View, tile: Tile, r: Rect) {
    let (s, fr) = (&v.state, v.fr);
    let words = texts(fr);
    let (picture, name, on) = match tile {
        Tile::Wifi if s.wifi == Some(false) => (icons::WIFI_OFF, words.wifi, false),
        Tile::Wifi => (icons::WIFI, words.wifi, s.wifi == Some(true)),
        Tile::Bluetooth => (icons::BLUETOOTH, words.bluetooth, s.bluetooth == Some(true)),
        Tile::Plane => (icons::PLANE, t(fr, "Mode avion", "Airplane mode"), false),
        Tile::Night => (icons::MOON, words.night, s.night.is_some_and(|n| n.on)),
        Tile::Quiet if s.quiet == Some(true) => (icons::BELL_OFF, words.quiet, true),
        Tile::Quiet => (icons::BELL, words.quiet, false),
        // Lit when it is not the usual one.
        Tile::Power => match s.power.unwrap_or(Power::Balanced) {
            Power::Efficiency => (icons::BATTERY_MEDIUM, words.efficiency, true),
            Power::Balanced => (icons::GAUGE, words.balanced, false),
            Power::Performance => (icons::ZAP, words.performance, true),
        },
        Tile::Access => {
            let name = t(fr, "Accessibilité", "Accessibility");
            (icons::ACCESSIBILITY, name, false)
        }
        Tile::Captions => (
            icons::CAPTIONS,
            t(fr, "Sous-titres", "Live captions"),
            false,
        ),
    };
    let unfold = tile.page().map(Spot::Unfold);
    let part = v.spots.iter().find(|s| Some(s.0) == unfold).map(|s| s.1);
    let whole = Rect {
        w: r.w + part.map_or(0.0, |p| p.w),
        ..r
    };
    let ink = if on { DARK } else { TEXT };
    let ground = if on { accent() } else { CARD };
    c.fill(whole, 14.0, ground);
    let over = match v.hover {
        Some(Spot::Tile(o)) if o == tile => Some(r),
        o if o.is_some() && o == unfold => part,
        _ => None,
    };
    if let Some(over) = over {
        c.clip(over, || c.fill(whole, 14.0, Color { a: 0.12, ..ink }));
    }
    if !on {
        line_around(c, whole, 14.0, EDGE);
    }
    icon(c, picture, r, 18.0, ink);
    if let Some(part) = part {
        let (top, bottom) = (r.y + 10.0, r.y + r.h - 10.0);
        c.line(
            (part.x, top),
            (part.x, bottom),
            1.0,
            Color { a: 0.2, ..ink },
        );
        icon(c, icons::CHEVRON_RIGHT, part, 16.0, ink);
    }
    if tile.opens().is_some() {
        let corner = Rect {
            x: r.x + r.w - 20.0,
            y: r.y + 5.0,
            w: 14.0,
            h: 14.0,
        };
        icon(c, icons::EXTERNAL_LINK, corner, 10.0, SOFT);
    }
    let label = Rect {
        x: whole.x - 3.0,
        y: r.y + r.h + 4.0,
        w: whole.w + 6.0,
        h: 16.0,
    };
    let look = Text {
        align: Align::Center,
        ..style(12.0, if on { TEXT } else { SOFT })
    };
    c.text(name, label, &look);
}

fn draw_slider(c: &Canvas, v: &View, level: &Level, slider: Slider) {
    let held = v.drag.filter(|d| d.0 == slider).map(|d| d.1);
    let percent = held.or(slider.value(level)).unwrap_or(0).min(100);
    let track = v.shape.track(slider);
    let middle = track.y + track.h / 2.0;
    if slider == Slider::Brightness {
        let r = Rect {
            x: PAD - 4.0,
            y: middle - 16.0,
            w: 32.0,
            h: 32.0,
        };
        icon(c, icons::SUN, r, 17.0, TEXT);
    }
    let muted = slider == Slider::Volume && level.volume.is_some_and(|v| v.muted);
    let ink = if muted { SOFT } else { accent() };
    c.fill(track, 2.5, color(0xffffff, 0.18));
    let w = track.w * percent as f32 / 100.0;
    c.fill(Rect { w, ..track }, 2.5, ink);
    let big = held.is_some() || v.hover == Some(Spot::Slider(slider));
    c.circle((track.x + w, middle), if big { 8.0 } else { 6.5 }, ink);
    let number = Rect {
        x: track.x + track.w + 8.0,
        y: middle - 10.0,
        w: 28.0,
        h: 20.0,
    };
    let look = Text {
        font: Font::Mono,
        align: Align::Right,
        ..style(12.0, SOFT)
    };
    c.text(&percent.to_string(), number, &look);
}

fn draw_battery(c: &Canvas, level: &Level, fr: bool) {
    let Some(b) = level.battery else {
        return;
    };
    let picture = match b.percent {
        _ if b.plugged => icons::BATTERY_CHARGING,
        0..=20 => icons::BATTERY_LOW,
        21..=60 => icons::BATTERY_MEDIUM,
        _ => icons::BATTERY_FULL,
    };
    let r = Rect {
        x: PAD - 4.0,
        y: c.h - tiles::FOOT + 7.0,
        w: 32.0,
        h: 32.0,
    };
    icon(c, picture, r, 18.0, TEXT);
    let text = Rect {
        x: r.x + 38.0,
        w: 80.0,
        ..r
    };
    let percent = format!("{}{}", b.percent, t(fr, " %", "%"));
    c.text(&percent, text, &style(12.5, TEXT));
}

fn draw_page(c: &Canvas, v: &View, page: Page) {
    let title = Rect {
        x: 50.0,
        y: 10.0,
        w: c.w - 50.0 - PAD,
        h: 32.0,
    };
    let bold = Text {
        bold: true,
        ..style(14.0, TEXT)
    };
    c.text(page.title(v.fr), title, &bold);
    let picture = match page {
        Page::Wifi => icons::WIFI,
        Page::Bluetooth => icons::BLUETOOTH,
        Page::Output => icons::SPEAKER,
    };
    for (i, line) in v.lines.iter().enumerate() {
        let r = tiles::line(i);
        if line.note {
            let look = Text {
                wrap: true,
                ..style(12.0, SOFT)
            };
            let w = r.w - 12.0;
            let h = c.measure(&line.text, w, &look).1.min(r.h);
            let text = Rect {
                x: r.x + 6.0,
                y: r.y + (r.h - h) / 2.0,
                w,
                h,
            };
            c.text(&line.text, text, &look);
            continue;
        }
        let find = line.act == Some(Act::Find);
        let picture = if find { icons::SEARCH } else { picture };
        let bright = line.on || line.act.is_some();
        draw_line(c, r, picture, &line.text, if bright { TEXT } else { SOFT });
        let end = r.x + r.w - 28.0;
        if line.on {
            let mark = Rect {
                x: end,
                w: 24.0,
                ..r
            };
            icon(c, icons::CHECK, mark, 16.0, accent());
        }
        let look = Text {
            font: Font::Mono,
            align: Align::Right,
            ..style(11.5, SOFT)
        };
        let detail = Rect {
            x: end - 44.0,
            w: 42.0,
            ..r
        };
        c.text(&line.detail, detail, &look);
    }
    if let Some((_, r)) = v.spots.iter().find(|s| s.0 == Spot::More) {
        let more = t(v.fr, "Plus de réglages", "More settings");
        draw_line(c, *r, icons::EXTERNAL_LINK, more, TEXT);
    }
}

fn draw_line(c: &Canvas, r: Rect, picture: &str, text: &str, ink: Color) {
    icon(c, picture, Rect { w: 32.0, ..r }, 16.0, ink);
    let text_at = Rect {
        x: r.x + 36.0,
        w: r.w - 36.0 - 74.0,
        ..r
    };
    c.text(text, text_at, &style(13.0, ink));
}

/// `--probe-quick`: draws the panel with made-up data, each picture as `%TEMP%\orbit-quick-….bmp`.
/// Nothing of the PC is read or changed.
pub fn probe() -> Result<()> {
    read_accent();
    use crate::controls::{Attempt, Audio, Network, Paired};
    use crate::levels::{Battery, Volume};
    use crate::nightlight::NightLight;
    let network = |name: &str, connected, signal| Network {
        name: name.into(),
        connected,
        signal,
    };
    let output = |id: &str, name: &str, default| Audio {
        id: id.into(),
        name: name.into(),
        default,
    };
    let paired = |name: &str, connected| Paired {
        name: name.into(),
        connected,
    };
    let laptop = State {
        wifi: Some(true),
        nearby: true,
        networks: vec![
            network("Alpha", true, Some(92)),
            network("Un réseau au nom vraiment très long", false, Some(100)),
            network("Gamma", false, Some(38)),
        ],
        attempt: Some(Attempt {
            name: "Gamma".into(),
            failed: false,
        }),
        bluetooth: Some(false),
        night: Some(NightLight {
            on: true,
            strength: Some(40),
        }),
        quiet: Some(false),
        power: Some(Power::Performance),
        outputs: vec![
            output("1", "Haut-parleurs", true),
            output("2", "Casque sans fil au nom long", false),
        ],
        ..Default::default()
    };
    let refused = State {
        networks: (1..12)
            .map(|i| network(&format!("Alpha {i}"), false, None))
            .collect(),
        nearby: false,
        location_refused: true,
        attempt: Some(Attempt {
            name: "Un réseau au nom vraiment très long".into(),
            failed: true,
        }),
        bluetooth: Some(true),
        paired: vec![paired("Casque", true), paired("Souris", false)],
        ..laptop.clone()
    };
    let desktop = State {
        wifi: None,
        bluetooth: Some(true),
        power: Some(Power::Balanced),
        outputs: vec![output("1", "Haut-parleurs", true)],
        ..laptop.clone()
    };
    let far = State {
        attempt: None,
        location_refused: false,
        ..refused.clone()
    };
    let off = State {
        wifi: Some(false),
        ..laptop.clone()
    };
    let volume = Some(Volume {
        percent: 64,
        muted: false,
    });
    let full = Level {
        volume,
        brightness: Some(70),
        battery: Some(Battery {
            percent: 98,
            plugged: true,
            charging: true,
        }),
        ..Default::default()
    };
    let bare = Level {
        volume: volume.map(|v| Volume { muted: true, ..v }),
        ..Default::default()
    };
    let (wifi, light) = (Spot::Tile(Tile::Wifi), Spot::Slider(Slider::Brightness));
    let scenes = [
        ("laptop", &laptop, &full, None, None, None),
        ("keyboard", &laptop, &full, None, Some(light), Some(wifi)),
        ("desktop", &desktop, &bare, None, None, None),
        (
            "networks",
            &laptop,
            &full,
            Some(Page::Wifi),
            Some(Spot::Line(2)),
            None,
        ),
        ("no-location", &refused, &full, Some(Page::Wifi), None, None),
        (
            "find",
            &far,
            &full,
            Some(Page::Wifi),
            None,
            Some(Spot::Back),
        ),
        ("wifi-off", &off, &full, Some(Page::Wifi), None, None),
        (
            "bluetooth",
            &refused,
            &full,
            Some(Page::Bluetooth),
            None,
            None,
        ),
        (
            "outputs",
            &laptop,
            &full,
            Some(Page::Output),
            Some(Spot::More),
            None,
        ),
    ];
    let mut panel = Panel::new(Options {
        look: look(),
        ..Default::default()
    })?;
    for (language, fr) in [("fr", true), ("en", false)] {
        for (name, state, level, page, hover, focus) in &scenes {
            let mut view = View {
                page: *page,
                hover: *hover,
                focus: *focus,
                fr,
                ..Default::default()
            };
            view.update((*state).clone(), level, state.outputs.len() > 1);
            panel.place(0, 0, W, view.shape.height())?;
            panel.draw(|c| paint(c, &view, level))?;
            let file = format!("orbit-quick-{language}-{name}.bmp");
            panel.save(&std::env::temp_dir().join(file))?;
        }
    }
    Ok(())
}
