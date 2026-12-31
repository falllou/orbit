//! Widgets placed on the desktop, all drawn from one thread.
//!
//! `Widgets::start` shows the saved ones; the island adds more with `Widgets::add`. The rest
//! happens on each widget: drag to move, right click for its menu.
//!
//! What a widget says (`View`) is apart from its window, so another surface, such as a taskbar
//! band, can keep a `live::Widget` and paint it with `draw::draw` in the room it has.

#[cfg(windows)]
mod art;
pub mod calc;
#[cfg(windows)]
mod cards;
mod care;
mod chrome;
mod clock;
#[cfg(windows)]
pub mod draw;
#[cfg(windows)]
pub mod edit;
mod feeds;
mod gif;
mod globe;
mod layout;
#[cfg(windows)]
pub mod live;
mod moves;
pub mod online;
#[cfg(windows)]
mod pc;
#[cfg(windows)]
mod scenes;
pub mod skin;
mod sky;
pub mod time;
pub mod typed;
pub mod usage;
#[cfg(windows)]
mod win;
#[cfg(windows)]
pub mod worker;
#[cfg(windows)]
mod zone;

use crate::json::{Json, object, parse_json};
use crate::logic::Rect;
use crate::music::Levels;
use std::sync::Arc;

#[cfg(windows)]
pub use pc::{Power, active_app, processors};
#[cfg(windows)]
pub use win::{Widgets, choose_file, choose_folder, families, invented, probe};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Clock,
    Dial,
    World,
    Timer,
    Countdown,
    Progress,
    Calculator,
    Tasks,
    Agenda,
    Note,
    Text,
    Photos,
    Cover,
    Batteries,
    Pc,
    Disk,
    ScreenTime,
    GameTime,
    Weather,
    Air,
    Sky,
    Currency,
    Ping,
    Site,
    ClaudePlan,
    CodexPlan,
    GitHub,
    Followers,
    Stocks,
    Gif,
    Month,
    Network,
    Volume,
    Spectrum,
    Bin,
    Performance,
    Heat,
    Cores,
    Gpu,
    Memory,
    Crypto,
    Scene,
    Moon,
    SunPath,
    Wind,
    Flip,
    Stopwatch,
    Cube,
}

/// The parts of the menu that adds a widget.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Family {
    Pc,
    Money,
    Sky,
    Day,
}

impl Family {
    pub const ALL: [Family; 4] = [Family::Pc, Family::Money, Family::Sky, Family::Day];

    pub fn name(self, fr: bool) -> &'static str {
        match self {
            Family::Pc => t(fr, "Ce PC", "This PC"),
            Family::Money => t(fr, "Argent", "Money"),
            Family::Sky => t(fr, "Ciel et monde", "Sky and world"),
            Family::Day => t(fr, "Tous les jours", "Every day"),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Size {
    Small,
    Medium,
    Large,
}

impl Size {
    pub const ALL: [Size; 3] = [Size::Small, Size::Medium, Size::Large];

    /// In units of `Canvas`. Two small ones and the gap between them are as wide as a medium one.
    pub fn units(self) -> (f32, f32) {
        const W: f32 = 136.0;
        const H: f32 = 112.0;
        match self {
            Size::Small => (W, H),
            Size::Medium => (2.0 * W + layout::GAP, H),
            Size::Large => (2.0 * W + layout::GAP, 2.0 * H + layout::GAP),
        }
    }
}

pub struct Info {
    pub kind: Kind,
    /// In the saved file: never change one.
    pub id: &'static str,
    name: (&'static str, &'static str),
    size: Size,
    /// What the user can type, shown until it is there. Empty when there is nothing to type.
    ask: (&'static str, &'static str),
}

const fn info(
    kind: Kind,
    id: &'static str,
    name: (&'static str, &'static str),
    size: Size,
    ask: (&'static str, &'static str),
) -> Info {
    Info {
        kind,
        id,
        name,
        size,
        ask,
    }
}

const NOTHING: (&str, &str) = ("", "");

/// Every widget, in the order of the menu.
pub const KINDS: &[Info] = &[
    info(
        Kind::Clock,
        "clock",
        ("Horloge", "Clock"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Dial,
        "dial",
        ("Horloge à aiguilles", "Analog clock"),
        Size::Small,
        NOTHING,
    ),
    info(
        Kind::World,
        "world",
        ("Horloge mondiale", "World clock"),
        Size::Medium,
        (
            "Écris tes villes : Tokyo, New York",
            "Type your cities: Tokyo, New York",
        ),
    ),
    info(
        Kind::Timer,
        "timer",
        ("Minuteur", "Timer"),
        Size::Medium,
        ("Durée : 5 ou 4:30", "Duration: 5 or 4:30"),
    ),
    info(
        Kind::Countdown,
        "countdown",
        ("Compte à rebours", "Countdown"),
        Size::Medium,
        (
            "Écris une date et un nom : 25/12 Noël",
            "Type a date and a name: 12/25 Christmas",
        ),
    ),
    info(
        Kind::Progress,
        "progress",
        ("Avancement du jour et de l'année", "Day and year progress"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Calculator,
        "calculator",
        ("Calculatrice", "Calculator"),
        Size::Large,
        NOTHING,
    ),
    info(
        Kind::Tasks,
        "tasks",
        ("Tâches", "Tasks"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Agenda,
        "agenda",
        ("Agenda", "Calendar"),
        Size::Small,
        NOTHING,
    ),
    info(
        Kind::Note,
        "note",
        ("Note", "Note"),
        Size::Medium,
        ("Clique pour écrire une note", "Click to write a note"),
    ),
    info(
        Kind::Text,
        "text",
        ("Texte", "Text"),
        Size::Medium,
        ("Clique pour écrire un texte", "Click to write a text"),
    ),
    info(
        Kind::Photos,
        "photos",
        ("Photos", "Photos"),
        Size::Large,
        (
            "Clique pour choisir un dossier de photos",
            "Click to choose a folder of photos",
        ),
    ),
    info(
        Kind::Cover,
        "cover",
        ("Pochette", "Album cover"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Batteries,
        "batteries",
        ("Batteries", "Batteries"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Pc,
        "pc",
        ("État du PC", "PC status"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Disk,
        "disk",
        ("Disques", "Disks"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::ScreenTime,
        "screen-time",
        ("Temps d'écran", "Screen time"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::GameTime,
        "game-time",
        ("Temps de jeu", "Game time"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Weather,
        "weather",
        ("Météo", "Weather"),
        Size::Medium,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(
        Kind::Air,
        "air",
        ("Qualité de l'air", "Air quality"),
        Size::Medium,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(
        Kind::Sky,
        "sky",
        ("Soleil et lune", "Sun and moon"),
        Size::Medium,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(
        Kind::Currency,
        "currency",
        ("Devises", "Currency"),
        Size::Medium,
        (
            "Écris un montant et deux devises : 100 EUR USD",
            "Type an amount and two currencies: 100 EUR USD",
        ),
    ),
    info(
        Kind::Ping,
        "ping",
        ("Ping", "Ping"),
        Size::Medium,
        ("Écris une adresse : 1.1.1.1", "Type an address: 1.1.1.1"),
    ),
    info(
        Kind::Site,
        "site",
        ("Test de site", "Website check"),
        Size::Medium,
        (
            "Écris l'adresse d'un site : exemple.fr",
            "Type the address of a website: example.com",
        ),
    ),
    info(
        Kind::ClaudePlan,
        "claude-plan",
        ("Consommation de Claude", "Claude usage"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::CodexPlan,
        "codex-plan",
        ("Consommation de Codex", "Codex usage"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::GitHub,
        "github",
        ("Activité GitHub", "GitHub activity"),
        Size::Medium,
        (
            "Écris un nom d'utilisateur GitHub",
            "Type a GitHub user name",
        ),
    ),
    info(
        Kind::Followers,
        "followers",
        ("Abonnés", "Followers"),
        Size::Medium,
        (
            "Écris un compte : nom.bsky.social, @nom@serveur Mastodon, ou un nom GitHub",
            "Type an account: name.bsky.social, @name@server for Mastodon, or a GitHub name",
        ),
    ),
    info(
        Kind::Stocks,
        "stocks",
        ("Bourse", "Stocks"),
        Size::Medium,
        (
            "Écris ta clé gratuite d'alphavantage.co, puis des actions : AAPL, MSFT",
            "Type your free key from alphavantage.co, then stocks: AAPL, MSFT",
        ),
    ),
    info(
        Kind::Gif,
        "gif",
        ("Image animée (GIF)", "Animated picture (GIF)"),
        Size::Medium,
        (
            "Clique pour choisir un GIF de ce PC",
            "Click to choose a GIF from this PC",
        ),
    ),
    info(
        Kind::Month,
        "month",
        ("Mois", "Month"),
        Size::Large,
        NOTHING,
    ),
    info(
        Kind::Network,
        "network",
        ("Réseau", "Network"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Volume,
        "volume",
        ("Volume", "Volume"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Spectrum,
        "spectrum",
        ("Ondes sonores", "Sound waves"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Bin,
        "bin",
        ("Corbeille", "Recycle bin"),
        Size::Small,
        NOTHING,
    ),
    info(
        Kind::Performance,
        "performance",
        ("Performances", "Performance"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Heat,
        "temperatures",
        ("Températures", "Temperatures"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Cores,
        "processor",
        ("Processeur", "Processor"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Gpu,
        "graphics",
        ("Carte graphique", "Graphics card"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Memory,
        "memory",
        ("Mémoire", "Memory"),
        Size::Small,
        NOTHING,
    ),
    info(
        Kind::Crypto,
        "crypto",
        ("Cryptomonnaies", "Crypto"),
        Size::Medium,
        (
            "Écris jusqu'à trois monnaies, puis l'euro ou le dollar : BTC ETH SOL EUR",
            "Type up to three coins, then a currency: BTC ETH SOL USD",
        ),
    ),
    info(
        Kind::Scene,
        "weather-day",
        ("Météo sur 24 heures", "24-hour weather"),
        Size::Large,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(Kind::Moon, "moon", ("Lune", "Moon"), Size::Small, NOTHING),
    info(
        Kind::SunPath,
        "sun-path",
        ("Course du soleil", "Sun path"),
        Size::Medium,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(
        Kind::Wind,
        "wind",
        ("Vent", "Wind"),
        Size::Medium,
        ("Écris une ville : Lyon", "Type a city: London"),
    ),
    info(
        Kind::Flip,
        "flip",
        ("Horloge à volets", "Flip clock"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Stopwatch,
        "stopwatch",
        ("Chronomètre", "Stopwatch"),
        Size::Medium,
        NOTHING,
    ),
    info(
        Kind::Cube,
        "cube",
        ("Cube de photos", "Photo cube"),
        Size::Large,
        (
            "Clique pour choisir un dossier de photos",
            "Click to choose a folder of photos",
        ),
    ),
];

impl Info {
    pub fn name(&self, fr: bool) -> &'static str {
        t(fr, self.name.0, self.name.1)
    }

    pub fn ask(&self, fr: bool) -> &'static str {
        t(fr, self.ask.0, self.ask.1)
    }
}

impl Kind {
    pub fn family(self) -> Family {
        match self {
            Kind::Pc
            | Kind::Performance
            | Kind::Network
            | Kind::Batteries
            | Kind::Heat
            | Kind::Cores
            | Kind::Gpu
            | Kind::Memory
            | Kind::Disk
            | Kind::Spectrum
            | Kind::Volume
            | Kind::Bin
            | Kind::Ping
            | Kind::Site
            | Kind::ScreenTime
            | Kind::GameTime => Family::Pc,
            Kind::Crypto | Kind::Currency | Kind::Stocks => Family::Money,
            Kind::Weather
            | Kind::Scene
            | Kind::World
            | Kind::Sky
            | Kind::Moon
            | Kind::SunPath
            | Kind::Wind
            | Kind::Air => Family::Sky,
            Kind::Clock
            | Kind::Dial
            | Kind::Flip
            | Kind::Month
            | Kind::Agenda
            | Kind::Cover
            | Kind::Timer
            | Kind::Stopwatch
            | Kind::Countdown
            | Kind::Progress
            | Kind::Tasks
            | Kind::Calculator
            | Kind::Note
            | Kind::Text
            | Kind::Photos
            | Kind::Cube
            | Kind::Gif
            | Kind::ClaudePlan
            | Kind::CodexPlan
            | Kind::GitHub
            | Kind::Followers => Family::Day,
        }
    }

    pub fn info(self) -> &'static Info {
        KINDS.iter().find(|i| i.kind == self).unwrap_or(&KINDS[0])
    }
}

/// The text in the language of the interface.
pub fn t<'a>(fr: bool, french: &'a str, english: &'a str) -> &'a str {
    if fr { french } else { english }
}

/// More would only slow the desktop down.
const MAX_WIDGETS: usize = 64;
const MAX_TEXT: usize = 20_000;

/// What is kept of a widget between two runs.
#[derive(Clone, Debug, PartialEq)]
pub struct Saved {
    pub kind: Kind,
    pub size: Size,
    /// Corner, in pixels of the desktop.
    pub x: f32,
    pub y: f32,
    pub locked: bool,
    /// What the user typed: a city, a note, one task per line…
    pub text: String,
    /// Where the typed city is, once a server told it: it is not asked again.
    pub place: Option<online::Place>,
    /// Letters of metal, for the text widget.
    pub chrome: bool,
    /// The colours of its card.
    pub tint: skin::Tint,
}

impl Saved {
    /// In units of `Canvas`. The clock spans one, two or three columns of cards.
    pub fn units(&self) -> (f32, f32) {
        match (self.kind, self.size) {
            (Kind::Clock, Size::Small) => (280.0, 100.0),
            (Kind::Clock, Size::Medium) => (568.0, 200.0),
            (Kind::Clock, Size::Large) => (856.0, 300.0),
            (_, size) => size.units(),
        }
    }
}

pub fn write_all(all: &[Saved]) -> String {
    let one = |w: &Saved| {
        object([
            ("kind", w.kind.info().id.into()),
            ("size", Json::Number(w.size as u8 as f64)),
            ("x", Json::Number(w.x.into())),
            ("y", Json::Number(w.y.into())),
            ("locked", Json::Bool(w.locked)),
            ("text", w.text.as_str().into()),
            (
                "place",
                w.place.as_ref().map_or(Json::Null, online::Place::write),
            ),
            ("chrome", Json::Bool(w.chrome)),
            ("tint", w.tint.word().into()),
        ])
    };
    object([("widgets", Json::Array(all.iter().map(one).collect()))]).to_string()
}

/// `None` when the file is not one of ours. Widgets this version does not know are left out.
pub fn read_all(bytes: &[u8]) -> Option<Vec<Saved>> {
    let json = parse_json(bytes)?;
    json.get("widgets")?;
    let one = |w: &Json| {
        let id = w.str("kind")?;
        // Far outside any desktop, a position would lose its precision, then the widget.
        let place = |key| Some(w.number(key)?.clamp(-1e5, 1e5).round() as f32);
        Some(Saved {
            kind: KINDS.iter().find(|i| i.id == id)?.kind,
            size: *Size::ALL.get(w.number("size")? as usize)?,
            x: place("x")?,
            y: place("y")?,
            locked: w.bool("locked").unwrap_or(false),
            text: w.str("text")?.chars().take(MAX_TEXT).collect(),
            place: w.get("place").and_then(online::Place::read),
            chrome: w.bool("chrome").unwrap_or(false),
            tint: skin::Tint::read(w.str("tint")),
        })
    };
    let all = json.list("widgets").iter().filter_map(one);
    Some(all.take(MAX_WIDGETS).collect())
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Row {
    pub label: String,
    pub value: String,
    /// From 0 to 1, drawn as a bar.
    pub gauge: Option<f32>,
}

/// All that a widget shows. Drawn again only when it differs from the last one.
#[derive(Clone, Debug, PartialEq)]
// One per widget on screen: the spare bytes do not matter.
#[allow(clippy::large_enum_variant)]
pub enum View {
    /// Most widgets: a small title, a large value, a detail, then rows if there is room.
    Card(Card),
    /// Hands, as parts of a turn. The day and the date are for a wide one.
    Dial {
        hour: f32,
        minute: f32,
        /// Only while it may move.
        second: Option<f32>,
        day: String,
        date: String,
    },
    /// From the task `first`, for a list longer than the widget. `add` is the text of the last line.
    Tasks {
        tasks: Vec<(bool, String)>,
        first: usize,
        add: &'static str,
    },
    /// `big` fills the widget, otherwise the text reads from the top.
    Text {
        text: String,
        big: bool,
        /// Letters of metal, without a card.
        chrome: bool,
    },
    Calculator {
        expression: String,
        result: String,
    },
    /// Fills the widget, with its two texts beside or over it when there are some.
    Picture {
        picture: Arc<Picture>,
        title: String,
        detail: String,
    },
    /// The song that plays, as a record.
    Music(Music),
    /// The sound alone.
    Spectrum(Levels),
    /// One picture on each face, or the same again, turned in radians.
    Cube {
        faces: Vec<Arc<Picture>>,
        turn: (f32, f32),
    },
}

#[derive(Clone, Debug, PartialEq)]
pub struct Music {
    /// In the middle of the record.
    pub picture: Option<Arc<Picture>>,
    pub title: String,
    pub artist: String,
    pub playing: bool,
    /// Part played, then the time from the start and the whole one.
    pub played: Option<(f32, String, String)>,
    /// Of the record, as a part of a turn.
    pub turn: f32,
    pub levels: Levels,
}

/// What some cards draw their own way. A bar only uses the texts.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Art {
    #[default]
    None,
    Weather(Box<Forecast>),
    /// The rows as rings.
    Rings,
    Day(Day),
    Month(Month),
    /// The history as a line, and the bars of the Wi-Fi, from 0 to 5. The first row is the test of
    /// the speed.
    Network(Option<u8>),
    /// The two buttons, each with what it does and what it did.
    Care([(&'static str, String); 2]),
    /// The load of each processor, from 0 to 1.
    Cores(Vec<f32>),
    /// The phase, from 0 to 1.
    Moon(f32),
    SunPath(SunPath),
    /// The blades as a part of a turn, and where the wind comes from, in degrees.
    Wind {
        turn: f32,
        from: f32,
    },
    Flip(Flip),
    /// From 0 to 1.
    Knob(f32),
    Scene(Box<Scene>),
    Globe(Globe),
}

#[derive(Clone, Debug, PartialEq)]
pub struct SunPath {
    /// How high the sun is, in degrees, from midnight to midnight.
    pub heights: Vec<f32>,
    /// The part of the day that is gone.
    pub now: f32,
    /// Under the line: the sunrise and the sunset.
    pub ends: [String; 2],
    /// The phase of the moon, when it is shown too.
    pub moon: Option<f32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Flip {
    /// The four digits, and those of a minute before.
    pub digits: [char; 4],
    pub before: [char; 4],
    /// How far the new ones have fallen. 1 at rest.
    pub part: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Scene {
    /// The degrees of each hour, with a name for some.
    pub hours: Vec<(f32, String)>,
    /// The hour that is shown.
    pub at: usize,
    pub code: u32,
    pub day: bool,
    /// "Maintenant", or the hour.
    pub when: String,
    pub feels: String,
    pub range: String,
}

/// Places are latitudes and longitudes.
#[derive(Clone, Debug, PartialEq)]
pub struct Globe {
    pub center: (f32, f32),
    /// Where the sun is overhead.
    pub sun: (f32, f32),
    pub cities: Vec<(f32, f32)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Month {
    pub day: Day,
    /// The first letter of each day of the week.
    pub letters: Vec<String>,
    /// The column of the first day, then how many days.
    pub first: usize,
    pub count: usize,
    pub today: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Forecast {
    pub code: u32,
    pub day: bool,
    /// Lowest and highest of today.
    pub range: String,
    /// The next hours, with a name for some.
    pub hours: Vec<(f32, String)>,
    /// The days after today: name, code, lowest and highest.
    pub days: Vec<(String, u32, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Day {
    pub weekday: String,
    pub number: String,
    pub month: String,
    /// When, and what.
    pub events: Vec<(String, String)>,
    /// The next ones, for a large card: the day, the time and the title.
    pub coming: Vec<[String; 3]>,
}

/// Pixels ready to be drawn, in the format of `Canvas`.
#[derive(Debug, PartialEq, Eq)]
pub struct Picture {
    pub w: u32,
    pub h: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Card {
    pub title: String,
    pub value: String,
    /// Small, after the value.
    pub unit: &'static str,
    pub detail: String,
    pub rows: Vec<Row>,
    /// Drawn as small bars, the last one on the right. `None` for a measure that failed.
    pub history: Vec<Option<u32>>,
    /// Drawn as a grid, darker where there is less, today at the end.
    pub days: Vec<u32>,
    /// For the big clock, drawn without a card.
    pub clock: Option<Box<clock::Face>>,
    /// From 0 to 1, drawn as a ring of this color around the value. 0 is the color of the card.
    pub ring: Option<(f32, u32)>,
    /// Where the data comes from, when its licence asks to say it.
    pub credit: &'static str,
    pub art: Art,
}

/// Height of a task.
const TASK: f32 = 24.0;

/// How many tasks fit in a widget of this height, above the line that adds one.
fn tasks_shown(h: f32) -> usize {
    (((h - 2.0 * TOP) / TASK) as usize).saturating_sub(1)
}

/// Room kept inside a widget, around its content.
const PAD: f32 = 18.0;
const TOP: f32 = 14.0;

/// The knob of the volume: its centre and its radius.
fn knob(w: f32, h: f32) -> ((f32, f32), f32) {
    match (w > 200.0, h > 150.0) {
        (_, true) => ((w / 2.0, 98.0), 66.0),
        (true, _) => ((60.0, h / 2.0), 38.0),
        _ => ((w / 2.0, h / 2.0 + 2.0), 40.0),
    }
}

/// The line of the 24 hours, which the pointer follows.
fn hours_line(w: f32, h: f32) -> Rect {
    let high = match (w > 200.0, h > 150.0) {
        (_, true) => 66.0,
        (true, _) => 28.0,
        _ => 18.0,
    };
    Rect {
        x: PAD,
        y: h - 21.0 - high,
        w: w - 2.0 * PAD,
        h: high,
    }
}

/// The buttons of the performance widget: memory, then files. A small one has the first alone, over
/// all of it.
fn care_buttons(w: f32, h: f32) -> Vec<Rect> {
    let rect = |x, y, w, h| Rect { x, y, w, h };
    match (w > 200.0, h > 150.0) {
        (_, true) => vec![
            rect(PAD, 118.0, w - 2.0 * PAD, 44.0),
            rect(PAD, 170.0, w - 2.0 * PAD, 44.0),
        ],
        (true, _) => vec![
            rect(108.0, 13.0, w - 122.0, 40.0),
            rect(108.0, 59.0, w - 122.0, 40.0),
        ],
        _ => vec![rect(0.0, 0.0, w, h)],
    }
}

/// Under the song: before, play, next.
fn song_buttons(w: f32, h: f32) -> [Rect; 3] {
    // Beside the record, or under it.
    let (left, y, side, gap) = if h > 150.0 {
        (PAD, h - 33.0, 26.0, 14.0)
    } else {
        (h + 4.0, h - 28.0, 20.0, 8.0)
    };
    let middle = (left + w - PAD) / 2.0;
    [-1.0, 0.0, 1.0].map(|i| Rect {
        x: middle - side / 2.0 + i * (side + gap),
        y,
        w: side,
        h: side,
    })
}

/// The buttons of the calculator, in its larger size.
const KEYS: [[&str; 4]; 5] = [
    ["C", "(", ")", "⌫"],
    ["7", "8", "9", "÷"],
    ["4", "5", "6", "×"],
    ["1", "2", "3", "−"],
    ["0", ",", "=", "+"],
];
/// Under this height, the calculator is used with the keyboard.
const KEYS_FROM: f32 = 200.0;

/// Each button and its place in a calculator of `w` by `h`.
fn keys(w: f32, h: f32) -> impl Iterator<Item = (&'static str, Rect)> {
    let top = 72.0;
    let (gap, columns, rows) = (6.0, KEYS[0].len() as f32, KEYS.len() as f32);
    let (kw, kh) = (
        (w - 2.0 * PAD + gap) / columns,
        (h - top - TOP + gap) / rows,
    );
    KEYS.iter().enumerate().flat_map(move |(j, row)| {
        row.iter().enumerate().map(move |(i, key)| {
            let place = Rect {
                x: PAD + i as f32 * kw,
                y: top + j as f32 * kh,
                w: kw - gap,
                h: kh - gap,
            };
            (*key, place)
        })
    })
}

/// One key of the calculator, clicked or typed.
fn press_key(expression: &mut String, key: &str, fr: bool) {
    match key {
        "C" => expression.clear(),
        "⌫" => {
            expression.pop();
        }
        "=" => {
            if let Some(value) = calc::evaluate(expression) {
                *expression = calc::show(value, fr);
            }
        }
        key if expression.len() + key.len() <= calc::MAX
            && key.chars().all(|c| "0123456789.,+-−*×/÷^%()√π".contains(c)) =>
        {
            *expression += key;
        }
        _ => {}
    }
}

/// A timer: `left` seconds, going down while `until` is set.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Timer {
    pub left: f64,
    pub until: Option<f64>,
}

impl Timer {
    pub fn left(&self, now: f64) -> f64 {
        self.until.map_or(self.left, |t| t - now).max(0.0)
    }

    /// A click: starts, pauses, goes on, and gets ready again once at the end.
    pub fn click(&mut self, now: f64, full: f64) {
        let left = self.left(now);
        *self = match self.until {
            _ if left == 0.0 => Timer {
                left: full,
                until: None,
            },
            Some(_) => Timer { left, until: None },
            None => Timer {
                left,
                until: Some(now + left),
            },
        };
    }

    /// True once, when the time is over.
    pub fn rings(&mut self, now: f64) -> bool {
        let over = self.until.is_some_and(|t| t <= now);
        if over {
            *self = Timer::default();
        }
        over
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn saved_widgets_come_back() {
        let all: Vec<Saved> = KINDS
            .iter()
            .map(|i| Saved {
                kind: i.kind,
                size: i.size,
                x: -1200.0,
                y: 30.0,
                locked: true,
                text: "é \"\n".into(),
                place: online::coordinates("48.85, 2.35"),
                chrome: true,
                tint: skin::Tint::Ember,
            })
            .collect();
        assert_eq!(read_all(write_all(&all).as_bytes()), Some(all));
    }

    #[test]
    fn a_damaged_file_does_no_harm() {
        assert_eq!(read_all(b""), None);
        assert_eq!(read_all(b"{}"), None);
        let one = r#"{"kind":"clock","size":0,"x":1e300,"y":2,"text":""}"#;
        let file = format!(
            r#"{{"widgets":[{one},{{"kind":"new"}},3,{}]}}"#,
            one.replace("\"size\":0", "\"size\":9")
        );
        let all = read_all(file.as_bytes()).unwrap();
        assert_eq!((all.len(), all[0].x), (1, 1e5));
        assert!(!all[0].chrome, "files of older versions");
        assert_eq!(all[0].tint, skin::Tint::Own);
        let many = format!(r#"{{"widgets":[{}{one}]}}"#, format!("{one},").repeat(500));
        assert_eq!(read_all(many.as_bytes()).unwrap().len(), MAX_WIDGETS);
    }

    #[test]
    fn a_timer_goes_through_its_states() {
        let mut t = Timer {
            left: 60.0,
            until: None,
        };
        t.click(1000.0, 60.0);
        assert_eq!((t.left(1010.0), t.rings(1010.0)), (50.0, false));
        t.click(1010.0, 60.0);
        assert_eq!((t.left(5000.0), t.rings(5000.0)), (50.0, false));
        t.click(5000.0, 60.0);
        assert!(t.rings(5050.0) && !t.rings(5051.0));
        assert_eq!(t.left(5051.0), 0.0);
        t.click(5051.0, 60.0);
        assert_eq!((t.left(9000.0), t.until), (60.0, None));
    }

    #[test]
    fn calculator_keys() {
        let mut e = String::new();
        for key in ["1", "2", "÷", "5", "a", "6", "⌫", "="] {
            press_key(&mut e, key, true);
        }
        assert_eq!(e, "2,4");
        press_key(&mut e, "+", true);
        press_key(&mut e, "=", true);
        assert_eq!(e, "2,4+");
        for _ in 0..500 {
            press_key(&mut e, "−", true);
        }
        assert!(e.len() <= calc::MAX);
        press_key(&mut e, "C", true);
        assert_eq!(e, "");
        let (w, h) = Size::Large.units();
        for (_, r) in keys(w, h) {
            assert!(r.w > 20.0 && r.h > 20.0 && r.x + r.w <= w && r.y + r.h <= h - TOP + 0.1);
        }
    }

    #[test]
    fn what_is_pressed_stays_inside() {
        for size in Size::ALL {
            let (w, h) = size.units();
            let mut all = care_buttons(w, h);
            all.push(hours_line(w, h));
            let ((x, y), radius) = knob(w, h);
            let side = 2.0 * radius;
            let (x, y) = (x - radius, y - radius);
            all.push(Rect {
                x,
                y,
                w: side,
                h: side,
            });
            if size != Size::Small {
                all.extend(song_buttons(w, h));
            }
            for r in all {
                assert!(r.x >= 0.0 && r.y >= 0.0, "{r:?}");
                assert!(r.x + r.w <= w && r.y + r.h <= h, "{r:?}");
            }
        }
    }

    #[test]
    fn kinds_have_their_own_id() {
        for (i, a) in KINDS.iter().enumerate() {
            assert!(!KINDS[..i].iter().any(|b| b.id == a.id || b.kind == a.kind));
        }
    }
}
