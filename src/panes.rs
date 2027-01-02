//! Tabs of the open island: board, sites, phone, calls, and agents once there are some.
//!
//! Each is plain data (`Pane`) that draws itself under the row of icons, says how high it is, and
//! what is under the pointer. A click gives a `PaneAct`: most are an `Act` the hub already does.
//! `Board` keeps what lives behind the first one: the focus timer, the weather and the load.

use crate::widgets::Timer;

/// Minutes of the pause after each round.
const REST: u32 = 5;
const STEP: u32 = 5;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FocusAct {
    Toggle,
    Less,
    More,
    /// Back to the start of a round.
    Reset,
}

/// Rounds of work, each with a pause after it. Times are in seconds, on any clock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Focus {
    minutes: u32,
    pause: bool,
    timer: Timer,
}

impl Default for Focus {
    fn default() -> Focus {
        Focus::round(25)
    }
}

impl Focus {
    fn round(minutes: u32) -> Focus {
        Focus {
            minutes,
            pause: false,
            timer: Timer {
                left: f64::from(minutes * 60),
                until: None,
            },
        }
    }

    fn full(&self) -> f64 {
        f64::from(60 * if self.pause { REST } else { self.minutes })
    }

    /// Whether `Reset` would change something.
    fn begun(&self) -> bool {
        *self != Focus::round(self.minutes)
    }

    fn act(&mut self, act: FocusAct, now: f64) {
        let minutes = match act {
            FocusAct::Toggle => return self.timer.click(now, self.full()),
            FocusAct::Reset => return *self = Focus::round(self.minutes),
            FocusAct::Less => self.minutes.saturating_sub(STEP).max(STEP),
            FocusAct::More => (self.minutes + STEP).min(120),
        };
        let more = f64::from(minutes) * 60.0 - f64::from(self.minutes) * 60.0;
        self.minutes = minutes;
        // A pause keeps its length: the change is for the next round.
        if !self.pause {
            let left = (self.timer.left(now) + more).max(60.0);
            self.timer.left = left;
            self.timer.until = self.timer.until.map(|_| now + left);
        }
    }

    /// True once at the end of a round, whose pause starts, and of a pause.
    fn rings(&mut self, now: f64) -> bool {
        if !self.timer.rings(now) {
            return false;
        }
        if self.pause {
            *self = Focus::round(self.minutes);
        } else {
            self.pause = true;
            self.timer.click(now, self.full());
            self.timer.click(now, self.full());
        }
        true
    }
}

/// Number of the week, from 1: the first one holds the first Thursday of its year.
fn week(day: i64) -> i64 {
    let thursday = day - crate::when::weekday(day) + 3;
    let (year, ..) = crate::when::date(thursday);
    (thursday - crate::when::days(year, 1, 1)) / 7 + 1
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::agents::{self, Agent, Choice, Mark, Pick, State, Step};
    use crate::call_apps::{self, App, Do as CallDo, Kind, Live, People, Person, Ring};
    use crate::controls::Audio;
    use crate::drawer::Site;
    use crate::extras::Do;
    use crate::face::{self, Mood};
    use crate::fonts::Font;
    use crate::home::Square;
    use crate::hub::Act;
    use crate::icons;
    use crate::levels::Volume;
    use crate::logic::{self, Rect, Tab};
    use crate::look::{Look, Theme, rgb};
    use crate::panel::{self, Align, Canvas, Color, Input, Panel, Text, color};
    use crate::perf::{Load, Sampler, Wanted};
    use crate::rest::Sky;
    use crate::widgets::draw::fill_picture;
    use crate::widgets::online::sky_of;
    use crate::{band, prompt, when};
    use std::collections::VecDeque;
    use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::core::Result;
    use windows_numerics::{Matrix3x2, Vector2};

    const CARD: Color = color(0x1c1c1e, 1.0);
    const OVER: Color = color(0x262628, 1.0);
    /// A button on a card.
    const CHIP: Color = color(0x2c2c2e, 1.0);
    const CHIP_OVER: Color = color(0x3a3a3c, 1.0);
    const BACK: Color = color(0x0a0a0b, 1.0);
    const TEXT: Color = color(0xf5f3ee, 1.0);
    const SOFT: Color = color(0xa8a7a3, 1.0);
    const LIGHT: Color = color(0xf0eee8, 1.0);
    const LINE: Color = color(0xffffff, 0.09);
    const EDGE: Color = color(0xffffff, 0.1);

    /// Room of the row of icons, drawn by the island.
    pub const TOP: f32 = 34.0;
    const SIDE: f32 = 20.0;
    const GAP: f32 = 10.0;
    /// Under the content, for the round corners of the island.
    const BOTTOM: f32 = 16.0;
    /// Of a card of the board.
    const HIGH: f32 = 90.0;
    const COLUMNS: usize = 3;
    const SITE: f32 = 57.0;
    const SITE_GAP: f32 = 8.0;
    /// Lines of sites seen at once.
    const LINES: usize = 3;

    /// What a click asks for.
    #[derive(Clone, Debug, PartialEq)]
    pub enum PaneAct {
        /// To give to `Hub::act`. Its menu, if any, is the one of `Hub::menu`.
        Hub(Act),
        /// To give to `Board::act`.
        Focus(FocusAct),
        /// See `ask_city`.
        City,
        /// Shows another tab.
        Open(Tab),
        /// Plays the music, or pauses it.
        Play,
        /// Locks the session of Windows.
        Lock,
        /// Unfolds or folds a list of devices: `CallsView::open`.
        Pick(Side),
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Side {
        Output,
        Input,
    }

    pub enum Pane {
        /// These two take the place of a tab during a call.
        Ring(RingView),
        InCall(InCallView),
        Board(BoardView),
        Sites(SitesView),
        Phone(PhoneView),
        Calls(CallsView),
        Agents(Box<AgentsView>),
    }

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub enum Weather {
        #[default]
        NoCity,
        Waiting,
        /// No server knows the city.
        Unknown,
        Known {
            degrees: f64,
            code: u32,
            day: bool,
            /// Highest and lowest of the day.
            range: Option<(f64, f64)>,
        },
    }

    /// What a square of the home shows.
    #[derive(Clone, Debug, PartialEq)]
    pub enum Cell {
        Date,
        Focus,
        Weather,
        Load,
        Tab(Peek),
    }

    /// A look into another tab: its name, how much there is, and two lines.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Peek {
        pub icon: &'static str,
        pub name: &'static str,
        pub count: usize,
        pub text: String,
        pub sub: String,
        /// The music plays, or is paused. `None` without a button for it.
        pub playing: Option<bool>,
        pub tab: Tab,
    }

    /// The round button in the middle of the home. `on` when what it does is under way.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Center {
        pub icon: &'static str,
        pub on: bool,
        pub act: PaneAct,
    }

    pub struct BoardView {
        pub cells: Box<[Cell; 4]>,
        pub center: Center,
        pub french: bool,
        /// Number of the local day, from 1970.
        pub today: i64,
        /// Seconds from 1970, for the timer.
        pub now: f64,
        pub focus: Focus,
        pub city: String,
        pub weather: Weather,
        /// One a second, the last one now.
        pub loads: Vec<Load>,
    }

    pub struct SitesView {
        pub french: bool,
        /// The web drawer is on: without it, no site opens.
        pub on: bool,
        pub sites: Vec<Site>,
        /// First line shown. A larger one than the last possible is brought back.
        pub first: usize,
    }

    pub struct PhoneView {
        pub french: bool,
        pub on: bool,
        /// Names of the phones the user accepted.
        pub devices: Vec<String>,
    }

    pub struct CallsView {
        pub french: bool,
        /// From `calls::State`: whether every microphone is off, `None` without any.
        pub muted: Option<bool>,
        /// The call going on, already in words: its app and its time.
        pub call: Option<String>,
        /// From `controls::State`.
        pub outputs: Vec<Audio>,
        pub inputs: Vec<Audio>,
        /// The list that is unfolded.
        pub open: Option<Side>,
        pub volume: Option<Volume>,
        /// Of the microphone during its test, 0 to 1.
        pub level: Option<f32>,
        pub test_failed: bool,
        /// The preview is open.
        pub camera: bool,
    }

    pub struct RingView {
        pub french: bool,
        pub ring: Ring,
    }

    pub struct InCallView {
        pub french: bool,
        pub call: Live,
        pub time: String,
        /// From `calls::State`: whether every microphone is off.
        pub cut: Option<bool>,
    }

    pub struct AgentsView {
        pub french: bool,
        /// Names of the agents that are connected.
        pub links: Vec<&'static str>,
        pub mood: Mood,
        /// Seconds on any clock, for the eyes. `None` keeps them still.
        pub time: Option<f64>,
        /// When this was read.
        pub at: Instant,
        /// The agents, those that wait for the user first, then what the scripts show.
        pub chips: Vec<Chip>,
        /// First chip shown.
        pub first: usize,
        /// The agent shown under the chips. `None` while there is none.
        pub shown: Option<Agent>,
        pub question: Option<Asked>,
    }

    pub struct Chip {
        pub text: String,
        /// `None` for what a script shows.
        pub state: Option<State>,
        pub shown: bool,
        pub act: Act,
    }

    /// See `agents::Question`.
    pub struct Asked {
        pub number: u64,
        pub tool: Step,
        pub lines: Vec<String>,
        pub whole: bool,
        /// What to choose instead of a yes or a no.
        pub choice: Option<Choice>,
        /// The answers chosen so far.
        pub picked: Vec<usize>,
        /// Which one it is, and of how many.
        pub at: usize,
        pub count: usize,
    }

    fn say(french: bool, fr: &'static str, en: &'static str) -> &'static str {
        if french { fr } else { en }
    }

    const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    fn style(size: f32, color: Color) -> Text {
        Text {
            size,
            color,
            ..Default::default()
        }
    }

    fn bold(size: f32, color: Color) -> Text {
        Text {
            bold: true,
            ..style(size, color)
        }
    }

    fn aligned(align: Align, style: Text) -> Text {
        Text { align, ..style }
    }

    fn icon(c: &Canvas, icon: &str, center: (f32, f32), size: f32, color: Color) {
        let place = rect(center.0 - size, center.1 - size, 2.0 * size, 2.0 * size);
        let style = Text {
            font: Font::Icon,
            align: Align::Center,
            ..style(size, color)
        };
        c.text(icon, place, &style);
    }

    /// A line through these points, with round ends.
    fn curve(c: &Canvas, points: &[(f32, f32)], width: f32, color: Color) {
        stroke(c, points, width, c.paint(color));
    }

    pub fn stroke(c: &Canvas, points: &[(f32, f32)], width: f32, brush: &ID2D1Brush) {
        let at = |p: &(f32, f32)| Vector2 { x: p.0, y: p.1 };
        let [first, rest @ ..] = points else {
            return;
        };
        let rest: Vec<Vector2> = rest.iter().map(at).collect();
        let round = D2D1_STROKE_STYLE_PROPERTIES {
            startCap: D2D1_CAP_STYLE_ROUND,
            endCap: D2D1_CAP_STYLE_ROUND,
            lineJoin: D2D1_LINE_JOIN_ROUND,
            miterLimit: 1.0,
            ..Default::default()
        };
        // Without it, the picture lacks a line: nothing worth stopping for.
        let _ = || -> Result<()> {
            unsafe {
                let factory = c.target.GetFactory()?;
                let path = factory.CreatePathGeometry()?;
                let sink = path.Open()?;
                sink.BeginFigure(at(first), D2D1_FIGURE_BEGIN_HOLLOW);
                sink.AddLines(&rest);
                sink.EndFigure(D2D1_FIGURE_END_OPEN);
                sink.Close()?;
                let stroke = factory.CreateStrokeStyle(&round, None)?;
                c.target.DrawGeometry(&path, brush, width, &stroke);
            }
            Ok(())
        }();
    }

    pub fn arc(c: &Canvas, center: (f32, f32), radius: f32, part: f32, width: f32, color: Color) {
        curve(c, &turned(center, radius, part), width, color);
    }

    /// `part` of a turn, from the top.
    pub fn turned(center: (f32, f32), radius: f32, part: f32) -> Vec<(f32, f32)> {
        let count = (part.clamp(0.0, 1.0) * 90.0).ceil() as usize;
        let point = |i: usize| {
            let turn = part * i as f32 / count as f32 * std::f32::consts::TAU;
            (
                center.0 + turn.sin() * radius,
                center.1 - turn.cos() * radius,
            )
        };
        if count == 0 {
            return Vec::new();
        }
        (0..=count).map(point).collect()
    }

    fn dashes(c: &Canvas, r: Rect, radius: f32, color: Color) {
        let dashed = D2D1_STROKE_STYLE_PROPERTIES {
            dashStyle: D2D1_DASH_STYLE_CUSTOM,
            miterLimit: 1.0,
            ..Default::default()
        };
        let shape = rounded(r, radius);
        let _ = || -> Result<()> {
            unsafe {
                let factory = c.target.GetFactory()?;
                let stroke = factory.CreateStrokeStyle(&dashed, Some(&[5.0, 4.0]))?;
                (c.target).DrawRoundedRectangle(&shape, c.paint(color), 1.2, &stroke);
            }
            Ok(())
        }();
    }

    fn rounded(r: Rect, radius: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT {
            rect: edges(r),
            radiusX: radius,
            radiusY: radius,
        }
    }

    fn edges(r: Rect) -> D2D_RECT_F {
        D2D_RECT_F {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        }
    }

    /// From one colour at the left to another at the right.
    fn shade(c: &Canvas, r: Rect, radius: f32, from: Color, to: Color) {
        c.fill(r, radius, to);
        let stops = [(0.0, from), (1.0, to)].map(|(position, color)| D2D1_GRADIENT_STOP {
            position,
            color: c.tint(color),
        });
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: r.x, y: r.y },
            endPoint: Vector2 {
                x: r.x + r.w,
                y: r.y,
            },
        };
        let _ = || -> Result<()> {
            unsafe {
                let stops = c.target.CreateGradientStopCollection(
                    &stops,
                    D2D1_GAMMA_2_2,
                    D2D1_EXTEND_MODE_CLAMP,
                )?;
                let brush = c.target.CreateLinearGradientBrush(&line, None, &stops)?;
                c.target.FillRoundedRectangle(&rounded(r, radius), &brush);
            }
            Ok(())
        }();
    }

    /// A rounded button with a picture before its label, as wide as they are.
    fn pill(c: &Canvas, r: Rect, picture: &str, label: &str, main: bool, over: bool) {
        let (back, front) = match (main, over) {
            (true, false) => (LIGHT, BACK),
            (true, true) => (color(0xffffff, 1.0), BACK),
            (false, false) => (OVER, TEXT),
            (false, true) => (CHIP_OVER, TEXT),
        };
        c.fill(r, r.h / 2.0, back);
        icon(c, picture, (r.x + 21.0, r.y + r.h / 2.0), 17.0, front);
        let label_place = rect(r.x + 36.0, r.y, r.w - 46.0, r.h);
        c.text(label, label_place, &bold(14.0, front));
    }

    /// Room for a `pill`. Nothing can be measured without a canvas: letters have a usual width.
    fn pill_width(label: &str) -> f32 {
        (48.0 + 7.6 * label.chars().count() as f32).round()
    }

    impl Pane {
        /// `w` is the width of the island, the one of its canvas.
        pub fn height(&self, w: f32) -> f32 {
            match self {
                Pane::Ring(_) => TOP + 128.0 + BOTTOM,
                Pane::InCall(_) => TOP + 136.0 + BOTTOM,
                Pane::Board(_) => TOP + 2.0 * HIGH + GAP + BOTTOM,
                Pane::Sites(s) if !s.on => TOP + 94.0 + BOTTOM,
                Pane::Sites(s) => {
                    let lines = s.lines().min(LINES) as f32;
                    // Under them, how to remove one.
                    let hint = if s.sites.is_empty() { -SITE_GAP } else { 22.0 };
                    TOP + lines * (SITE + SITE_GAP) + hint + BOTTOM
                }
                Pane::Phone(p) => p.buttons_y(w) + 32.0 + BOTTOM,
                Pane::Calls(v) => (v.layout(w).last()).map_or(0.0, |(r, _)| r.y + r.h) + BOTTOM,
                Pane::Agents(a) => a.card(w).y + a.card(w).h + BOTTOM,
            }
        }

        /// Everything that can be clicked, the first one on top, for the keyboard too.
        pub fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            match self {
                Pane::Ring(r) => r.spots(w),
                Pane::InCall(v) => v.spots(w),
                Pane::Board(b) => b.spots(w),
                Pane::Sites(s) => s.spots(w),
                Pane::Phone(p) => p.spots(w),
                Pane::Calls(v) => v.spots(w),
                Pane::Agents(a) => a.spots(w),
            }
        }

        pub fn hit(&self, w: f32, x: f32, y: f32) -> Option<PaneAct> {
            let mut spots = self.spots(w).into_iter();
            Some(spots.find(|(r, _)| r.contains(x, y))?.1)
        }

        /// `over` is what `hit` said of the pointer: nothing else depends on it.
        pub fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            match self {
                Pane::Ring(r) => r.draw(c, over),
                Pane::InCall(v) => v.draw(c, over),
                Pane::Board(b) => b.draw(c, over),
                Pane::Sites(s) => s.draw(c, over),
                Pane::Phone(p) => p.draw(c, over),
                Pane::Calls(v) => v.draw(c, over),
                Pane::Agents(a) => a.draw(c, over),
            }
        }
    }

    // The home.

    /// The four cards, line by line.
    fn cards(w: f32) -> [Rect; 4] {
        let wide = (w - 2.0 * SIDE - GAP) / 2.0;
        [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)]
            .map(|(i, j)| rect(SIDE + i * (wide + GAP), TOP + j * (HIGH + GAP), wide, HIGH))
    }

    /// The timer: its ring, then its buttons. The last one is only there once a round has begun.
    fn focus_spots(card: Rect, begun: bool) -> Vec<(Rect, FocusAct)> {
        let y = card.y + 53.0;
        let mut all = vec![
            (
                rect(card.x + 12.0, card.y + 12.0, 66.0, 66.0),
                FocusAct::Reset,
            ),
            (rect(card.x + 88.0, y, 28.0, 28.0), FocusAct::Toggle),
            (rect(card.x + 119.0, y, 28.0, 28.0), FocusAct::Less),
            (rect(card.x + 150.0, y, 28.0, 28.0), FocusAct::More),
        ];
        if begun {
            all.push((rect(card.x + 181.0, y, 28.0, 28.0), FocusAct::Reset));
        }
        all
    }

    const CREDIT: &str = "Open-Meteo";

    impl BoardView {
        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let r = 24.0;
            let middle = (w / 2.0, TOP + HIGH + GAP / 2.0);
            let center = rect(middle.0 - r, middle.1 - r, 2.0 * r, 2.0 * r);
            let mut all = vec![(center, self.center.act.clone())];
            for (r, cell) in cards(w).into_iter().zip(self.cells.iter()) {
                match cell {
                    Cell::Date | Cell::Load => {}
                    Cell::Focus => {
                        let timer = focus_spots(r, self.focus.begun()).into_iter();
                        all.extend(timer.map(|(r, act)| (r, PaneAct::Focus(act))));
                    }
                    Cell::Weather => all.extend(self.sky_spot(r)),
                    Cell::Tab(peek) => {
                        all.extend(peek.playing.map(|_| (play_spot(r), PaneAct::Play)));
                        all.push((r, PaneAct::Open(peek.tab)));
                    }
                }
            }
            all
        }

        fn sky_spot(&self, sky: Rect) -> Option<(Rect, PaneAct)> {
            if let Weather::Known { .. } = self.weather {
                let site = PaneAct::Hub(Act::Show("https://open-meteo.com/".into()));
                return Some((rect(sky.x + 74.0, sky.y + 29.0, 78.0, 16.0), site));
            }
            let label = self.choose();
            let place = rect(sky.x + 15.0, sky.y + 50.0, pill_width(label), 28.0);
            (self.weather != Weather::Waiting).then_some((place, PaneAct::City))
        }

        fn choose(&self) -> &'static str {
            say(self.french, "Choisir ma ville", "Choose my city")
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            for (r, cell) in cards(c.w).into_iter().zip(self.cells.iter()) {
                let own = matches!(cell, Cell::Tab(p) if over == Some(&PaneAct::Open(p.tab)));
                c.fill(r, 20.0, if own { OVER } else { CARD });
                match cell {
                    Cell::Date => self.draw_date(c, r),
                    Cell::Focus => self.draw_focus(c, r, over),
                    Cell::Weather => self.draw_sky(c, r, over),
                    Cell::Load => self.draw_load(c, r),
                    Cell::Tab(peek) => draw_peek(c, r, peek, over),
                }
            }
            let place = self.spots(c.w)[0].0;
            let middle = (place.x + place.w / 2.0, place.y + place.h / 2.0);
            c.circle(middle, 27.0, BACK);
            let (back, front) = match (self.center.on, over == Some(&self.center.act)) {
                (true, false) => (LIGHT, BACK),
                (true, true) => (color(0xffffff, 1.0), BACK),
                (false, false) => (OVER, TEXT),
                (false, true) => (CHIP_OVER, TEXT),
            };
            c.circle(middle, 24.0, back);
            c.outline(place, 24.0, 1.0, EDGE);
            icon(c, self.center.icon, middle, 19.0, front);
        }

        fn draw_date(&self, c: &Canvas, r: Rect) {
            let f = self.french;
            // Seen from another day, it is not called "today".
            let name = when::day_name(self.today, self.today - 2, f).to_uppercase();
            let mut words = name.split(' ');
            let day = words.next().unwrap_or("");
            let month = words.find(|w| w.parse::<u32>().is_err()).unwrap_or("");
            let number = when::date(self.today).2.to_string();
            let big = bold(35.0, TEXT);
            let x = r.x + 15.0;
            c.text(&number, rect(x, r.y + 8.0, 60.0, 38.0), &big);
            let beside = x + c.measure(&number, 100.0, &big).0 + 8.0;
            c.text(day, rect(beside, r.y + 9.0, 60.0, 17.0), &bold(14.0, TEXT));
            let month_place = rect(beside, r.y + 26.0, 60.0, 17.0);
            c.text(month, month_place, &style(14.0, SOFT));
            let week = format!("{} {}", say(f, "Semaine", "Week"), week(self.today));
            let right = aligned(Align::Right, style(14.0, SOFT));
            c.text(&week, rect(r.x, r.y + 10.0, r.w - 15.0, 17.0), &right);

            let today = when::weekday(self.today);
            let column = (r.w - 22.0) / 7.0;
            let letters = say(f, "LMMJVSD", "MTWTFSS");
            for (i, letter) in letters.chars().enumerate() {
                let i = i as i64;
                let place = rect(r.x + 11.0 + i as f32 * column, r.y + 47.0, column, 17.0);
                let mut center = aligned(Align::Center, style(14.0, SOFT));
                if i == today {
                    let pill = rect(place.x + column / 2.0 - 13.0, place.y - 1.0, 26.0, 37.0);
                    c.fill(pill, 10.0, LIGHT);
                    (center.color, center.bold) = (BACK, true);
                }
                c.text(&letter.to_string(), place, &center);
                if i < 5 && i != today {
                    center.color = TEXT;
                }
                let (.., day) = when::date(self.today - today + i);
                let below = Rect {
                    y: place.y + 17.0,
                    ..place
                };
                c.text(&day.to_string(), below, &center);
            }
        }

        fn draw_focus(&self, c: &Canvas, r: Rect, over: Option<&PaneAct>) {
            let (f, focus) = (self.french, &self.focus);
            let left = focus.timer.left(self.now);
            let running = focus.timer.until.is_some();
            let spots = focus_spots(r, focus.begun());
            let ring = spots[0].0;
            let center = (ring.x + 33.0, ring.y + 33.0);
            arc(c, center, 30.5, 1.0, 4.5, color(0xffffff, 0.13));
            let part = left / focus.full();
            if running || part < 1.0 {
                arc(c, center, 30.5, part as f32, 4.5, LIGHT);
            }
            // The next second is only reached once it is whole.
            let time = logic::clock(left.ceil());
            let mono = Text {
                font: Font::Mono,
                ..aligned(Align::Center, bold(14.0, TEXT))
            };
            c.text(&time, ring, &mono);

            let title = match (focus.pause, running) {
                (true, _) => say(f, "Pause", "Break"),
                (false, true) => say(f, "On se concentre", "Focusing"),
                (false, false) => say(f, "Concentration", "Focus"),
            };
            let place = rect(r.x + 90.0, r.y + 10.0, r.w - 100.0, 20.0);
            c.text(title, place, &style(16.0, TEXT));
            let rounds = format!("{} + {REST} min", focus.minutes);
            let place = rect(place.x, r.y + 29.0, place.w, 18.0);
            c.text(&rounds, place, &style(13.5, SOFT));
            for &(r, act) in &spots[1..] {
                let over = over == Some(&PaneAct::Focus(act));
                let center = (r.x + 14.0, r.y + 14.0);
                if act == FocusAct::Toggle {
                    let back = if over { color(0xffffff, 1.0) } else { LIGHT };
                    c.circle(center, 14.0, back);
                    draw_play(c, center, running);
                    continue;
                }
                c.fill(r, 10.0, if over { CHIP_OVER } else { CHIP });
                let sign = match act {
                    FocusAct::Less => icons::MINUS,
                    FocusAct::Reset => icons::ROTATE_CW,
                    _ => icons::PLUS,
                };
                icon(c, sign, center, 15.0, TEXT);
            }
        }

        fn draw_sky(&self, c: &Canvas, r: Rect, over: Option<&PaneAct>) {
            let f = self.french;
            let (x, w) = (r.x + 15.0, r.w - 30.0);
            let Weather::Known {
                degrees,
                code,
                day,
                range,
            } = self.weather
            else {
                let (title, words) = match self.weather {
                    Weather::Waiting => (self.city.as_str(), "…"),
                    Weather::Unknown => (
                        self.city.as_str(),
                        say(f, "Ville introuvable", "City not found"),
                    ),
                    _ => (
                        say(f, "Météo", "Weather"),
                        say(f, "Quel temps chez toi ?", "What about your sky?"),
                    ),
                };
                c.text(
                    title,
                    rect(x, r.y + 9.0, w - 34.0, 20.0),
                    &style(16.0, TEXT),
                );
                c.text(words, rect(x, r.y + 28.0, w, 18.0), &style(13.0, SOFT));
                let corner = (r.x + r.w - 29.0, r.y + 24.0);
                icon(c, icons::CLOUD_SUN, corner, 22.0, SOFT);
                if let Some((place, act)) = self.sky_spot(r) {
                    let over = over == Some(&act);
                    pill(c, place, icons::MAP_PIN, self.choose(), true, over);
                }
                return;
            };
            // `+ 0.0`: never "-0".
            let whole = |n: f64| format!("{:.0}°", n.round() + 0.0);
            let big = bold(35.0, TEXT);
            let shown = whole(degrees);
            c.text(&shown, rect(x, r.y + 9.0, 74.0, 40.0), &big);
            let beside = x + c.measure(&shown, 100.0, &big).0.max(51.0) + 8.0;
            let city = rect(beside, r.y + 12.0, r.x + r.w - 50.0 - beside, 17.0);
            c.text(&self.city, city, &style(13.0, TEXT));
            let link = PaneAct::Hub(Act::Show("https://open-meteo.com/".into()));
            let credit = if over == Some(&link) { TEXT } else { SOFT };
            let place = rect(beside, r.y + 29.0, city.w, 14.0);
            c.text(CREDIT, place, &style(10.5, credit));
            let corner = (r.x + r.w - 29.0, r.y + 28.0);
            icon(c, sky_icon(code, day), corner, 25.0, TEXT);

            let line = r.y + 54.5;
            c.line((x, line), (x + w, line), 1.0, LINE);
            let below = rect(x, r.y + 62.0, w, 18.0);
            let mut left = below;
            if let Some((high, low)) = range {
                let text = format!("Max {}  Min {}", whole(high), whole(low));
                let right = aligned(Align::Right, style(13.5, SOFT));
                c.text(&text, below, &right);
                left.w -= c.measure(&text, w, &right).0 + 8.0;
            }
            c.text(sky_of(code, day, f).1, left, &style(13.5, SOFT));
        }

        fn draw_load(&self, c: &Canvas, r: Rect) {
            let last = self.loads.last().copied().unwrap_or_default();
            type Part = fn(&Load) -> Option<f32>;
            let lines: [(&str, Part, Color, Option<f32>); 3] = [
                ("CPU", |l| l.cpu, LIGHT, None),
                ("GPU", |l| l.gpu, color(0xbf5af2, 1.0), last.gpu_heat),
                ("RAM", |l| l.ram, color(0xff9f0a, 1.0), None),
            ];
            let mono = |style| Text {
                font: Font::Mono,
                ..style
            };
            let right = mono(aligned(Align::Right, bold(13.5, TEXT)));
            let x = r.x + 16.0;
            for (i, (name, part, color, heat)) in lines.into_iter().enumerate() {
                let y = r.y + 9.0 + i as f32 * 18.5;
                c.text(name, rect(x, y, 34.0, 18.0), &style(13.5, SOFT));
                let graph = rect(x + 38.0, y + 3.0, 78.0, 12.0);
                draw_graph(c, graph, self.loads.iter().map(part), color);
                let value = part(&last).map_or("–".into(), |v| format!("{v:.0}%"));
                c.text(&value, rect(x + 118.0, y, 40.0, 18.0), &right);
                if let Some(heat) = heat {
                    let place = rect(r.x + r.w - 54.0, y, 40.0, 18.0);
                    c.text(&format!("{heat:.0}°"), place, &right);
                }
            }
            let speed = |v: Option<f64>| v.map_or("–".into(), |v| band::speed(v, self.french));
            // Away from the button in the middle, whatever the square.
            let below = rect(r.x + 24.0, r.y + 65.0, r.w - 48.0, 18.0);
            let faint = mono(style(12.5, SOFT));
            c.text(&format!("↓ {}", speed(last.down)), below, &faint);
            let up = format!("↑ {}", speed(last.up));
            c.text(&up, below, &aligned(Align::Right, faint));
        }
    }

    /// The button of the music in a square.
    fn play_spot(r: Rect) -> Rect {
        rect(r.x + r.w - 46.0, r.y + 31.0, 32.0, 32.0)
    }

    fn draw_peek(c: &Canvas, r: Rect, peek: &Peek, over: Option<&PaneAct>) {
        icon(c, peek.icon, (r.x + 24.0, r.y + 21.0), 15.0, SOFT);
        let head = rect(r.x + 39.0, r.y + 12.0, r.w - 54.0, 18.0);
        c.text(peek.name, head, &style(13.0, SOFT));
        if peek.count > 0 {
            let right = aligned(Align::Right, bold(13.0, SOFT));
            c.text(&peek.count.to_string(), head, &right);
        }
        let mut wide = r.w - 30.0;
        if let Some(playing) = peek.playing {
            let place = play_spot(r);
            wide = place.x - r.x - 23.0;
            let on = over == Some(&PaneAct::Play);
            let back = if on { color(0xffffff, 1.0) } else { LIGHT };
            let center = (place.x + 16.0, place.y + 16.0);
            c.circle(center, 16.0, back);
            draw_play(c, center, playing);
        }
        let place = rect(r.x + 15.0, r.y + 35.0, wide, 20.0);
        c.text(&peek.text, place, &bold(14.5, TEXT));
        let below = rect(place.x, r.y + 55.0, wide, 18.0);
        c.text(&peek.sub, below, &style(13.0, SOFT));
    }

    /// Filled, which the pictures of `icons` are not.
    fn draw_play(c: &Canvas, (x, y): (f32, f32), running: bool) {
        if running {
            c.fill(rect(x - 4.5, y - 5.5, 3.5, 11.0), 1.0, BACK);
            c.fill(rect(x + 1.0, y - 5.5, 3.5, 11.0), 1.0, BACK);
            return;
        }
        let (left, right) = (x - 2.5, x + 5.0);
        for (width, shift) in [(1.5, 0.0), (3.0, 1.0), (3.0, 2.5)] {
            let (left, right) = (left + shift * 0.6, right - shift);
            let high = 5.0 - shift * 1.4;
            let corners = [(left, y - high), (right, y), (left, y + high)];
            curve(
                c,
                &[corners[0], corners[1], corners[2], corners[0]],
                width,
                BACK,
            );
        }
    }

    /// Percents over a minute, from the right.
    fn draw_graph(c: &Canvas, r: Rect, values: impl Iterator<Item = Option<f32>>, color: Color) {
        let values: Vec<f32> = values.flatten().collect();
        let step = r.w / (KEPT - 1) as f32;
        let first = r.x + r.w - step * values.len().saturating_sub(1) as f32;
        let point = |(i, v): (usize, &f32)| {
            let part = v.clamp(0.0, 100.0) / 100.0;
            (first + i as f32 * step, r.y + r.h * (1.0 - part))
        };
        let points: Vec<_> = values.iter().enumerate().map(point).collect();
        // Not `curve`: Wine draws points in a line past the last one.
        for pair in points.windows(2) {
            c.line(pair[0], pair[1], 1.5, color);
        }
        if let Some(last) = points.last() {
            c.circle(*last, 2.2, color);
        }
    }

    fn sky_icon(code: u32, day: bool) -> &'static str {
        match code {
            0 | 1 if day => icons::SUN,
            0 | 1 => icons::MOON,
            2 => icons::CLOUD_SUN,
            45 | 48 => icons::CLOUD_FOG,
            51..=67 | 80..=82 => icons::CLOUD_RAIN,
            71..=77 | 85 | 86 => icons::CLOUD_SNOW,
            95..=99 => icons::CLOUD_LIGHTNING,
            _ => icons::CLOUD,
        }
    }

    // The sites.

    /// The same for all the pages of a site, and far from the one of most others.
    fn hue(link: &str) -> Color {
        let host = link.split('/').nth(2).unwrap_or(link);
        let sum = host
            .bytes()
            .fold(7u32, |h, b| h.wrapping_mul(31).wrapping_add(u32::from(b)));
        let turn = (sum.wrapping_mul(0x9E37_79B9) >> 20) as f32 / 4096.0 * 6.0;
        let part = |shift: f32| {
            let far = ((turn + shift).rem_euclid(6.0) - 3.0).abs() - 1.0;
            0.35 + 0.6 * far.clamp(0.0, 1.0)
        };
        Color {
            r: part(0.0),
            g: part(4.0),
            b: part(2.0),
            a: 1.0,
        }
    }

    fn mix(a: Color, b: Color, part: f32) -> Color {
        let one = |a: f32, b: f32| a + (b - a) * part;
        Color {
            r: one(a.r, b.r),
            g: one(a.g, b.g),
            b: one(a.b, b.b),
            a: 1.0,
        }
    }

    impl SitesView {
        /// With the place to add one, at the end.
        pub fn lines(&self) -> usize {
            self.sites.len() / COLUMNS + 1
        }

        fn first(&self) -> usize {
            self.first.min(self.lines().saturating_sub(LINES))
        }

        /// `first` after this many steps of the wheel.
        pub fn scrolled(&self, steps: i32) -> usize {
            let last = self.lines().saturating_sub(LINES);
            self.first.saturating_add_signed(steps as isize).min(last)
        }

        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let act = |act| PaneAct::Hub(Act::Extra(act));
            if !self.on {
                let place = rect(SIDE, TOP + 62.0, pill_width(self.turn_on()), 32.0);
                return vec![(place, act(Do::Drawer(true)))];
            }
            let wide = (w - 2.0 * SIDE - SITE_GAP * (COLUMNS - 1) as f32) / COLUMNS as f32;
            let first = self.first() * COLUMNS;
            (first..=self.sites.len())
                .take(LINES * COLUMNS)
                .map(|i| {
                    let (x, y) = ((i - first) % COLUMNS, (i - first) / COLUMNS);
                    let place = rect(
                        SIDE + x as f32 * (wide + SITE_GAP),
                        TOP + y as f32 * (SITE + SITE_GAP),
                        wide,
                        SITE,
                    );
                    let last = i == self.sites.len();
                    (place, act(if last { Do::NewSite } else { Do::Site(i) }))
                })
                .collect()
        }

        fn turn_on(&self) -> &'static str {
            say(self.french, "Activer", "Turn on")
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let f = self.french;
            let spots = self.spots(c.w);
            if !self.on {
                let words = [
                    say(
                        f,
                        "Tes sites, à portée de main",
                        "Your sites, close at hand",
                    ),
                    say(
                        f,
                        "Ils s'ouvrent dans une petite fenêtre. C'est éteint au départ.",
                        "They open in a small window. This is off at first.",
                    ),
                ];
                draw_words(c, &words);
                let over = over == Some(&spots[0].1);
                return pill(c, spots[0].0, icons::POWER, self.turn_on(), true, over);
            }
            for (r, act) in &spots {
                let over = over == Some(act);
                let PaneAct::Hub(Act::Extra(Do::Site(i))) = act else {
                    dashes(c, *r, 18.0, color(0xffffff, if over { 0.5 } else { 0.25 }));
                    let front = if over { TEXT } else { SOFT };
                    icon(c, icons::PLUS, (r.x + 22.0, r.y + r.h / 2.0), 16.0, front);
                    let label = say(f, "Nouveau site", "New site");
                    let place = rect(r.x + 39.0, r.y, r.w - 45.0, r.h);
                    c.text(label, place, &bold(13.5, front));
                    continue;
                };
                let site = &self.sites[*i];
                let own = hue(&site.link);
                let strong = if over { 0.42 } else { 0.3 };
                shade(c, *r, 18.0, mix(CARD, own, strong), CARD);
                let tile = rect(r.x + 11.0, r.y + 10.0, 37.0, 37.0);
                c.fill(tile, 11.0, mix(BACK, own, 0.12));
                let letter = site.name.chars().find(|c| c.is_alphanumeric());
                let letter = letter.map_or("?".into(), |l| l.to_uppercase().to_string());
                let big = aligned(Align::Center, bold(18.0, mix(own, TEXT, 0.25)));
                c.text(&letter, tile, &big);
                let place = rect(r.x + 58.0, r.y + 11.0, r.w - 68.0, 18.0);
                c.text(&site.name, place, &bold(13.5, TEXT));
                let host = site.link.split('/').nth(2).unwrap_or("");
                let host = host.strip_prefix("www.").unwrap_or(host);
                let below = rect(place.x, r.y + 28.0, place.w, 17.0);
                c.text(host, below, &style(12.5, SOFT));
            }
            let hint = say(
                f,
                "Clic droit sur un site pour le retirer",
                "Right-click a site to remove it",
            );
            let lines = self.lines().min(LINES) as f32;
            let y = TOP + lines * (SITE + SITE_GAP) + 2.0;
            let place = rect(SIDE, y, c.w - 2.0 * SIDE, 20.0);
            if !self.sites.is_empty() {
                c.text(hint, place, &style(12.5, SOFT));
            }
            if self.lines() > LINES {
                let place_in = format!("{} / {}", self.first() + 1, self.lines() - LINES + 1);
                let right = aligned(Align::Right, style(12.0, SOFT));
                let mono = Text {
                    font: Font::Mono,
                    ..right
                };
                c.text(&place_in, place, &mono);
            }
        }
    }

    /// A title, then lines under it, from the top of the tab.
    fn draw_words(c: &Canvas, words: &[&str]) {
        for (i, words) in words.iter().enumerate() {
            let y = TOP + 8.0 + 21.0 * i as f32;
            let look = if i == 0 {
                style(16.0, TEXT)
            } else {
                style(13.5, SOFT)
            };
            c.text(words, rect(SIDE, y, c.w - 2.0 * SIDE, 21.0), &look);
        }
    }

    // The phone.

    const CHIP_H: f32 = 32.0;

    impl PhoneView {
        /// Places of the accepted phones, two on a line.
        fn chips(&self, w: f32) -> Vec<Rect> {
            let count = if self.on { self.devices.len() } else { 0 };
            let wide = (w - 2.0 * SIDE - 8.0) / 2.0;
            let place = |i: usize| {
                let (x, y) = ((i % 2) as f32, (i / 2) as f32);
                rect(
                    SIDE + x * (wide + 8.0),
                    TOP + 80.0 + y * (CHIP_H + 8.0),
                    wide,
                    CHIP_H,
                )
            };
            (0..count).map(place).collect()
        }

        fn buttons_y(&self, w: f32) -> f32 {
            let chips = self.chips(w).last().map_or(0.0, |r| r.y + r.h + 14.0);
            chips.max(TOP + 84.0)
        }

        /// Picture, label and act of each button.
        fn buttons(&self) -> Vec<(&'static str, &'static str, Do)> {
            let f = self.french;
            if self.on {
                return vec![
                    (
                        icons::SMARTPHONE,
                        say(f, "Ajouter ou gérer", "Add or manage"),
                        Do::OpenPhone,
                    ),
                    (
                        icons::POWER,
                        say(f, "Éteindre", "Turn off"),
                        Do::Phone(false),
                    ),
                ];
            }
            vec![(icons::POWER, say(f, "Activer", "Turn on"), Do::Phone(true))]
        }

        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let mut x = SIDE;
            let y = self.buttons_y(w);
            let place = |(_, label, act): (_, &str, _)| {
                let r = rect(x, y, pill_width(label), 32.0);
                x += r.w + 8.0;
                (r, PaneAct::Hub(Act::Extra(act)))
            };
            self.buttons().into_iter().map(place).collect()
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let f = self.french;
            let last = match (self.on, self.devices.is_empty()) {
                (false, _) => say(
                    f,
                    "Éteint au départ. Tu acceptes chaque téléphone toi-même.",
                    "Off at first. You accept each phone yourself.",
                ),
                (true, true) => say(
                    f,
                    "Aucun téléphone accepté pour l'instant.",
                    "No phone accepted yet.",
                ),
                (true, false) => say(f, "Téléphones acceptés :", "Accepted phones:"),
            };
            let words = [
                say(
                    f,
                    "Ton téléphone porbite ce PC",
                    "Your phone drives this PC",
                ),
                say(
                    f,
                    "Souris, clavier, musique et fichiers, sur ton réseau à la maison.",
                    "Mouse, keyboard, music and files, on your network at home.",
                ),
                last,
            ];
            draw_words(c, &words);
            for (r, name) in self.chips(c.w).into_iter().zip(&self.devices) {
                c.fill(r, 11.0, CARD);
                let center = (r.x + 18.0, r.y + r.h / 2.0);
                icon(c, icons::SMARTPHONE, center, 15.0, SOFT);
                let place = rect(r.x + 34.0, r.y, r.w - 44.0, r.h);
                c.text(&logic::one_line(name), place, &style(13.5, TEXT));
            }
            for (i, (r, act)) in self.spots(c.w).iter().enumerate() {
                let (picture, label, _) = &self.buttons()[i];
                pill(c, *r, picture, label, i == 0, over == Some(act));
            }
        }
    }

    // The agents.

    /// Left edge of the chips and of what the agent does. The face and the progress are before.
    const DETAIL: f32 = 162.0;
    /// Room for the number of chips that are not seen.
    const MORE: f32 = 22.0;
    /// The least of what a script shows: its percentage.
    const TILE: f32 = 72.0;
    const FACE: f32 = 52.0;
    /// Of the line of a connected agent.
    const LINK_H: f32 = 16.0;
    /// Of the name of the project and of its agent.
    const NAME_H: f32 = 41.0;
    /// Of a line of the progress.
    const MARK_H: f32 = 20.0;
    const STEP_H: f32 = 22.0;
    /// Of a line of a question, whose letters are 0.6 of their size wide: `agents::COLUMNS` of
    /// them fit in the box.
    const CODE_H: f32 = 16.0;
    const CODE: f32 = 12.0;
    const BUTTON_H: f32 = 32.0;

    const GREEN: Color = color(0x30d158, 1.0);
    const RED: Color = color(0xff453a, 1.0);
    const AMBER: Color = color(0xff9f0a, 1.0);
    const BLUE: Color = color(0x64a8ff, 1.0);

    fn state_color(state: State) -> Color {
        match state {
            State::Running => BLUE,
            State::Waiting => AMBER,
            State::Done => GREEN,
            State::Failed => RED,
        }
    }

    fn step_icon(step: &Step) -> &'static str {
        match step.tool.as_str() {
            "Read" => icons::FILE_TEXT,
            "Edit" | "Write" | "NotebookEdit" => icons::PENCIL,
            "Bash" | "PowerShell" => icons::TERMINAL,
            "Grep" | "Glob" => icons::SEARCH,
            "WebFetch" | "WebSearch" => icons::GLOBE,
            "Agent" | "Task" => icons::BOT,
            _ => icons::WRENCH,
        }
    }

    fn mono(size: f32, color: Color) -> Text {
        Text {
            font: Font::Mono,
            ..style(size, color)
        }
    }

    impl AgentsView {
        /// The chips in sight, from `first`, and how many are after them. What a script shows
        /// keeps its place at the right.
        fn row(&self, w: f32, first: usize) -> (Vec<(usize, Rect)>, usize) {
            let wide = |i: usize| {
                let letters = self.chips[i].text.chars().count() as f32;
                (40.0 + 7.6 * letters).round().clamp(64.0, 104.0)
            };
            let mut end = w - SIDE;
            let mut all = vec![];
            let tile = self.chips.iter().position(|c| c.state.is_none());
            if let Some(i) = tile {
                let others = (0..self.chips.len()).filter(|n| *n != i);
                let room = end - DETAIL - others.map(|n| wide(n) + 8.0).sum::<f32>();
                let wide = room.clamp(TILE, 130.0);
                all.push((i, rect(end - wide, TOP + 2.0, wide, 32.0)));
                end -= wide + 8.0;
            }
            let mut x = DETAIL;
            let others: Vec<_> = (0..self.chips.len())
                .filter(|i| Some(*i) != tile)
                .skip(first)
                .collect();
            for (n, i) in others.iter().enumerate() {
                let more = if n + 1 < others.len() { MORE } else { 0.0 };
                if x + wide(*i) + more > end {
                    return (all, others.len() - n);
                }
                all.push((*i, rect(x, TOP + 2.0, wide(*i), 32.0)));
                x += wide(*i) + 8.0;
            }
            (all, 0)
        }

        /// `first` after this many steps of the wheel.
        pub fn scrolled(&self, steps: i32) -> usize {
            let last = (0..self.chips.len()).find(|f| self.row(logic::CARD_W, *f).1 == 0);
            let to = self.first.saturating_add_signed(steps as isize);
            to.min(last.unwrap_or_default())
        }

        /// When it has to be drawn again: the eyes move, or the time does.
        pub fn next(&self) -> Option<Instant> {
            let eyes = self.time.map(|t| face::next(self.mood, t));
            let shown = self.shown.as_ref();
            let counts = shown.filter(|a| matches!(a.state, State::Running | State::Waiting));
            let second = counts.map(|a| {
                let past = self.at.saturating_duration_since(a.since).subsec_nanos();
                Duration::from_nanos(1_000_000_000 - u64::from(past))
            });
            Some(self.at + eyes.into_iter().chain(second).min()?)
        }

        fn face(&self) -> Rect {
            let links = self.links.len() as f32 * LINK_H;
            let gap = if self.links.is_empty() { 0.0 } else { 6.0 };
            rect(SIDE, TOP + 2.0 + links + gap, FACE, FACE)
        }

        /// The name of the agent shown, under the face.
        fn name_y(&self) -> f32 {
            self.face().y + FACE + 6.0
        }

        /// What it does, or what it asks, over the whole width: `agents::COLUMNS` letters fit.
        fn card(&self, w: f32) -> Rect {
            let face = self.face();
            if let Some(q) = &self.question {
                let note = if q.whole { 0.0 } else { 22.0 };
                let high = match &q.choice {
                    Some(choice) if choice.many || q.at > 0 => choice.height() + 4.0 + BUTTON_H,
                    Some(choice) => choice.height() + 18.0,
                    None => q.lines.len() as f32 * CODE_H + note + 10.0 + BUTTON_H,
                };
                let y = (face.y + face.h).max(TOP + 82.0) + 10.0;
                return rect(SIDE, y, w - 2.0 * SIDE, 12.0 + high + 12.0);
            }
            let y = TOP + 42.0;
            let (lines, least) = match &self.shown {
                None => (0, 40.0),
                // As high whatever it does: it must not jump at each step.
                Some(a) if matches!(a.state, State::Running | State::Waiting) => (4, 136.0),
                Some(a) => (a.progress(self.french).len(), 116.0),
            };
            let left = match lines {
                0 => face.y + face.h,
                n => self.name_y() + NAME_H + n as f32 * MARK_H,
            };
            rect(DETAIL, y, w - SIDE - DETAIL, (left - y).max(least))
        }

        /// The answers to choose from, each with its number.
        fn answers(&self, w: f32) -> Vec<(Rect, usize)> {
            let choice = self.question.as_ref().and_then(|q| q.choice.as_ref());
            let Some(choice) = choice else {
                return vec![];
            };
            let card = self.card(w);
            let lines = choice.lines.len() as f32;
            let mut y = card.y + 12.0 + lines * agents::ASK_H + agents::GAP;
            let place = |(i, answer): (usize, &agents::Answer)| {
                let r = rect(card.x + 14.0, y, card.w - 28.0, answer.height());
                y += r.h + agents::GAP;
                (r, i)
            };
            choice.answers.iter().enumerate().map(place).collect()
        }

        /// To refuse, then to allow what is asked, when it is shown whole. To move between
        /// questions with choices. The main one is said to be so.
        fn buttons(&self, w: f32) -> Vec<(Rect, &'static str, &'static str, Act, bool)> {
            let Some(q) = &self.question else {
                return vec![];
            };
            let card = self.card(w);
            let y = card.y + card.h - 12.0 - BUTTON_H;
            let mut right = card.x + card.w - 14.0;
            let mut all = vec![];
            let f = self.french;
            let (yes, no) = match &q.choice {
                Some(choice) => {
                    let last = q.at + 1 == q.count;
                    let next = match last {
                        true => say(f, "Valider", "Send"),
                        false => say(f, "Suivant", "Next"),
                    };
                    let ready = choice.many && !q.picked.is_empty();
                    let pick = |pick| Act::Pick(q.number, pick);
                    (
                        ready.then(|| (icons::CHECK, next, pick(Pick::Next))),
                        (q.at > 0).then(|| {
                            (
                                icons::ARROW_LEFT,
                                say(f, "Retour", "Back"),
                                pick(Pick::Back),
                            )
                        }),
                    )
                }
                None => {
                    let act = |allow| Act::Answer(q.number, allow);
                    (
                        (q.whole).then(|| (icons::CHECK, say(f, "Autoriser", "Allow"), act(true))),
                        Some((icons::X, say(f, "Refuser", "Refuse"), act(false))),
                    )
                }
            };
            for (button, main) in [(yes, true), (no, false)] {
                let Some((picture, label, act)) = button else {
                    continue;
                };
                let wide = pill_width(label);
                right -= wide;
                all.push((rect(right, y, wide, BUTTON_H), picture, label, act, main));
                right -= 8.0;
            }
            all
        }

        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let mut all = vec![];
            if let Some(q) = &self.question {
                let buttons = self.buttons(w).into_iter();
                all.extend(buttons.map(|(r, _, _, act, _)| (r, PaneAct::Hub(act))));
                let answers = self.answers(w).into_iter();
                let pick = |i| PaneAct::Hub(Act::Pick(q.number, Pick::Answer(i)));
                all.extend(answers.map(|(r, i)| (r, pick(i))));
            }
            let chips = self.row(w, self.first).0.into_iter();
            all.extend(chips.map(|(i, r)| (r, PaneAct::Hub(self.chips[i].act.clone()))));
            if let Some(a) = &self.shown {
                // For its menu.
                let act = Act::Agent(a.agent.clone(), a.id.clone());
                all.push((self.card(w), PaneAct::Hub(act)));
            }
            all
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let f = self.french;
            self.draw_chips(c, over);
            for (i, name) in self.links.iter().enumerate() {
                let y = TOP + 2.0 + i as f32 * LINK_H;
                c.circle((SIDE + 4.0, y + LINK_H / 2.0), 3.5, GREEN);
                let text = format!("{name} {}", say(f, "connecté", "connected"));
                let place = rect(SIDE + 13.0, y, DETAIL - SIDE - 17.0, LINK_H);
                c.text(&text, place, &style(12.0, SOFT));
            }
            self.draw_face(c);
            let card = self.card(c.w);
            let Some(agent) = &self.shown else {
                let title = rect(card.x + 4.0, card.y - 2.0, card.w - 4.0, 20.0);
                c.text(
                    say(f, "Rien en cours", "Nothing going on"),
                    title,
                    &bold(15.0, TEXT),
                );
                let hint = say(
                    f,
                    "Ouvre une nouvelle session, elle s'affichera ici",
                    "Open a new session, it will show here",
                );
                let below = rect(title.x, title.y + 20.0, title.w, 18.0);
                return c.text(hint, below, &style(12.5, SOFT));
            };
            c.fill(card, 18.0, CARD);
            if let Some(q) = &self.question {
                // Beside the face: the question takes all the width under it.
                let name = rect(
                    DETAIL + 2.0,
                    TOP + 40.0,
                    card.w + card.x - DETAIL - 2.0,
                    20.0,
                );
                let ink = bold(13.0, AMBER);
                let label = match q.choice {
                    Some(_) => say(f, "Attend ta réponse", "Needs your answer"),
                    None => say(f, "Attend ton accord", "Needs your approval"),
                };
                let wide = c.measure(label, name.w, &ink).0;
                c.text(label, name, &aligned(Align::Right, ink));
                let left = Rect {
                    w: name.w - wide - 10.0,
                    ..name
                };
                let big = bold(15.0, TEXT);
                c.text(self.title(agent), left, &big);
                let after = c.measure(self.title(agent), left.w, &big).0 + 8.0;
                let kind = rect(left.x + after, left.y, left.w - after, left.h);
                c.text(agent.name(), kind, &style(12.5, SOFT));
                let step = (name.w / 4.0, 0.0);
                draw_progress(c, agent, f, (name.x, TOP + 62.0), step);
                return self.draw_question(c, card, q, over);
            }
            let y = self.name_y();
            let wide = DETAIL - SIDE - 8.0;
            let name = rect(SIDE, y, wide, 19.0);
            c.text(self.title(agent), name, &bold(15.0, TEXT));
            let time = matches!(agent.state, State::Running | State::Waiting)
                .then(|| crate::calls::clock(self.at.saturating_duration_since(agent.since)));
            let kind = match time {
                Some(time) => format!("{} · {time}", agent.name()),
                None => agent.name().into(),
            };
            c.text(&kind, rect(SIDE, y + 19.0, wide, 16.0), &style(12.0, SOFT));
            draw_progress(c, agent, f, (SIDE, y + NAME_H), (0.0, MARK_H));
            self.draw_turn(c, card, agent);
        }

        /// Its project, or itself without one.
        fn title<'a>(&self, agent: &'a Agent) -> &'a str {
            let folder = agent.folder_name();
            if folder.is_empty() {
                agent.name()
            } else {
                folder
            }
        }

        fn draw_chips(&self, c: &Canvas, over: Option<&PaneAct>) {
            let (row, after) = self.row(c.w, self.first);
            for (i, r) in &row {
                let chip = &self.chips[*i];
                let over = matches!(over, Some(PaneAct::Hub(act)) if *act == chip.act);
                let back = match (chip.shown, over) {
                    (true, _) => CHIP_OVER,
                    (false, true) => CHIP,
                    (false, false) => CARD,
                };
                let asks = chip.state == Some(State::Waiting);
                let back = if asks { mix(back, AMBER, 0.28) } else { back };
                c.fill(*r, 16.0, back);
                if asks {
                    c.outline(*r, 16.0, 1.2, AMBER);
                }
                let center = (r.x + 16.0, r.y + 16.0);
                match chip.state {
                    Some(state) => c.circle(center, 4.0, state_color(state)),
                    None => icon(c, icons::ZAP, center, 13.0, SOFT),
                }
                let front = if chip.shown || asks { TEXT } else { SOFT };
                let place = rect(r.x + 28.0, r.y, r.w - 38.0, r.h);
                let text = logic::one_line(&chip.text);
                let text = match text.split_once('%') {
                    Some((part, _)) if chip.state.is_none() && r.w < 110.0 => &format!("{part}%"),
                    _ => &text,
                };
                c.text(text, place, &bold(13.0, front));
            }
            if after > 0 {
                let last = row.iter().filter(|(i, _)| self.chips[*i].state.is_some());
                let x = last.map(|(_, r)| r.x + r.w + 6.0).fold(DETAIL, f32::max);
                let place = rect(x, TOP + 2.0, MORE, 32.0);
                c.text(&format!("+{after}"), place, &bold(12.0, SOFT));
            }
        }

        fn draw_face(&self, c: &Canvas) {
            // Black with white eyes on every theme.
            let c = &Canvas { look: None, ..*c };
            let r = self.face();
            let radius = r.w / 2.0;
            let center = (r.x + radius, r.y + radius);
            c.circle(center, radius, color(0x0b0b0d, 1.0));
            let (rim, wide) = match self.mood {
                Mood::Asking => (AMBER, 2.0),
                _ => (color(0xffffff, 0.16), 1.0),
            };
            c.outline(r, radius, wide, rim);
            for eye in face::eyes(self.mood, self.time) {
                let at = |(x, y): (f32, f32)| (center.0 + x * radius, center.1 + y * radius);
                let line: Vec<_> = eye.into_iter().map(at).collect();
                let (pen, white) = (face::PEN * radius, color(0xffffff, 1.0));
                for two in line.windows(2) {
                    c.line(two[0], two[1], 2.0 * pen, white);
                }
                for end in line {
                    c.circle(end, pen, white);
                }
            }
        }

        fn draw_choice(
            &self,
            c: &Canvas,
            r: Rect,
            q: &Asked,
            choice: &Choice,
            over: Option<&PaneAct>,
        ) {
            let f = self.french;
            let line = |text: &str, x: f32, y: f32, high: f32, ink: &Text| {
                c.text(text, rect(x, y, r.x + r.w - x, high), ink);
            };
            for (i, text) in choice.lines.iter().enumerate() {
                let y = r.y + i as f32 * agents::ASK_H;
                line(text, r.x, y, agents::ASK_H, &bold(13.5, TEXT));
            }
            for ((place, i), answer) in self.answers(c.w).into_iter().zip(&choice.answers) {
                let act = PaneAct::Hub(Act::Pick(q.number, Pick::Answer(i)));
                let picked = q.picked.contains(&i);
                let back = if over == Some(&act) { CHIP_OVER } else { CHIP };
                c.fill(place, 10.0, back);
                if picked {
                    c.outline(place, 10.0, 1.2, BLUE);
                }
                let mut x = place.x + 12.0;
                if choice.many {
                    let tick = rect(x, place.y + agents::PAD + 2.0, 14.0, 14.0);
                    if picked {
                        c.fill(tick, 4.0, BLUE);
                        icon(c, icons::CHECK, (tick.x + 7.0, tick.y + 7.0), 10.0, BACK);
                    } else {
                        c.outline(tick, 4.0, 1.4, SOFT);
                    }
                    x += 24.0;
                }
                let mut y = place.y + agents::PAD;
                for text in &answer.label {
                    line(text, x, y, agents::ASK_H, &bold(13.0, TEXT));
                    y += agents::ASK_H;
                }
                for text in &answer.hint {
                    line(text, x, y, agents::HINT_H, &style(11.5, SOFT));
                    y += agents::HINT_H;
                }
            }
            let buttons = choice.many || q.at > 0;
            let about = match choice.many {
                true => say(f, "Plusieurs réponses possibles", "Several answers allowed"),
                false if buttons => "",
                false => say(
                    f,
                    "Pour une autre réponse, écris-la dans sa fenêtre",
                    "For another answer, type it in its window",
                ),
            };
            let about = match (q.count, about) {
                (1, about) => about.into(),
                (count, "") => format!("{}/{count}", q.at + 1),
                (count, about) => format!("{}/{count} · {about}", q.at + 1),
            };
            let high = if buttons { BUTTON_H } else { 18.0 };
            line(&about, r.x, r.y + r.h - high, high, &style(12.0, SOFT));
        }

        fn draw_question(&self, c: &Canvas, card: Rect, q: &Asked, over: Option<&PaneAct>) {
            let f = self.french;
            let r = rect(card.x + 14.0, card.y + 12.0, card.w - 28.0, card.h - 24.0);
            for (r, picture, label, act, main) in self.buttons(c.w) {
                let over = over == Some(&PaneAct::Hub(act));
                pill(c, r, picture, label, main, over);
            }
            if let Some(choice) = &q.choice {
                return self.draw_choice(c, r, q, choice, over);
            }
            for (i, line) in q.lines.iter().enumerate() {
                let place = rect(r.x, r.y + i as f32 * CODE_H, r.w, CODE_H);
                let ink = match line.get(..2) {
                    Some("- ") if q.tool.tool == "Edit" => RED,
                    Some("+ ") if ["Edit", "Write"].contains(&&q.tool.tool[..]) => GREEN,
                    _ => TEXT,
                };
                c.text(line, place, &mono(CODE, ink));
            }
            if !q.whole {
                let why = say(
                    f,
                    "Impossible à montrer en entier ici : accepte dans la fenêtre de l'agent.",
                    "Cannot be shown whole here: allow it in the window of the agent.",
                );
                let y = r.y + q.lines.len() as f32 * CODE_H + 4.0;
                c.text(why, rect(r.x, y, r.w, 18.0), &style(12.5, AMBER));
            }
            let y = r.y + r.h - BUTTON_H;
            icon(c, step_icon(&q.tool), (r.x + 9.0, y + 16.0), 15.0, SOFT);
            let label = rect(r.x + 24.0, y, 180.0, BUTTON_H);
            c.text(q.tool.label(f), label, &style(13.5, SOFT));
        }

        /// What it was asked or answered, then its last steps, or its last change.
        fn draw_turn(&self, c: &Canvas, card: Rect, agent: &Agent) {
            let f = self.french;
            let r = rect(card.x + 14.0, card.y + 12.0, card.w - 28.0, card.h - 24.0);
            let steps = &agent.steps;
            let Some(last) = steps.last().filter(|_| agent.state == State::Running) else {
                let text = match (agent.message.is_empty(), agent.state) {
                    (false, _) => &agent.message[..],
                    (true, State::Running) => say(f, "Il réfléchit…", "Thinking…"),
                    _ => "",
                };
                let wrapped = Text {
                    wrap: true,
                    ..style(13.5, TEXT)
                };
                let asks = agent.state == State::Waiting;
                let room = if asks { r.h - 22.0 } else { r.h };
                c.text(text, rect(r.x, r.y, r.w, room), &wrapped);
                if asks {
                    let hint = say(f, "Réponds dans sa fenêtre", "Answer in its window");
                    let below = rect(r.x, r.y + r.h - 18.0, r.w, 18.0);
                    c.text(hint, below, &style(13.0, AMBER));
                }
                return;
            };
            let step_line = |step: &Step, y: f32, now: bool| {
                let front = if now { TEXT } else { SOFT };
                let mark = if now { BLUE } else { SOFT };
                let center = (r.x + 8.0, y + STEP_H / 2.0);
                icon(c, step_icon(step), center, 14.0, mark);
                let text = match &step.text[..] {
                    "" => step.label(f),
                    text => text,
                };
                let place = rect(r.x + 24.0, y, r.w - 24.0, STEP_H);
                c.text(text, place, &mono(12.5, front));
            };
            let changes = |s: &&Step| !s.removed.is_empty() || !s.added.is_empty();
            let Some(change) = steps.iter().rev().find(changes) else {
                for (i, step) in steps.iter().enumerate() {
                    let y = r.y + i as f32 * (STEP_H + 4.0);
                    step_line(step, y, i + 1 == steps.len());
                }
                return;
            };
            step_line(change, card.y + 8.0, std::ptr::eq(change, last));
            let mut y = card.y + 36.0;
            for (sign, text, ink) in [("-", &change.removed, RED), ("+", &change.added, GREEN)] {
                if text.is_empty() {
                    continue;
                }
                c.fill(rect(card.x, y, card.w, 23.0), 0.0, mix(CARD, ink, 0.16));
                c.fill(rect(card.x, y, 2.0, 23.0), 0.0, ink);
                c.text(sign, rect(r.x + 4.0, y, 14.0, 23.0), &mono(12.5, ink));
                let place = rect(r.x + 24.0, y, r.w - 24.0, 23.0);
                c.text(text, place, &mono(12.5, TEXT));
                y += 23.0;
            }
            if std::ptr::eq(change, last) {
                return;
            }
            let below = card.y + card.h - 46.0;
            c.line((card.x, below), (card.x + card.w, below), 1.0, LINE);
            step_line(last, below + 3.0, true);
            let doing = format!("{}…", last.label(f));
            let place = rect(r.x + 24.0, below + 23.0, r.w - 24.0, 17.0);
            c.text(&doing, place, &style(12.0, SOFT));
        }
    }

    /// The names of what it went through, `step` apart, each after its mark.
    fn draw_progress(c: &Canvas, agent: &Agent, french: bool, at: (f32, f32), step: (f32, f32)) {
        for (i, (name, mark)) in agent.progress(french).into_iter().enumerate() {
            let (x, y) = (at.0 + i as f32 * step.0, at.1 + i as f32 * step.1);
            let center = (x + 8.0, y + MARK_H / 2.0);
            let (ring, picture) = match mark {
                Mark::Reached => (GREEN, Some(icons::CHECK)),
                Mark::Now(State::Failed) => (RED, Some(icons::X)),
                Mark::Now(state) => (state_color(state), None),
                Mark::Ahead => (color(0xa8a7a3, 0.5), None),
            };
            match picture {
                Some(picture) => {
                    c.circle(center, 7.5, ring);
                    icon(c, picture, center, 10.0, BACK);
                }
                None => {
                    let place = rect(center.0 - 6.5, center.1 - 6.5, 13.0, 13.0);
                    c.outline(place, 6.5, 1.6, ring);
                    if mark != Mark::Ahead {
                        c.circle(center, 3.0, ring);
                    }
                }
            }
            let ink = match mark {
                Mark::Ahead => style(13.0, color(0xa8a7a3, 0.7)),
                Mark::Reached => style(13.0, TEXT),
                Mark::Now(_) => bold(13.0, TEXT),
            };
            c.text(name, rect(x + 21.0, y, 80.0, MARK_H), &ink);
        }
    }

    /// Invented agents, each with a name for its picture.
    pub fn agent_samples(french: bool) -> Vec<(&'static str, Pane)> {
        let step = |tool: &str, text: &str| Step {
            tool: tool.into(),
            text: text.into(),
            ..Default::default()
        };
        let edit = Step {
            removed: "let menu = old_menu();".into(),
            added: "let menu = new_menu(&settings);".into(),
            ..step("Edit", "menu.rs")
        };
        let now = Instant::now();
        let chip = |text: &str, state, shown| Chip {
            text: text.into(),
            state,
            shown,
            act: Act::Forget(text.into(), String::new()),
        };
        let view = |shown: Option<Agent>, question| {
            let state = shown.as_ref().map(|a| a.state);
            AgentsView {
                french,
                links: vec!["Claude"],
                mood: Mood::of(state, Duration::ZERO),
                time: None,
                at: now + Duration::from_secs(75),
                chips: vec![],
                first: 0,
                shown,
                question,
            }
        };
        let sample = |state, message: &str, steps: &[Step], question| {
            let mut did = [false; 3];
            if !steps.is_empty() {
                did = [true, steps.contains(&edit), false];
            }
            let agent = Agent {
                agent: "claude".into(),
                id: "1".into(),
                folder: r"C:\Dev\site".into(),
                state,
                message: message.into(),
                open: true,
                since: now,
                steps: steps.to_vec(),
                did,
            };
            AgentsView {
                chips: vec![
                    chip("site", Some(state), true),
                    chip("api", Some(State::Done), false),
                    chip("40 % Sauvegarde", None, false),
                ],
                ..view(Some(agent), question)
            }
        };
        let ask = |tool, lines: &[&str], whole| {
            Some(Asked {
                number: 1,
                tool: step(tool, ""),
                lines: lines.iter().map(|l| l.to_string()).collect(),
                whole,
                choice: None,
                picked: vec![],
                at: 0,
                count: 0,
            })
        };
        // As an agent sends them.
        let pick = |at: usize, picked: &[usize], questions: &str| {
            let input = crate::json::parse_json(questions.as_bytes())?;
            let choices = Choice::read(&input)?;
            Some(Asked {
                choice: Some(choices.get(at)?.clone()),
                picked: picked.to_vec(),
                at,
                count: choices.len(),
                ..ask("AskUserQuestion", &[], false)?
            })
        };
        let menu = r#"{"questions":[{"question":"Où ranger les réglages du nouveau menu ?","header":"Réglages","multiSelect":false,"options":[{"label":"Dans un fichier à part (Recommended)","description":"Plus facile à partager, mais une sauvegarde de plus à faire."},{"label":"Avec les autres","description":"Rien de nouveau à sauvegarder. Un ancien profil se lit toujours."},{"label":"Nulle part","description":"Le menu reprend son état de départ à chaque lancement."}]}]}"#;
        let tests = r#"{"questions":[{"question":"Quel style ?","options":[{"label":"Clair"},{"label":"Sombre"}]},{"question":"Quels tests lancer avant d'envoyer ?","header":"Tests","multiSelect":true,"options":[{"label":"Le menu","description":"42 tests, 3 secondes"},{"label":"Les réglages","description":"118 tests, 10 secondes"},{"label":"Tout","description":"479 tests, 30 secondes"}]}]}"#;
        let words = "Des mots qui prennent autant de place que possible dans cette carte. ";
        let options: Vec<_> = (1..=4)
            .map(|i| {
                format!(
                    r#"{{"label":"Réponse {i}","description":"{}"}}"#,
                    words.repeat(6)
                )
            })
            .collect();
        let tall = format!(
            r#"{{"questions":[{{"question":"{}?","options":[{}],"multiSelect":true}}]}}"#,
            words.repeat(2),
            options.join(",")
        );
        let push = ask("Bash", &["git push origin nouveau-menu"], true);
        // As wide as a question gets.
        let wide = "x".repeat(agents::COLUMNS);
        let long = ask(
            "Edit",
            &[
                "menu.rs",
                "- old_menu();",
                &format!("+ {}", &wide[2..]),
                "…",
            ],
            false,
        );
        let highest = ask("Bash", &[&wide[..]; agents::LINES], true);
        let read = [step("Grep", "old_menu"), step("Read", "menu.rs")];
        let test = step("Bash", "cargo test menu -- --nocapture --test-threads 1");
        let work = [&read[..], &[edit.clone(), test.clone()]].concat();
        let done = "Le nouveau menu est en place et les 42 tests passent. J'ai gardé l'ancien réglage pour les profils déjà enregistrés.";
        let prompt = "Remplace l'ancien menu par le nouveau";
        let (run, wait) = (State::Running, State::Waiting);
        let mut many = sample(run, prompt, &work, None);
        many.links = vec!["Claude", "Codex"];
        many.chips.splice(
            ..0,
            [
                chip("boutique", Some(wait), false),
                chip("un-projet-au-nom-très-long", Some(wait), false),
            ],
        );
        let mut both = sample(wait, "", &work, highest);
        both.links = vec!["Claude", "Codex"];
        let mut tallest = sample(wait, "", &work, pick(0, &[1], &tall));
        tallest.links = vec!["Claude", "Codex"];
        let idle = |mood| AgentsView {
            mood,
            ..view(None, None)
        };
        let all = vec![
            ("agents", sample(run, prompt, &work, None)),
            ("agents-edit", sample(run, prompt, &work[..3], None)),
            ("agents-read", sample(run, prompt, &read, None)),
            ("agents-start", sample(run, prompt, &[], None)),
            ("agents-many", many),
            ("agents-ask", sample(wait, "", &work, push)),
            ("agents-long", sample(wait, "", &work[..3], long)),
            ("agents-highest", both),
            ("agents-pick", sample(wait, "", &work, pick(0, &[], menu))),
            (
                "agents-pick-many",
                sample(wait, "", &work, pick(1, &[0, 1], tests)),
            ),
            ("agents-pick-tallest", tallest),
            (
                "agents-wait",
                sample(wait, "Claude a besoin de ton accord", &[], None),
            ),
            ("agents-done", sample(State::Done, done, &work, None)),
            (
                "agents-failed",
                sample(State::Failed, "Limite atteinte", &work, None),
            ),
            ("agents-idle", idle(Mood::Idle)),
            ("agents-sleepy", idle(Mood::Sleepy)),
        ];
        let pane = |(name, view)| (name, Pane::Agents(Box::new(view)));
        all.into_iter().map(pane).collect()
    }

    // The calls.

    /// Left edge of the right column.
    const RIGHT: f32 = 190.0;

    #[derive(Clone, Debug, PartialEq)]
    enum Part {
        Row(Side),
        /// One of the devices of the unfolded list.
        Choice(Side, usize),
        Camera,
    }

    impl CallsView {
        fn list(&self, side: Side) -> &[Audio] {
            match side {
                Side::Output => &self.outputs,
                Side::Input => &self.inputs,
            }
        }

        /// The right column, from the top.
        fn layout(&self, w: f32) -> Vec<(Rect, Part)> {
            let mut y = TOP + 56.0;
            let mut all = vec![];
            for side in [Side::Output, Side::Input] {
                all.push((rect(RIGHT, y, w - RIGHT - 24.0, 34.0), Part::Row(side)));
                y += 41.0;
                if self.open == Some(side) {
                    // More would leave the screen: Windows has its own page for those.
                    for i in 0..self.list(side).len().min(8) {
                        let place = rect(RIGHT + 8.0, y - 4.0, w - RIGHT - 40.0, 28.0);
                        all.push((place, Part::Choice(side, i)));
                        y += 29.0;
                    }
                }
            }
            let wide = pill_width(self.camera_label());
            all.push((rect(RIGHT, y, wide, 34.0), Part::Camera));
            all
        }

        fn camera_label(&self) -> &'static str {
            match self.camera {
                true => say(self.french, "Fermer la caméra", "Close the camera"),
                false => say(self.french, "Me voir à la caméra", "See my camera"),
            }
        }

        fn test(side: Side, testing: bool) -> Act {
            match side {
                Side::Output => Act::Chime,
                Side::Input => Act::TestMic(!testing),
            }
        }

        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let mut all = vec![];
            if self.muted.is_some() {
                let mic = rect(92.0 - 40.0, TOP + 23.0, 80.0, 80.0);
                all.push((mic, PaneAct::Hub(Act::Mic)));
            }
            for (r, part) in self.layout(w) {
                match part {
                    Part::Row(side) => {
                        let test = Self::test(side, self.level.is_some());
                        all.push((test_place(r), PaneAct::Hub(test)));
                        if !self.list(side).is_empty() {
                            all.push((r, PaneAct::Pick(side)));
                        }
                    }
                    Part::Choice(side, i) => {
                        let id = self.list(side)[i].id.clone();
                        all.push((r, PaneAct::Hub(Act::Device(id))));
                    }
                    Part::Camera => all.push((r, PaneAct::Hub(Act::Camera))),
                }
            }
            all
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let f = self.french;
            let is_over = |act: Act| over == Some(&PaneAct::Hub(act));
            let center = (92.0, TOP + 63.0);
            let (back, front, picture) = match self.muted {
                Some(true) => (LIGHT, BACK, icons::MIC_OFF),
                Some(false) if is_over(Act::Mic) => (CHIP_OVER, TEXT, icons::MIC),
                Some(false) => (OVER, TEXT, icons::MIC),
                None => (CARD, SOFT, icons::MIC_OFF),
            };
            c.circle(center, 40.0, back);
            icon(c, picture, center, 30.0, front);
            let (state, hint) = match self.muted {
                Some(true) => (
                    say(f, "Micro coupé", "Microphone off"),
                    say(f, "Clique pour l'ouvrir", "Click to turn it on"),
                ),
                Some(false) => (
                    say(f, "Micro ouvert", "Microphone on"),
                    say(f, "Clique pour le couper", "Click to turn it off"),
                ),
                None => (say(f, "Aucun micro", "No microphone"), ""),
            };
            let middle = |look| aligned(Align::Center, look);
            let below = rect(8.0, TOP + 114.0, 168.0, 18.0);
            c.text(state, below, &middle(bold(14.0, TEXT)));
            let below = rect(8.0, TOP + 131.0, 168.0, 18.0);
            c.text(hint, below, &middle(style(13.0, SOFT)));

            let title = match &self.call {
                Some(call) => call.as_str(),
                None => say(f, "Avant ton appel", "Before your call"),
            };
            let place = rect(RIGHT, TOP + 5.0, c.w - RIGHT - 24.0, 20.0);
            c.text(title, place, &style(16.0, TEXT));
            let words = if self.test_failed {
                say(
                    f,
                    "Le micro ne répond pas",
                    "The microphone does not answer",
                )
            } else if self.level.is_some() {
                say(
                    f,
                    "Parle : la barre doit bouger",
                    "Speak: the bar should move",
                )
            } else {
                say(
                    f,
                    "Vérifie ton casque et ton micro",
                    "Check your headset and microphone",
                )
            };
            let place = rect(RIGHT, TOP + 26.0, place.w, 18.0);
            c.text(words, place, &style(13.5, SOFT));

            for (r, part) in self.layout(c.w) {
                match part {
                    Part::Row(side) => self.draw_row(c, r, side, over),
                    Part::Choice(side, i) => {
                        let device = &self.list(side)[i];
                        if is_over(Act::Device(device.id.clone())) {
                            c.fill(r, 9.0, OVER);
                        }
                        let color = if device.default { TEXT } else { SOFT };
                        if device.default {
                            icon(c, icons::CHECK, (r.x + 13.0, r.y + 14.0), 14.0, TEXT);
                        }
                        let place = rect(r.x + 26.0, r.y, r.w - 34.0, r.h);
                        c.text(&device.name, place, &style(13.0, color));
                    }
                    Part::Camera => {
                        let over = is_over(Act::Camera);
                        pill(c, r, icons::CAMERA, self.camera_label(), self.camera, over);
                    }
                }
            }
        }

        fn draw_row(&self, c: &Canvas, r: Rect, side: Side, over: Option<&PaneAct>) {
            let f = self.french;
            let row_over = over == Some(&PaneAct::Pick(side));
            c.fill(r, 11.0, if row_over { OVER } else { CARD });
            // The volume of the headset, or what the microphone hears.
            let level = match side {
                Side::Output => self
                    .volume
                    .filter(|v| !v.muted)
                    .map(|v| v.percent as f32 / 100.0),
                Side::Input => self.level,
            };
            if let Some(level) = level.filter(|l| *l > 0.0) {
                let full = r.w - 74.0;
                let part = rect(r.x, r.y, full * level.min(1.0), r.h);
                unsafe {
                    let clip = edges(part);
                    let mode = D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
                    c.target.PushAxisAlignedClip(&clip, mode);
                    c.fill(r, 11.0, color(0xffffff, 0.1));
                    c.target.PopAxisAlignedClip();
                    // Only the bottom of the same shape: its corners stay round.
                    let clip = edges(rect(part.x, r.y + r.h - 2.0, part.w, 2.0));
                    c.target.PushAxisAlignedClip(&clip, mode);
                    c.fill(r, 11.0, LIGHT);
                    c.target.PopAxisAlignedClip();
                }
            }
            let list = self.list(side);
            let picture = match side {
                Side::Output => icons::HEADPHONES,
                Side::Input => icons::MIC,
            };
            icon(c, picture, (r.x + 18.0, r.y + 17.0), 16.0, TEXT);
            let none = say(f, "Aucun appareil", "No device");
            let name = list.iter().find(|d| d.default).or(list.first());
            let name = name.map_or(none, |d| &d.name);
            let look = bold(13.5, TEXT);
            let room = rect(r.x + 34.0, r.y, r.w - 130.0, r.h);
            c.text(name, room, &look);
            if !list.is_empty() {
                let end = room.x + c.measure(name, f32::MAX, &look).0.min(room.w) + 12.0;
                let sign = match self.open == Some(side) {
                    true => icons::CHEVRON_UP,
                    false => icons::CHEVRON_DOWN,
                };
                icon(c, sign, (end, r.y + 17.5), 14.0, SOFT);
            }
            let testing = side == Side::Input && self.level.is_some();
            let place = test_place(r);
            let test_over = over == Some(&PaneAct::Hub(Self::test(side, testing)));
            let (back, front) = match (testing, test_over) {
                (true, _) => (LIGHT, BACK),
                (_, true) => (CHIP_OVER, TEXT),
                _ => (CHIP, TEXT),
            };
            c.fill(place, 12.0, back);
            let label = match testing {
                true => say(f, "Arrêter", "Stop"),
                false => say(f, "Essayer", "Try"),
            };
            c.text(label, place, &aligned(Align::Center, bold(13.0, front)));
        }
    }

    fn test_place(row: Rect) -> Rect {
        rect(row.x + row.w - 70.0, row.y + 5.0, 65.0, 24.0)
    }

    // The calls of the apps of the PC.

    const ANSWER: Color = color(0x57e08f, 1.0);
    const REFUSE: Color = color(0xd3303a, 1.0);

    /// A square of this colour on every theme, with a letter in it.
    fn badge(c: &Canvas, r: Rect, back: u32, letter: char) {
        let plain = Canvas { look: None, ..*c };
        plain.fill(r, r.w * 0.28, color(back, 1.0));
        let [red, g, b] = Look::on(rgb(back));
        let ink = Color {
            r: red,
            g,
            b,
            a: 1.0,
        };
        let look = aligned(Align::Center, bold(r.w * 0.42, ink));
        plain.text(&letter.to_uppercase().to_string(), r, &look);
    }

    /// The initial of a name, or else of the app.
    fn face(c: &Canvas, r: Rect, name: &str, app: &App) {
        let letter = name.chars().find(|l| l.is_alphanumeric());
        badge(c, r, app.color, letter.unwrap_or(app.initial()));
    }

    /// A large button of a colour that means something, the same on every theme.
    fn sign(c: &Canvas, r: Rect, label: &str, back: Color, front: Color, over: bool) {
        let plain = Canvas { look: None, ..*c };
        plain.fill(r, r.h / 2.0, back);
        if over {
            plain.fill(r, r.h / 2.0, color(0xffffff, 0.18));
        }
        plain.text(label, r, &aligned(Align::Center, bold(15.0, front)));
    }

    impl RingView {
        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let act = |act| PaneAct::Hub(Act::Call(act));
            let y = TOP + 80.0;
            // Without its buttons, the app has to be opened.
            let acts = match self.ring.buttons {
                true => &[CallDo::Answer(true), CallDo::Answer(false), CallDo::Ignore][..],
                false => &[CallDo::Open, CallDo::Ignore],
            };
            let n = acts.len() as f32;
            let wide = (w - 2.0 * SIDE - (n - 1.0) * GAP) / n;
            let place = |i| rect(SIDE + i as f32 * (wide + GAP), y, wide, 44.0);
            (acts.iter().enumerate())
                .map(|(i, a)| (place(i), act(*a)))
                .collect()
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let t = call_apps::texts(self.french);
            let (ring, app) = (&self.ring, self.ring.app);
            face(
                c,
                rect(SIDE + 4.0, TOP + 10.0, 56.0, 56.0),
                &ring.caller,
                app,
            );
            let kind = match ring.kind {
                Kind::Unknown => t.kinds[0],
                Kind::Voice => t.kinds[1],
                Kind::Video => t.kinds[2],
            };
            let name = app.name(self.french);
            let look = aligned(Align::Right, style(13.0, SOFT));
            let place = rect(c.w - SIDE - 124.0, TOP + 14.0, 120.0, 22.0);
            c.text(name, place, &look);
            let used = c.measure(name, f32::MAX, &look).0.min(120.0) + 14.0;
            let x = SIDE + 74.0;
            let title = match &*ring.caller {
                "" => t.incoming.into(),
                caller => format!("{caller} {}", t.calls),
            };
            let place = rect(x, TOP + 14.0, c.w - x - SIDE - 4.0 - used, 24.0);
            c.text(&title, place, &bold(17.0, TEXT));
            let place = rect(x, TOP + 39.0, c.w - x - SIDE, 20.0);
            c.text(kind, place, &style(14.0, SOFT));
            for (r, act) in self.spots(c.w) {
                let over = over == Some(&act);
                match act {
                    PaneAct::Hub(Act::Call(CallDo::Answer(true))) => {
                        sign(c, r, t.accept, ANSWER, BACK, over);
                    }
                    PaneAct::Hub(Act::Call(CallDo::Answer(false))) => {
                        sign(c, r, t.decline, REFUSE, color(0xffffff, 1.0), over);
                    }
                    act => {
                        c.fill(r, 22.0, if over { CHIP_OVER } else { CHIP });
                        let look = aligned(Align::Center, bold(15.0, TEXT));
                        let label = match act {
                            PaneAct::Hub(Act::Call(CallDo::Ignore)) => t.ignore.into(),
                            _ => format!("{} {name}", t.open),
                        };
                        c.text(&label, r, &look);
                    }
                }
            }
        }
    }

    /// Points of a digit, line by line, or of the two points.
    const DIGITS: [[u8; 7]; 10] = [
        [
            0b01110, 0b10001, 0b10001, 0b10001, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b00100, 0b01100, 0b00100, 0b00100, 0b00100, 0b00100, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b00001, 0b00110, 0b01000, 0b10000, 0b11111,
        ],
        [
            0b01110, 0b10001, 0b00001, 0b00110, 0b00001, 0b10001, 0b01110,
        ],
        [
            0b00010, 0b00110, 0b01010, 0b10010, 0b11111, 0b00010, 0b00010,
        ],
        [
            0b11111, 0b10000, 0b11110, 0b00001, 0b00001, 0b10001, 0b01110,
        ],
        [
            0b01110, 0b10000, 0b10000, 0b11110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b11111, 0b00001, 0b00010, 0b00100, 0b00100, 0b01000, 0b01000,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01110, 0b10001, 0b10001, 0b01110,
        ],
        [
            0b01110, 0b10001, 0b10001, 0b01111, 0b00001, 0b00001, 0b01110,
        ],
    ];

    /// A time in points of light, its right end at `right`. Gives where it begins.
    fn dots(c: &Canvas, time: &str, right: f32, top: f32) -> f32 {
        const STEP: f32 = 3.6;
        let wide = |l: char| if l == ':' { 2.0 } else { 6.0 } * STEP;
        let left = right + STEP - time.chars().map(wide).sum::<f32>();
        let mut x = left;
        for l in time.chars() {
            let lines = match l.to_digit(10) {
                Some(d) => DIGITS[d as usize],
                None => [0, 0, 0b10000, 0, 0b10000, 0, 0],
            };
            for (y, line) in lines.iter().enumerate() {
                for i in (0..5).filter(|i| line & (0b10000 >> i) != 0) {
                    let point = (x + i as f32 * STEP, top + y as f32 * STEP);
                    c.circle(point, 1.45, TEXT);
                }
            }
            x += wide(l);
        }
        left
    }

    impl InCallView {
        /// Of a face with its name.
        const STEP: f32 = 72.0;
        const FACE: f32 = 50.0;

        fn muted(&self) -> bool {
            self.cut == Some(true) || self.call.muted == Some(true)
        }

        fn spots(&self, w: f32) -> Vec<(Rect, PaneAct)> {
            let wide = (w - 2.0 * SIDE - 2.0 * GAP) / 3.0;
            let acts = [CallDo::Mute, CallDo::Silence, CallDo::Hang];
            let mut all: Vec<_> = (acts.into_iter().enumerate())
                .map(|(i, act)| {
                    let x = SIDE + i as f32 * (wide + GAP);
                    let r = rect(x, TOP + 90.0, wide, 46.0);
                    (r, PaneAct::Hub(Act::Call(act)))
                })
                .collect();
            // The people lead to the app.
            let app = PaneAct::Hub(Act::Call(CallDo::Open));
            all.push((rect(SIDE, TOP + 6.0, w - 2.0 * SIDE, 76.0), app));
            all
        }

        fn draw(&self, c: &Canvas, over: Option<&PaneAct>) {
            let t = call_apps::texts(self.french);
            let call = &self.call;
            let time = format!("{:0>5}", self.time);
            let left = dots(c, &time, c.w - SIDE - 8.0, TOP + 26.0);
            self.draw_people(c, left - 14.0);
            for (r, act) in self.spots(c.w) {
                let over = over == Some(&act);
                let (picture, label, on) = match act {
                    PaneAct::Hub(Act::Call(CallDo::Mute)) if self.muted() => {
                        (icons::MIC_OFF, t.muted, true)
                    }
                    PaneAct::Hub(Act::Call(CallDo::Mute)) => {
                        let all = usize::from(call.muted.is_none());
                        (icons::MIC, t.mute[all], false)
                    }
                    PaneAct::Hub(Act::Call(CallDo::Silence)) if call.silent => {
                        (icons::VOLUME_X, t.silence[1], true)
                    }
                    PaneAct::Hub(Act::Call(CallDo::Silence)) => {
                        (icons::HEADPHONES, t.silence[0], false)
                    }
                    PaneAct::Hub(Act::Call(CallDo::Hang)) => {
                        let plain = Canvas { look: None, ..*c };
                        plain.fill(r, 18.0, REFUSE);
                        if over {
                            plain.fill(r, 18.0, color(0xffffff, 0.18));
                        }
                        draw_key(&plain, r, icons::PHONE_OFF, t.hang, color(0xffffff, 1.0));
                        continue;
                    }
                    _ => continue,
                };
                let (back, front) = match (on, over) {
                    (true, _) => (LIGHT, BACK),
                    (_, true) => (CHIP_OVER, TEXT),
                    _ => (CHIP, TEXT),
                };
                c.fill(r, 18.0, back);
                draw_key(c, r, picture, label, front);
            }
        }

        /// In rounds up to `right`, then how many more there are.
        fn draw_people(&self, c: &Canvas, right: f32) {
            // Without their names, the one who called, or only that there is a call.
            let alone = [Person::named(&self.call.caller)];
            let people = match &self.call.people {
                People::Names(people) => &people[..],
                _ => &alone,
            };
            let room = ((right - SIDE) / Self::STEP).max(1.0) as usize;
            let shown = match people.len() {
                n if n > room => room - 1,
                n => n,
            };
            let name = Text {
                align: Align::Center,
                ..style(13.0, TEXT)
            };
            let place = |i: usize| {
                let x = SIDE + i as f32 * Self::STEP;
                let round = rect(
                    x + (Self::STEP - Self::FACE) / 2.0,
                    TOP + 8.0,
                    Self::FACE,
                    Self::FACE,
                );
                (round, rect(x + 2.0, TOP + 61.0, Self::STEP - 4.0, 18.0))
            };
            for (i, person) in people[..shown].iter().enumerate() {
                let (round, under) = place(i);
                self.draw_face(c, round, person);
                let label = match &*person.name {
                    "" => call_apps::texts(self.french).live,
                    name => name,
                };
                c.text(label, under, &name);
            }
            if shown < people.len() {
                let (round, _) = place(shown);
                c.fill(round, Self::FACE / 2.0, CHIP);
                let more = format!("+{}", people.len() - shown);
                c.text(&more, round, &aligned(Align::Center, bold(16.0, TEXT)));
            }
        }

        fn draw_face(&self, c: &Canvas, r: Rect, person: &Person) {
            const HUES: [u32; 6] = [0x5b7cfa, 0xb85cf0, 0xe8618c, 0xe08a3c, 0x3fa66b, 0x2f9fb8];
            let radius = r.w / 2.0;
            if let Some(photo) = &person.photo
                && fill_picture(c, r, radius, photo).is_ok()
            {
                return;
            }
            let plain = Canvas { look: None, ..*c };
            let white = color(0xffffff, 1.0);
            let sum: usize = person.name.bytes().map(usize::from).sum();
            plain.fill(r, radius, color(HUES[sum % HUES.len()], 1.0));
            match person.name.chars().find(|l| l.is_alphanumeric()) {
                Some(l) => {
                    let look = aligned(Align::Center, bold(21.0, white));
                    plain.text(&l.to_uppercase().to_string(), r, &look);
                }
                None => {
                    let middle = (r.x + radius, r.y + radius);
                    icon(&plain, icons::PHONE, middle, 21.0, white);
                }
            }
        }
    }

    /// The picture of a large key, before its name, both in the middle.
    fn draw_key(c: &Canvas, r: Rect, picture: &str, label: &str, front: Color) {
        let look = bold(14.5, front);
        let wide = c.measure(label, f32::MAX, &look).0.min(r.w - 48.0);
        let x = r.x + (r.w - wide - 28.0) / 2.0;
        icon(c, picture, (x + 10.0, r.y + r.h / 2.0), 19.0, front);
        c.text(label, rect(x + 28.0, r.y, wide + 2.0, r.h), &look);
    }

    /// The calls with invented people, for the probes and the tests.
    pub fn call_samples(french: bool) -> Vec<(&'static str, Pane)> {
        let app = |name| App::of(name).unwrap_or(crate::call_apps::FIRST);
        let ring = |name, caller: &str, kind, buttons| {
            let (app, caller) = (app(name), caller.into());
            Pane::Ring(RingView {
                french,
                ring: Ring {
                    app,
                    caller,
                    kind,
                    buttons,
                },
            })
        };
        let live = |name, caller: &str, muted, silent, people| {
            Pane::InCall(InCallView {
                french,
                call: Live {
                    app: app(name),
                    since: std::time::Instant::now(),
                    caller: caller.into(),
                    muted,
                    silent,
                    people,
                },
                time: "12:05".into(),
                cut: Some(false),
            })
        };
        let names =
            |names: &[&str]| People::Names(names.iter().map(|n| Person::named(n)).collect());
        let many = [
            "Camille",
            "Noé",
            "Une personne au nom vraiment très long",
            "Inès",
            "Sacha",
            "Lou",
            "Maël",
        ];
        let long = "Une personne au nom vraiment très long";
        vec![
            ("ring", ring("whatsapp", "Camille", Kind::Video, true)),
            ("ring-long", ring("phone link", long, Kind::Voice, true)),
            ("ring-open", ring("discord", "", Kind::Unknown, false)),
            ("call", live("teams", "", Some(false), false, names(&many))),
            (
                "call-muted",
                live("zoom", "Camille", Some(true), true, names(&many[..2])),
            ),
            (
                "call-plain",
                live("phone link", long, None, false, People::Hidden),
            ),
        ]
    }

    // What lives behind the board.

    /// Loads kept: a minute.
    const KEPT: usize = 60;

    /// Reads the load of the PC every second, on its own thread, until dropped.
    struct Meter {
        loads: Arc<Mutex<VecDeque<Load>>>,
        _stop: Sender<()>,
    }

    impl Meter {
        fn start(notify: impl Fn() + Send + 'static) -> Meter {
            let loads: Arc<Mutex<VecDeque<Load>>> = Arc::default();
            let (stop, stopped) = channel();
            let kept = loads.clone();
            std::thread::spawn(move || {
                let wanted = Wanted {
                    gpu: true,
                    heat: true,
                    network: true,
                    cores: false,
                };
                let mut sampler = match Sampler::new(wanted) {
                    Ok(sampler) => sampler,
                    Err(e) => return crate::log(&format!("board, load: {e}")),
                };
                // Rates need two sights: the first one is not shown.
                sampler.read();
                while let Err(RecvTimeoutError::Timeout) =
                    stopped.recv_timeout(Duration::from_secs(1))
                {
                    let load = sampler.read();
                    let mut loads = kept.lock().unwrap();
                    if loads.len() == KEPT {
                        loads.pop_front();
                    }
                    loads.push_back(load);
                    drop(loads);
                    notify();
                }
            });
            Meter { loads, _stop: stop }
        }
    }

    /// To be kept as long as the island, on the thread of its window: the timer goes on while the
    /// tab is closed. Nothing is measured nor asked to a server then.
    pub struct Board {
        french: bool,
        notify: Arc<dyn Fn() + Send + Sync>,
        focus: Focus,
        sky: Sky,
        seen: bool,
        meter: Option<Meter>,
    }

    impl Board {
        /// `notify` runs on another thread, when there is something new to draw.
        pub fn new(french: bool, notify: impl Fn() + Send + Sync + 'static) -> Board {
            Board {
                french,
                notify: Arc::new(notify),
                focus: Focus::default(),
                sky: Sky::default(),
                seen: false,
                meter: None,
            }
        }

        /// The city the user chose, or nothing: then no server is asked. The same one changes
        /// nothing.
        pub fn set_city(&mut self, city: &str) {
            let sky = Sky::new(city);
            if sky.city() != self.sky.city() {
                self.sky = sky;
            }
        }

        /// Whether the tab is seen, and shows the load: it is only read then.
        pub fn show(&mut self, on: bool, load: bool) {
            self.seen = on;
            if !on || !load {
                self.meter = None;
            } else if self.meter.is_none() {
                let notify = self.notify.clone();
                self.meter = Some(Meter::start(move || notify()));
            }
        }

        pub fn act(&mut self, act: FocusAct) {
            self.focus.act(act, now());
        }

        /// The timer runs.
        pub fn counts(&self) -> bool {
            self.focus.timer.until.is_some()
        }

        /// True once at the end of a round or of a pause: play a sound, and show `focus_words`.
        pub fn rings(&mut self) -> bool {
            self.focus.rings(now())
        }

        /// What to say when it rings.
        pub fn focus_words(&self) -> &'static str {
            match self.focus.pause {
                true => say(
                    self.french,
                    "Bravo, fais une pause",
                    "Well done, take a break",
                ),
                false => say(self.french, "Pause finie", "The break is over"),
            }
        }

        /// When to call `rings`, or draw the next second while the tab is seen.
        pub fn next(&self) -> Option<Duration> {
            self.focus.timer.until?;
            let left = self.focus.timer.left(now());
            let wait = if self.seen { left.fract() } else { left };
            Some(Duration::from_secs_f64(wait + 0.01))
        }

        /// To be called only while the tab is seen: the weather is asked here when it is old, if
        /// a square shows it.
        pub fn view(&mut self, cells: [Cell; 4], center: Center) -> BoardView {
            self.sky.hear();
            if cells.contains(&Cell::Weather) {
                self.sky.ask(self.french);
            }
            let t = unsafe { GetLocalTime() };
            let today = when::days(t.wYear.into(), t.wMonth.into(), t.wDay.into());
            let weather = match &self.sky.weather {
                _ if self.sky.city().is_empty() => Weather::NoCity,
                _ if self.sky.unknown => Weather::Unknown,
                Some(w) => Weather::Known {
                    degrees: w.degrees,
                    code: w.code,
                    day: w.day,
                    range: (w.days.iter().find(|d| d.0 == today)).map(|d| (d.2, d.3)),
                },
                None => Weather::Waiting,
            };
            let loads = self.meter.as_ref();
            BoardView {
                cells: Box::new(cells),
                center,
                french: self.french,
                today,
                now: now(),
                focus: self.focus,
                city: self.sky.city().into(),
                weather,
                loads: loads.map_or(vec![], |m| {
                    m.loads.lock().unwrap().iter().copied().collect()
                }),
            }
        }
    }

    /// The home in several choices, with made up content.
    pub fn home_samples(french: bool) -> Vec<(&'static str, Pane)> {
        let peek = |square: Square, count, text: &str, sub: &str, tab| {
            let (icon, _) = peeked(square).unwrap_or((icons::MUSIC, Tab::Music));
            let name = crate::home::SQUARES.iter().find(|s| s.0 == square);
            Cell::Tab(Peek {
                icon,
                name: name.map_or("", |s| if french { s.2 } else { s.3 }),
                count,
                text: text.into(),
                sub: sub.into(),
                playing: (tab == Tab::Music && !sub.is_empty()).then_some(count == 0),
                tab,
            })
        };
        let song = "Une chanson au titre bien trop long";
        let music = peek(Square::Music, 0, song, "Personne", Tab::Music);
        let silence = peek(Square::Music, 0, "Aucune lecture en cours", "", Tab::Music);
        let mail = "Dans dix minutes, salle bleue, avec les plans";
        let alerts = peek(Square::Alerts, 12, "Agenda · Réunion", mail, Tab::Notices);
        let agents = peek(
            Square::Agents,
            2,
            "site-web",
            "Claude Code · En cours",
            Tab::Agents,
        );
        let event = "15:00 · Point avec toute l'équipe du projet";
        let day = peek(
            Square::Day,
            0,
            event,
            "18:00 · Arroser les plantes",
            Tab::Day,
        );
        let copy = "https://exemple.fr/une/page/tres/longue";
        let copies = peek(Square::Copies, 9, copy, "39 caractères", Tab::Clipboard);
        let files = peek(Square::Files, 3, "vacances.png", "", Tab::Shelf);
        let center = |icon, on, act| Center { icon, on, act };
        let remind = PaneAct::Hub(Act::Extra(Do::NewReminder));
        let remind = center(icons::ALARM_CLOCK, false, remind);
        let mic = center(icons::MIC_OFF, true, PaneAct::Hub(Act::Mic));
        let load = |i: u32| Load {
            cpu: Some(20.0 + (i * 7 % 23) as f32),
            gpu: Some(35.0 + (i * 5 % 17) as f32),
            gpu_heat: Some(61.0),
            ram: Some(61.0),
            down: Some(1_240_000.0),
            up: Some(88_000.0),
            zone_heat: None,
        };
        let sky = Weather::Known {
            degrees: 10.4,
            code: 2,
            day: true,
            range: Some((11.0, 8.2)),
        };
        let mut begun = Focus::default();
        begun.act(FocusAct::Toggle, -90.0);
        let view = |cells, center, weather, focus| {
            Pane::Board(BoardView {
                cells: Box::new(cells),
                center,
                french,
                today: 20_000,
                now: 0.0,
                focus,
                city: "Ville".into(),
                weather,
                loads: (0..60).map(load).collect(),
            })
        };
        use Cell::{Date, Focus as Timer, Load as Pc, Weather as Air};
        let usual = Focus::default();
        vec![
            (
                "home",
                view(
                    [Date, Timer, Air, music.clone()],
                    remind.clone(),
                    sky,
                    usual,
                ),
            ),
            (
                "home-first",
                view([Date, Timer, Air, silence], remind, Weather::NoCity, usual),
            ),
            (
                "home-tabs",
                view([alerts, agents, day, copies], mic.clone(), sky, usual),
            ),
            // Those of the last sample, each at the other end.
            (
                "home-turned",
                view([Timer, Pc, files, Date], mic.clone(), sky, begun),
            ),
            ("home-load", view([Pc, Air, Timer, Pc], mic, sky, begun)),
        ]
    }

    /// The icon of a square that looks into a tab, and that tab.
    pub fn peeked(square: Square) -> Option<(&'static str, Tab)> {
        Some(match square {
            Square::Date | Square::Focus | Square::Weather | Square::Load => return None,
            Square::Music => (icons::MUSIC, Tab::Music),
            Square::Alerts => (icons::BELL, Tab::Notices),
            Square::Agents => (icons::TERMINAL, Tab::Agents),
            Square::Day => (icons::CALENDAR_DAYS, Tab::Day),
            Square::Copies => (icons::CLIPBOARD, Tab::Clipboard),
            Square::Files => (icons::FOLDER, Tab::Shelf),
        })
    }

    fn now() -> f64 {
        std::time::UNIX_EPOCH
            .elapsed()
            .map_or(0.0, |t| t.as_secs_f64())
    }

    /// Asks which city, for `PaneAct::City`. `chosen` runs on another thread: save it, then give
    /// it to `Board::set_city`.
    pub fn ask_city(french: bool, chosen: impl Fn(String) + Send + 'static) {
        prompt::open(prompt::Kind::City, french, move |form| {
            let city = logic::one_line(&form.text);
            if city.is_empty() {
                return Err(say(french, "Écris une ville", "Type a city"));
            }
            chosen(city);
            Ok(())
        });
    }

    /// `--probe-panes`: the four tabs in their main states, for a minute. The load and the timer
    /// are real, the rest is made up; nothing is saved, and no microphone or camera opens. Only a
    /// click on the button of the weather, then a city, asks a server. `fr` or `en` after it chooses
    /// the language.
    pub fn probe() -> Result<()> {
        const W: f32 = 500.0;
        const H: f32 = 300.0;
        let language = std::env::args().nth(2);
        let french = language.map_or_else(when::french, |l| l == "fr");
        let waker = panel::Waker::here();
        let mut board = Board::new(french, move || waker.wake());
        board.show(true, true);
        let city: Arc<Mutex<Option<String>>> = Arc::default();
        let audio = |id: &str, name: &str, default| Audio {
            id: id.into(),
            name: name.into(),
            default,
        };
        let sites = |count: usize| -> Vec<Site> {
            let all = [
                "exemple.fr",
                "journal.example",
                "photos.example.org",
                "recettes.example",
            ];
            let all = all.iter().cycle().take(count);
            all.filter_map(|s| Site::new(s, None)).collect()
        };
        let calls = |muted, open, level| CallsView {
            french,
            muted: Some(muted),
            call: None,
            outputs: vec![
                audio("1", "Casque (modèle au nom vraiment très long)", true),
                audio("2", "Haut-parleurs", false),
            ],
            inputs: vec![audio("3", "Micro du casque", true)],
            open,
            volume: Some(Volume {
                percent: 35,
                muted: false,
            }),
            level,
            test_failed: false,
            camera: level.is_some(),
        };
        let phone = |on, devices: &[&str]| PhoneView {
            french,
            on,
            devices: devices.iter().map(|d| d.to_string()).collect(),
        };
        let mut open = None;
        let mut first = 1;
        let mut over: Option<(usize, PaneAct)> = None;
        for theme in [Theme::Black, Theme::Rose, Theme::PureWhite] {
            let (all, look) = (call_samples(french), Look::new(theme, None));
            let mut window = Panel::new(Default::default())?;
            window.place(0, 0, 2.0 * W, 3.0 * 220.0)?;
            window.draw(|c| {
                for (i, (_, pane)) in all.iter().enumerate() {
                    let (x, y) = ((i / 3) as f32 * W, (i % 3) as f32 * 220.0);
                    unsafe { c.target.SetTransform(&Matrix3x2::translation(x, y)) };
                    let own = Canvas {
                        w: W,
                        h: 220.0,
                        look: Some(look),
                        ..*c
                    };
                    own.fill(rect(4.0, 4.0, W - 8.0, pane.height(W)), 28.0, BACK);
                    pane.draw(&own, None);
                }
                unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
            })?;
            window.save(&std::env::temp_dir().join(format!("orbit-calls-{theme:?}.bmp")))?;
        }
        for (name, pane) in agent_samples(french)
            .into_iter()
            .chain(home_samples(french))
        {
            for (theme, end) in [(Theme::Black, ""), (Theme::PureWhite, "-pale")] {
                let mut window = Panel::new(Default::default())?;
                let h = pane.height(W);
                window.place(0, 0, W, h)?;
                window.draw(|c| {
                    let look = Some(Look::new(theme, None));
                    let c = &Canvas { look, ..*c };
                    c.fill(rect(0.0, 0.0, W, h), 28.0, BACK);
                    pane.draw(c, None);
                })?;
                window.save(&std::env::temp_dir().join(format!("orbit-{name}{end}.bmp")))?;
            }
        }
        let mut window = Panel::new(Default::default())?;
        window.place(100, 60, 3.0 * W + 40.0, 3.0 * H + 40.0)?;
        let end = std::time::Instant::now() + Duration::from_secs(60);
        while std::time::Instant::now() < end {
            if board.rings() {
                crate::log(&format!("panes: {}", board.focus_words()));
            }
            if let Some(city) = city.lock().unwrap().take() {
                board.set_city(&city);
            }
            let cells = [Cell::Date, Cell::Focus, Cell::Weather, Cell::Load];
            let center = Center {
                icon: icons::ALARM_CLOCK,
                on: false,
                act: PaneAct::Hub(Act::Extra(Do::NewReminder)),
            };
            let view = board.view(cells.clone(), center.clone());
            let known = BoardView {
                city: "Ville".into(),
                weather: Weather::Known {
                    degrees: 10.4,
                    code: 0,
                    day: false,
                    range: Some((11.0, 8.2)),
                },
                loads: view.loads.clone(),
                focus: Focus::default(),
                cells: Box::new(cells),
                center,
                ..view
            };
            let list = |count, first, on| SitesView {
                french,
                on,
                sites: sites(count),
                first,
            };
            let panes = [
                Pane::Board(known),
                Pane::Board(view),
                Pane::Sites(list(4, 0, true)),
                Pane::Sites(list(13, first, true)),
                Pane::Sites(list(0, 0, false)),
                Pane::Phone(phone(false, &[])),
                Pane::Phone(phone(
                    true,
                    &["Téléphone de test", "Vieux téléphone", "Tablette"],
                )),
                Pane::Calls(calls(false, open, None)),
                Pane::Calls(calls(true, Some(Side::Output), Some(0.6))),
            ];
            let corner = |i: usize| {
                let (x, y) = ((i % 3) as f32, (i / 3) as f32);
                (10.0 + x * (W + 10.0), 10.0 + y * (H + 10.0))
            };
            window.draw(|c| {
                c.fill(rect(0.0, 0.0, c.w, c.h), 0.0, color(0x55565a, 1.0));
                for (i, pane) in panes.iter().enumerate() {
                    let h = pane.height(W);
                    let (x, y) = corner(i);
                    unsafe { c.target.SetTransform(&Matrix3x2::translation(x, y)) };
                    c.fill(rect(0.0, 0.0, W, h), 28.0, BACK);
                    let own = Canvas { w: W, h, ..*c };
                    let over = over.as_ref().filter(|o| o.0 == i);
                    pane.draw(&own, over.map(|o| &o.1));
                }
                unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
            })?;
            let at = |x: f32, y: f32| {
                panes.iter().enumerate().find_map(|(i, pane)| {
                    let (left, top) = corner(i);
                    Some((i, pane.hit(W, x - left, y - top)?))
                })
            };
            let wait = board.next().unwrap_or(Duration::from_secs(1));
            let Some(events) = panel::wait(Some(wait)) else {
                break;
            };
            for (_, input) in events {
                match input {
                    Input::Move(x, y) => over = at(x, y),
                    Input::Leave => over = None,
                    Input::Wheel(delta) => {
                        first = first.saturating_add_signed(delta.signum() as isize);
                    }
                    Input::Up(x, y) => match at(x, y).map(|a| a.1) {
                        Some(PaneAct::Focus(act)) => board.act(act),
                        Some(PaneAct::Pick(side)) => open = (open != Some(side)).then_some(side),
                        Some(PaneAct::City) => {
                            let city = city.clone();
                            ask_city(french, move |name| {
                                *city.lock().unwrap() = Some(name);
                                waker.wake();
                            });
                        }
                        Some(act) => crate::log(&format!("panes: {act:?}")),
                        None => {}
                    },
                    _ => {}
                }
            }
        }
        Ok(())
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn only_a_whole_question_can_be_allowed() {
            for (name, pane) in agent_samples(true) {
                let spots = pane.spots(500.0);
                let can = |yes| {
                    spots
                        .iter()
                        .any(|(_, a)| *a == PaneAct::Hub(Act::Answer(1, yes)))
                };
                let whole = matches!(name, "agents-ask" | "agents-highest");
                let asks = whole || name == "agents-long";
                assert_eq!((can(true), can(false)), (whole, asks), "{name}");
                assert!(spots.iter().all(|(r, _)| r.y + r.h <= pane.height(500.0)));
                assert!(pane.height(500.0) <= logic::VIEW_H, "{name}");
                let picks = spots
                    .iter()
                    .filter(|(_, a)| matches!(a, PaneAct::Hub(Act::Pick(..))));
                let wanted = match name {
                    "agents-pick" => 3,
                    // With a button to go on, and one to go back.
                    "agents-pick-many" | "agents-pick-tallest" => 5,
                    _ => 0,
                };
                assert_eq!(picks.count(), wanted, "{name}");
            }
        }

        #[test]
        fn chips_scroll_to_the_last_one() {
            let samples = agent_samples(true).into_iter();
            let mut samples = samples.filter(|(name, _)| *name == "agents-many");
            let Some((_, Pane::Agents(mut view))) = samples.next() else {
                panic!("no sample");
            };
            let (row, after) = view.row(500.0, 0);
            assert!(after > 0 && row.len() + after == view.chips.len());
            view.first = view.scrolled(99);
            let (row, after) = view.row(500.0, view.first);
            assert_eq!((after, view.scrolled(0)), (0, view.first));
            // What the script shows stays there, and nothing overlaps.
            assert_eq!(row[0].0, view.chips.len() - 1);
            assert!(row[1..].iter().all(|(_, r)| r.x + r.w < row[0].1.x));
            view.chips.clear();
            assert_eq!(view.scrolled(5), 0);
        }

        #[test]
        fn a_preview_opens_its_tab_under_its_own_buttons() {
            for (name, pane) in home_samples(true) {
                let spots = pane.spots(500.0);
                let end = pane.height(500.0) - BOTTOM;
                assert!(
                    spots
                        .iter()
                        .all(|(r, _)| r.x >= SIDE && r.x + r.w <= 500.0 - SIDE)
                );
                assert!(spots.iter().all(|(r, _)| r.y >= TOP && r.y + r.h <= end));
                let Pane::Board(home) = &pane else {
                    panic!("{name}");
                };
                // The one in the middle goes over the corners of the four squares.
                let middle = (250.0, TOP + HIGH + GAP / 2.0);
                assert_eq!(
                    pane.hit(500.0, middle.0, middle.1),
                    Some(home.center.act.clone())
                );
                for (r, cell) in cards(500.0).into_iter().zip(home.cells.iter()) {
                    let Cell::Tab(peek) = cell else { continue };
                    let open = Some(PaneAct::Open(peek.tab));
                    assert_eq!(pane.hit(500.0, r.x + 30.0, r.y + 40.0), open);
                    let play = play_spot(r);
                    let play = pane.hit(500.0, play.x + 16.0, play.y + 16.0);
                    let playing = peek.playing.map(|_| PaneAct::Play);
                    assert_eq!(play, playing.or(open), "{name}");
                }
            }
        }

        #[test]
        fn spots_stay_inside() {
            for (name, pane) in call_samples(true) {
                let spots = pane.spots(500.0);
                let inside = |r: &Rect| r.y + r.h <= pane.height(500.0) && r.x + r.w <= 480.0;
                assert!(spots.iter().all(|(r, _)| inside(r)), "{name}");
            }
            let site = Site::new("example.com", None).unwrap();
            for count in 0..30 {
                let pane = Pane::Sites(SitesView {
                    french: true,
                    on: true,
                    sites: vec![site.clone(); count],
                    first: 99,
                });
                let spots = pane.spots(500.0);
                assert!(spots.iter().all(|(r, _)| r.y + r.h <= pane.height(500.0)));
                let last = PaneAct::Hub(Act::Extra(Do::NewSite));
                assert_eq!(spots.last().unwrap().1, last);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounds_and_pauses() {
        let mut f = Focus::default();
        f.act(FocusAct::Toggle, 0.0);
        assert!(!f.rings(1499.0));
        f.act(FocusAct::More, 100.0);
        assert_eq!((f.minutes, f.timer.left(100.0)), (30, 1700.0));
        f.act(FocusAct::Toggle, 100.0);
        assert!(!f.rings(9999.0));
        f.act(FocusAct::Toggle, 200.0);
        assert!(f.rings(1900.0));
        assert_eq!((f.pause, f.timer.left(1900.0)), (true, 300.0));
        f.act(FocusAct::Less, 1900.0);
        assert_eq!(f.timer.left(1900.0), 300.0);
        assert!(f.rings(2200.0) && !f.rings(9999.0));
        assert_eq!(f, Focus::round(25));
        for _ in 0..50 {
            f.act(FocusAct::Less, 0.0);
        }
        assert_eq!((f.minutes, f.timer.left(0.0)), (5, 300.0));
    }

    #[test]
    fn reset_goes_back_to_the_chosen_round() {
        let mut f = Focus::default();
        f.act(FocusAct::More, 0.0);
        assert!(!f.begun());
        f.act(FocusAct::Toggle, 0.0);
        assert!(f.begun());
        f.act(FocusAct::Toggle, 60.0);
        assert!(f.begun());
        f.act(FocusAct::Reset, 60.0);
        assert_eq!(f, Focus::round(30));
        f.act(FocusAct::Toggle, 0.0);
        assert!(f.rings(1800.0) && f.begun());
        f.act(FocusAct::Reset, 1800.0);
        assert!(!f.begun());
    }

    #[test]
    fn weeks_of_the_year() {
        let week = |y, m, d| week(crate::when::days(y, m, d));
        assert_eq!(week(2026, 12, 28), 53);
        assert_eq!(week(2027, 1, 3), 53);
        assert_eq!(week(2027, 1, 4), 1);
        assert_eq!(week(2024, 12, 30), 1);
    }
}
