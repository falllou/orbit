//! The content of a widget: works out its `View`, and when to do it again.

use super::cards::{Done, Measures};
use super::care;
use super::feeds;
use super::gif::Gif;
use super::skin::{Skin, Tint};
use super::usage::Usage;
use super::worker::{Answer, Ask, Reply, Worker};
use super::*;
use crate::ambience;
use crate::band::speed;
use crate::export::size_text;
use crate::levels;
use crate::logic::Action;
use crate::look::Rgb;
use crate::media::Track;
use crate::perf::{Sampler, Wanted};
use crate::plans::{self, Plan};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::SYSTEMTIME;
use windows::Win32::Globalization::{ENUM_DATE_FORMATS_FLAGS, GetDateFormatEx};
use windows::Win32::System::SystemInformation::GetSystemTime;
use windows::Win32::System::Time::SystemTimeToTzSpecificLocalTime;
use windows::core::{HSTRING, PCWSTR};

/// What widgets need from outside.
pub struct Env {
    pub fr: bool,
    /// Seconds from 1970, UTC.
    pub now: f64,
    /// Seconds to add for the time of this PC.
    pub offset: f64,
    pub track: Option<Track>,
    pub usage: Usage,
    /// Pictures stand still: the user wants no animation, or nobody sees them.
    pub still: bool,
    /// The sound of the PC, while a widget that shows it is seen and music plays.
    pub levels: Option<Levels>,
    pub worker: Worker,
}

impl Env {
    pub fn local(&self) -> f64 {
        self.now + self.offset
    }

    pub fn refresh_time(&mut self) {
        let seconds = |t: &SYSTEMTIME| {
            let day = time::day_number(t.wYear.into(), t.wMonth.into(), t.wDay.into());
            let ms = t.wMilliseconds as f64 / 1000.0;
            let hm = t.wHour as f64 * 3600.0 + t.wMinute as f64 * 60.0;
            day as f64 * time::DAY + hm + t.wSecond as f64 + ms
        };
        let mut local = SYSTEMTIME::default();
        unsafe {
            let utc = GetSystemTime();
            self.now = seconds(&utc);
            if SystemTimeToTzSpecificLocalTime(None, &utc, &mut local).is_ok() {
                self.offset = (seconds(&local) - self.now).round();
            }
        }
    }

    /// A date in words, `format` being one of `GetDateFormatEx`.
    pub(super) fn date(&self, local: f64, format: &str) -> String {
        date_words(self.fr, local, format)
    }
}

pub fn date_words(fr: bool, local: f64, format: &str) -> String {
    let (year, month, day) = time::date((local / time::DAY).floor() as i64);
    let date = SYSTEMTIME {
        wYear: year as u16,
        wMonth: month as u16,
        wDay: day as u16,
        ..Default::default()
    };
    let mut text = [0; 80];
    let locale = HSTRING::from(t(fr, "fr-FR", "en-US"));
    let format = HSTRING::from(format);
    let none = ENUM_DATE_FORMATS_FLAGS(0);
    let n = unsafe {
        GetDateFormatEx(
            &locale,
            none,
            Some(&date),
            &format,
            Some(&mut text),
            PCWSTR::null(),
        )
    };
    String::from_utf16_lossy(&text[..(n - 1).max(0) as usize])
}

/// What a click on a widget asks for.
pub enum Click {
    Nothing,
    /// Something to keep changed.
    Changed,
    /// Type `text` in `at`, in units of `Canvas` from the corner of the widget.
    Edit {
        field: Field,
        at: Rect,
        text: String,
    },
    /// Choose a folder, to give to `Widget::typed`.
    Folder,
    /// Choose a GIF, to give to `Widget::typed`.
    File,
    /// Ask this to the worker, once the user agreed to the text.
    Confirm(String, Ask),
    /// Open the page of where the data comes from.
    Page(&'static str),
}

/// The part of the saved text that is being typed.
#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    All,
    /// A new task when there is no number.
    Task(Option<usize>),
}

pub struct Widget {
    pub saved: Saved,
    pub view: View,
    timer: Timer,
    /// Cities of the world clock with their zone.
    zones: Vec<(String, Option<String>)>,
    /// First task shown.
    first: usize,
    /// What is left of the movement of the wheel.
    wheel: i32,
    /// Last one received, kept while the next ones fail.
    pub(super) answer: Option<Answer>,
    /// The last replies of a ping, the newest at the end.
    pings: Vec<Option<u32>>,
    /// The number of the question in flight.
    pub pending: Option<u64>,
    pub(super) failed: bool,
    /// When to ask again, and how long to wait after that.
    due: Instant,
    every: Duration,
    /// Which photo of the folder is shown.
    photo: usize,
    /// The last sight of the processors, and their load since the one before.
    load: Option<((u64, u64), f32)>,
    gif: Option<Arc<Mutex<Gif>>>,
    /// The counters of Windows this kind needs. Opened when first seen.
    pub(super) sampler: Option<Sampler>,
    /// Only for the pictures of the probe.
    pub(super) made_up: Option<Measures>,
    /// The library of NVIDIA, once it was looked for.
    pub(super) nvidia: Option<Option<care::Nvidia>>,
    pub(super) done: Done,
    /// Seconds of the stopwatch before it last started, and when it did.
    pub(super) counted: f64,
    pub(super) begun: Option<f64>,
    /// The hour shown, from now.
    pub(super) hour: usize,
    /// When now comes back.
    pub(super) glance_end: Instant,
    /// While something is turned: the pointer, and the volume it stands for.
    pub(super) held: Option<((f32, f32), f32)>,
    /// What stands out in the cover.
    tone: Option<Rgb>,
    /// In a bar, where a picture is small.
    pub bar: bool,
}

/// As many as there is room for small bars: five minutes.
pub const PINGS: usize = 30;

/// Where the prices come from, and the key to have them.
const STOCKS: &str = "Alpha Vantage";
/// In the words its terms ask for.
const COINS: &str = "Powered by CoinGecko";

/// For content that only changes with the user.
pub(super) const NEVER: Duration = Duration::from_secs(86_400);

impl Widget {
    pub fn new(saved: Saved) -> Widget {
        let mut widget = Widget {
            saved,
            view: View::Card(Card::default()),
            timer: Timer::default(),
            zones: Vec::new(),
            first: 0,
            wheel: 0,
            answer: None,
            pings: Vec::new(),
            pending: None,
            failed: false,
            due: Instant::now(),
            every: NEVER,
            // Another photo at each start.
            photo: std::time::UNIX_EPOCH
                .elapsed()
                .map_or(0, |t| t.as_secs() as usize),
            load: None,
            gif: None,
            sampler: None,
            made_up: None,
            nvidia: None,
            done: Done::default(),
            counted: 0.0,
            begun: None,
            hour: 0,
            glance_end: Instant::now(),
            held: None,
            tone: None,
            bar: false,
        };
        widget.read_text();
        widget
    }

    /// The colours of its card, for what it shows now.
    pub fn skin(&self) -> Skin {
        match (self.saved.tint, &self.view, self.tone) {
            (
                Tint::Own,
                View::Card(Card {
                    art: Art::Weather(now),
                    ..
                }),
                _,
            ) => Skin::sky(now.code, now.day),
            (
                Tint::Own,
                View::Card(Card {
                    art: Art::Scene(now),
                    ..
                }),
                _,
            ) => Skin::sky(now.code, now.day),
            (Tint::Own, _, Some(tone)) => Skin::around(tone),
            // What shows a sky or a cover keeps its colours.
            (tint, ..) => ambience::current()
                .map_or(tint, |a| a.tint)
                .skin(self.saved.kind),
        }
    }

    /// Shows the sound while music plays.
    pub fn hears(&self) -> bool {
        self.record() || self.saved.kind == Kind::Spectrum
    }

    /// The cover as a record. A small one shows the picture alone.
    fn record(&self) -> bool {
        self.saved.kind == Kind::Cover && self.saved.size != Size::Small && !self.bar
    }

    /// Follows a change of the saved text.
    fn read_text(&mut self) {
        self.ask_again(true);
        match self.saved.kind {
            Kind::Timer => {
                self.timer = Timer {
                    left: self.full(),
                    until: None,
                }
            }
            Kind::World => {
                let cities = typed::cities(&self.saved.text).into_iter();
                self.zones = cities.map(|c| (c.clone(), zone::find(&c))).collect();
            }
            Kind::Stopwatch => (self.counted, self.begun) = (0.0, None),
            Kind::Gif => self.gif = None,
            _ => {}
        }
    }

    /// Drops the question in flight, and what is known when it is about something else.
    fn ask_again(&mut self, forget: bool) {
        self.pending = None;
        self.due = Instant::now();
        if forget {
            self.answer = None;
            self.pings.clear();
            self.tone = None;
            self.failed = false;
        }
    }

    /// What this widget needs from the worker, and how often.
    fn question(&self, env: &Env) -> Option<(Ask, Duration)> {
        let minutes = |n: u64| Duration::from_secs(60 * n);
        Some(match self.saved.kind {
            Kind::Disk => (Ask::Disks { fr: env.fr }, minutes(5)),
            Kind::Batteries => (Ask::Bluetooth, minutes(15)),
            Kind::Photos => {
                let folder = self.saved.text.clone().into();
                let nth = self.photo;
                (Ask::Photo { folder, nth }, minutes(10))
            }
            Kind::Cover => {
                let cover = env.track.as_ref().map(|t| t.cover.clone());
                (Ask::Cover(cover.filter(|c| !c.is_empty())?), NEVER)
            }
            Kind::Cube => (Ask::Faces(self.saved.text.clone().into()), minutes(24 * 60)),
            Kind::Heat => (Ask::Heat, minutes(1)),
            Kind::Crypto => {
                let (coins, money) = feeds::coins(&self.saved.text, env.fr)?;
                (Ask::Coins(coins, money), minutes(30))
            }
            Kind::Weather | Kind::Scene | Kind::Wind | Kind::SunPath | Kind::Air | Kind::Sky => {
                match self.place() {
                    None => {
                        let city = self.saved.text.clone();
                        (Ask::Place { city, fr: env.fr }, NEVER)
                    }
                    Some(place) if matches!(self.saved.kind, Kind::Weather | Kind::Scene) => {
                        (Ask::Weather(place), minutes(30))
                    }
                    Some(place) if self.saved.kind == Kind::Wind => (Ask::Wind(place), minutes(30)),
                    Some(place) if self.saved.kind == Kind::Air => (Ask::Air(place), minutes(60)),
                    Some(_) => return None,
                }
            }
            Kind::Currency => {
                let (_, from, to) = online::currencies(&self.saved.text)?;
                // The rates change once a day.
                (Ask::Rate { from, to }, minutes(6 * 60))
            }
            Kind::Ping => {
                let host = online::host(&self.saved.text).to_string();
                // An empty name would be this PC.
                (!host.is_empty()).then_some((Ask::Ping(host), Duration::from_secs(10)))?
            }
            Kind::Site => (Ask::Site(online::site_url(&self.saved.text)?), minutes(5)),
            // Windows tells late the changes of a file that stays open.
            Kind::ClaudePlan | Kind::CodexPlan => {
                let ring = plans::look(&self.saved.text) > 0;
                let ask = Ask::Plan(self.plan()?, ring, env.now, env.offset);
                (ask, minutes(10))
            }
            Kind::GitHub => (
                Ask::GitHub(feeds::github_user(&self.saved.text)?),
                minutes(60),
            ),
            Kind::Followers => (
                Ask::Followers(feeds::account(&self.saved.text)?),
                minutes(60),
            ),
            // The prices of a free key change once a day.
            Kind::Stocks => {
                let symbols = feeds::stocks(&self.saved.text);
                (!symbols.is_empty()).then_some((Ask::Stocks(symbols), minutes(8 * 60)))?
            }
            // Its first picture shows all the same.
            Kind::Gif if env.still && matches!(self.answer, Some(Answer::Frame(..))) => {
                return None;
            }
            Kind::Gif => (Ask::Frame(self.gif.clone()?), NEVER),
            Kind::Network => (Ask::Network, minutes(1)),
            Kind::Bin => (Ask::Bin, minutes(5)),
            _ => return None,
        })
    }

    /// The plan it shows. Its files are only worth reading while someone sees it.
    pub fn plan(&self) -> Option<Plan> {
        match self.saved.kind {
            Kind::ClaudePlan => Some(Plan::Claude),
            Kind::CodexPlan => Some(Plan::Codex),
            _ => None,
        }
    }

    /// True once when its agent wrote something: it is then to be refreshed.
    pub fn stirred(&mut self) -> bool {
        const PAUSE: Duration = Duration::from_secs(30);
        // The limits of Claude come just after the rest.
        const SETTLE: Duration = Duration::from_secs(3);
        let Some(Answer::Plan(_, Some(watch))) = &self.answer else {
            return false;
        };
        if !watch.changed() {
            return false;
        }
        // `due` is `every` after the last answer.
        let pause = self.due.checked_sub(self.every).map(|last| last + PAUSE);
        let soon = Instant::now() + SETTLE;
        self.due = pause.map_or(soon, |p| p.max(soon));
        true
    }

    pub(super) fn place(&self) -> Option<online::Place> {
        let known = self.saved.place.clone();
        known.or_else(|| online::coordinates(&self.saved.text))
    }

    /// Asks when it is time, and says when the next one is.
    fn fetch(&mut self, env: &Env) -> Duration {
        if self.pending.is_some() {
            // The answer wakes the thread.
            return NEVER;
        }
        if self.saved.kind == Kind::Gif && self.gif.is_none() {
            let gif = Gif::new(&self.saved.text, self.bar);
            self.gif = Some(Arc::new(Mutex::new(gif)));
        }
        let left = self.due.saturating_duration_since(Instant::now());
        if left.is_zero()
            && let Some((ask, every)) = self.question(env)
        {
            self.every = every;
            self.pending = Some(env.worker.ask(ask));
            if self.saved.kind == Kind::Photos {
                self.photo = self.photo.wrapping_add(1);
            }
        }
        if left.is_zero() { NEVER } else { left }
    }

    /// True when there is something new to keep.
    pub fn reply(&mut self, reply: Reply) -> bool {
        self.pending = None;
        if reply.as_ref().is_ok_and(|a| self.work_done(a)) {
            return false;
        }
        self.failed = reply.is_err();
        // A new forecast starts from now.
        self.hour = 0;
        let wait = match reply {
            Ok(Answer::Place(place)) => {
                self.saved.place = Some(place);
                self.ask_again(true);
                return true;
            }
            Ok(answer) => {
                if let Answer::Ping(ms) = &answer {
                    self.remember(*ms);
                }
                if let Answer::Picture(picture) = &answer
                    && self.saved.kind == Kind::Cover
                {
                    self.tone = crate::music::main_color(&picture.pixels);
                }
                // A GIF says how long each picture stays.
                let every = match &answer {
                    Answer::Frame(_, stay) => *stay,
                    _ => self.every,
                };
                self.answer = Some(answer);
                every
            }
            Err(wait) => wait,
        };
        self.due = Instant::now() + wait;
        false
    }

    /// The island plays something else.
    pub fn track_changed(&mut self, new_cover: bool) {
        if new_cover && self.saved.kind == Kind::Cover {
            self.ask_again(true);
        }
    }

    /// Whole duration of the timer.
    fn full(&self) -> f64 {
        typed::duration(&self.saved.text).unwrap_or(300.0)
    }

    /// Seconds before the timer rings, which it does even when nobody sees it.
    pub fn alarm(&self, env: &Env) -> Option<Duration> {
        self.timer.until?;
        Some(Duration::from_secs_f64(self.timer.left(env.now) + 0.01))
    }

    /// True once, when the time is over.
    pub fn rings(&mut self, env: &Env) -> bool {
        self.timer.rings(env.now)
    }

    /// Updates `view`, and says when it may change by itself. Not to be called while nobody sees
    /// the widget.
    pub fn refresh(&mut self, env: &Env) -> Duration {
        let fr = env.fr;
        let local = env.local();
        // A hair after the change, for a wake up is never exact.
        let minute = Duration::from_secs_f64(60.02 - local.rem_euclid(60.0));
        let info = self.saved.kind.info();
        let title = || info.name(fr).to_string();
        if self.saved.text.trim().is_empty() && !info.ask(fr).is_empty() && !self.has_default() {
            self.view = View::Card(Card {
                title: title(),
                detail: info.ask(fr).into(),
                credit: if self.saved.kind == Kind::Stocks {
                    STOCKS
                } else {
                    ""
                },
                ..Default::default()
            });
            return NEVER;
        }
        let (view, next) = match self.saved.kind {
            Kind::Clock => {
                let date = |format| env.date(local, format);
                let card = Card {
                    value: time::clock(local),
                    detail: date(t(fr, "dddd d MMMM", "dddd, MMMM d")),
                    clock: Some(Box::new(clock::Face {
                        look: clock::Look::read(&self.saved.text),
                        time: time::clock(local),
                        weekday: date("dddd").to_uppercase(),
                        date: date(t(fr, "d MMMM", "MMMM d")).to_uppercase(),
                        day: date("d"),
                        month: date("MMMM").to_uppercase(),
                    })),
                    ..Default::default()
                };
                (View::Card(card), minute)
            }
            Kind::Dial => {
                let (h, m) = time::hm(local);
                let ticks = self.moves(env);
                let view = View::Dial {
                    hour: (h % 12) as f32 / 12.0 + m as f32 / 720.0,
                    minute: m as f32 / 60.0,
                    second: ticks.then(|| (local.rem_euclid(60.0).floor() / 60.0) as f32),
                    day: capital(&env.date(local, "dddd")),
                    date: env.date(local, t(fr, "d MMMM", "MMMM d")),
                };
                let second = Duration::from_secs_f64(1.01 - local.rem_euclid(1.0));
                (view, if ticks { second } else { minute })
            }
            Kind::World => (View::Card(self.world(env)), minute),
            Kind::Timer => {
                let left = self.timer.left(env.now);
                let detail = match self.timer.until {
                    Some(_) => t(fr, "Clique : pause", "Click to pause"),
                    None if left == 0.0 => t(fr, "Terminé", "Time is up"),
                    None => t(fr, "Clique pour lancer", "Click to start"),
                };
                let card = Card {
                    title: title(),
                    value: typed::show_duration(left),
                    detail: detail.into(),
                    // What is left of it.
                    ring: (!self.bar).then_some(((left / self.full()) as f32, 0)),
                    ..Default::default()
                };
                let second = Duration::from_secs_f64(left.fract() + 0.01);
                (
                    View::Card(card),
                    if self.timer.until.is_some() {
                        second
                    } else {
                        NEVER
                    },
                )
            }
            Kind::Countdown => {
                let today = (local / time::DAY).floor() as i64;
                let card = match typed::target(&self.saved.text, today, fr) {
                    Some((day, name)) => Card {
                        title: if name.is_empty() { title() } else { name },
                        value: match day - today {
                            0 => t(fr, "Aujourd'hui", "Today").into(),
                            n if n < 0 => format!("{}{}", t(fr, "J+", "D+"), -n),
                            n => format!("{}{n}", t(fr, "J-", "D-")),
                        },
                        detail: env.date(
                            day as f64 * time::DAY,
                            match self.saved.size {
                                // The whole words would be cut.
                                Size::Small => t(fr, "d MMM yyyy", "MMM d, yyyy"),
                                _ => t(fr, "dddd d MMMM yyyy", "dddd, MMMM d, yyyy"),
                            },
                        ),
                        ..Default::default()
                    },
                    None => Card {
                        title: title(),
                        detail: info.ask(fr).into(),
                        ..Default::default()
                    },
                };
                let midnight = time::DAY - local.rem_euclid(time::DAY) + 0.05;
                (View::Card(card), Duration::from_secs_f64(midnight))
            }
            Kind::Progress => (View::Card(progress(env)), minute),
            Kind::Calculator => {
                let result = calc::evaluate(&self.saved.text);
                let view = View::Calculator {
                    expression: self.saved.text.clone(),
                    result: result.map_or(String::new(), |v| calc::show(v, fr)),
                };
                (view, NEVER)
            }
            Kind::Tasks => {
                let tasks = typed::tasks(&self.saved.text);
                let shown = tasks_shown(self.saved.units().1);
                self.first = self.first.min(tasks.len().saturating_sub(shown));
                let view = View::Tasks {
                    tasks,
                    first: self.first,
                    add: match self.saved.size {
                        Size::Small => t(fr, "+ Ajouter", "+ Add"),
                        _ => t(fr, "+ Ajouter une tâche", "+ Add a task"),
                    },
                };
                (view, NEVER)
            }
            Kind::Agenda => (View::Card(agenda(env, self.saved.size)), minute),
            Kind::Note | Kind::Text => {
                let view = View::Text {
                    text: self.saved.text.clone(),
                    big: self.saved.kind == Kind::Text,
                    chrome: self.saved.kind == Kind::Text && self.saved.chrome,
                };
                (view, NEVER)
            }
            Kind::Photos => match (&self.answer, self.failed) {
                (Some(Answer::Picture(picture)), _) => {
                    let view = View::Picture {
                        picture: picture.clone(),
                        title: String::new(),
                        detail: String::new(),
                    };
                    (view, NEVER)
                }
                (None, false) => (self.say("…"), NEVER),
                (None, true) => (
                    self.say(t(fr, "Dossier illisible", "Unreadable folder")),
                    NEVER,
                ),
                _ => (self.say(t(fr, "Aucune photo ici", "No photo here")), NEVER),
            },
            Kind::Gif => match (&self.answer, self.failed) {
                (Some(Answer::Frame(picture, _)), _) => {
                    let view = View::Picture {
                        picture: picture.clone(),
                        title: String::new(),
                        detail: String::new(),
                    };
                    (view, NEVER)
                }
                (_, true) => (
                    self.say(t(fr, "Image illisible", "Unreadable picture")),
                    NEVER,
                ),
                _ => (self.say("…"), NEVER),
            },
            Kind::Cover if self.record() && env.track.is_some() => self.song(env),
            Kind::Cover => match (&env.track, &self.answer) {
                (Some(track), Some(Answer::Picture(picture))) => {
                    let view = View::Picture {
                        picture: picture.clone(),
                        title: track.title.clone(),
                        detail: track.artist.clone(),
                    };
                    (view, NEVER)
                }
                (Some(track), _) => {
                    let card = Card {
                        title: track.artist.clone(),
                        detail: track.title.clone(),
                        ..Default::default()
                    };
                    (View::Card(card), NEVER)
                }
                _ => (
                    self.say(t(fr, "Aucune lecture", "Nothing is playing")),
                    NEVER,
                ),
            },
            Kind::Batteries => {
                let mut rows: Vec<Row> = pc::battery(fr).into_iter().collect();
                if let Some(Answer::Rows(others)) = &self.answer {
                    rows.extend(others.iter().cloned());
                }
                let none = t(fr, "Aucune batterie trouvée", "No battery found");
                let card = Card {
                    title: title(),
                    detail: if rows.is_empty() { none } else { "" }.into(),
                    rows,
                    art: Art::Rings,
                    ..Default::default()
                };
                (View::Card(card), NEVER)
            }
            Kind::Disk => match &self.answer {
                Some(Answer::Rows(rows)) => {
                    let card = Card {
                        title: title(),
                        rows: rows.clone(),
                        ..Default::default()
                    };
                    (View::Card(card), NEVER)
                }
                _ => (self.say("…"), NEVER),
            },
            Kind::Pc => {
                let now = pc::processors();
                if let Some(now) = now {
                    let load = self.load.map_or(0.0, |(before, _)| load(before, now));
                    self.load = Some((now, load));
                }
                let row = |label: &str, part: f32| {
                    let percent = (part * 100.0).round();
                    Row {
                        label: label.into(),
                        value: format!("{percent} %"),
                        gauge: Some(percent / 100.0),
                    }
                };
                let card = Card {
                    title: title(),
                    rows: vec![
                        row(t(fr, "Processeur", "CPU"), self.load.map_or(0.0, |l| l.1)),
                        row(t(fr, "Mémoire", "Memory"), pc::memory()),
                    ],
                    art: Art::Rings,
                    ..Default::default()
                };
                // Windows does not tell when the load changes: it is read only while seen.
                (View::Card(card), Duration::from_secs(3))
            }
            Kind::Month => {
                let midnight = time::DAY - local.rem_euclid(time::DAY) + 0.05;
                let card = month(env, self.saved.size);
                (View::Card(card), Duration::from_secs_f64(midnight))
            }
            Kind::Network => (View::Card(self.rates(env)), Duration::from_secs(3)),
            Kind::Volume => {
                let state = levels::SHARED.get();
                let state = state.map(|l| l.state.lock().unwrap_or_else(|e| e.into_inner()));
                let volume = state.as_ref().and_then(|s| s.volume);
                let output = state.as_ref().and_then(|s| s.output.clone());
                match volume {
                    // The island tells when it changes.
                    Some(v) => (View::Card(self.volume(env, v, output)), NEVER),
                    // Not read yet, or no speaker for now.
                    None => (
                        self.say(t(fr, "Aucune sortie audio", "No sound output")),
                        Duration::from_secs(5),
                    ),
                }
            }
            Kind::Spectrum => {
                let next = env.levels.map_or(NEVER, |_| crate::sound::PACE * 2);
                (View::Spectrum(env.levels.unwrap_or_default()), next)
            }
            Kind::Bin => match &self.answer {
                Some(Answer::Bin(bytes, count)) => {
                    let things = match (count, fr) {
                        (0, _) => t(fr, "Vide", "Empty").into(),
                        (1, true) => "1 élément".into(),
                        (1, false) => "1 item".into(),
                        (n, true) => format!("{n} éléments"),
                        (n, false) => format!("{n} items"),
                    };
                    let card = Card {
                        title: title(),
                        value: size_text(*bytes, fr),
                        detail: things,
                        ..Default::default()
                    };
                    (View::Card(card), NEVER)
                }
                _ => (self.say("…"), NEVER),
            },
            Kind::ScreenTime | Kind::GameTime => (View::Card(self.spent(env)), minute),
            // The hours of the sun change once a day; the rest changes with an answer.
            Kind::Sky => (View::Card(self.sky(env)), Duration::from_secs(1800)),
            Kind::ClaudePlan | Kind::CodexPlan => match (&self.answer, self.plan()) {
                (Some(Answer::Plan(figures, _)), Some(plan)) => {
                    let look = (self.saved.size, self.saved.text.as_str());
                    let times = (env.now, env.offset);
                    let day = |local| env.date(local, "ddd");
                    let card = plans::card(plan, figures, look, times, fr, day);
                    (View::Card(card), minute)
                }
                _ => (self.say("…"), NEVER),
            },
            Kind::Weather
            | Kind::Air
            | Kind::Currency
            | Kind::Ping
            | Kind::Site
            | Kind::GitHub
            | Kind::Followers
            | Kind::Stocks => (View::Card(self.online(env)), NEVER),
            Kind::Performance
            | Kind::Heat
            | Kind::Cores
            | Kind::Gpu
            | Kind::Memory
            | Kind::Crypto
            | Kind::Scene
            | Kind::Moon
            | Kind::SunPath
            | Kind::Wind
            | Kind::Flip
            | Kind::Stopwatch
            | Kind::Cube => self.newer(env),
        };
        self.view = view;
        next.min(self.fetch(env))
    }

    /// The record turns, and the sound moves, only while music plays and someone may see it.
    fn song(&self, env: &Env) -> (View, Duration) {
        let Some(track) = &env.track else {
            return (self.say(""), NEVER);
        };
        let position = track.position();
        let whole = track.duration;
        let show = |seconds: f64| typed::show_duration(seconds.floor());
        let played = (whole > 0.0).then(|| {
            let part = (position / whole).clamp(0.0, 1.0) as f32;
            (part, show(position), show(whole))
        });
        let moves = track.playing && env.levels.is_some();
        let view = View::Music(Music {
            picture: match &self.answer {
                Some(Answer::Picture(picture)) => Some(picture.clone()),
                _ => None,
            },
            title: track.title.clone(),
            artist: track.artist.clone(),
            playing: track.playing,
            played,
            turn: if moves {
                (position * TURNS).fract() as f32
            } else {
                0.0
            },
            levels: env.levels.unwrap_or_default(),
        });
        let next = match (moves, track.playing && whole > 0.0) {
            // Half as often as the sound is measured: enough to look alive.
            (true, _) => crate::sound::PACE * 2,
            (_, true) => Duration::from_secs_f64(1.01 - position.rem_euclid(1.0)),
            _ => NEVER,
        };
        (view, next)
    }

    /// Windows does not tell when they change: they are read only while seen.
    fn rates(&mut self, env: &Env) -> Card {
        let network = Wanted {
            network: true,
            ..Default::default()
        };
        if self.sampler.is_none() {
            self.sampler = Sampler::new(network).ok();
        }
        let load = self.sampler.as_mut().map(Sampler::read);
        let (down, up) = load.map_or((None, None), |l| (l.down, l.up));
        if let Some(down) = down {
            self.remember(Some((down / 1e3) as u32));
        }
        let (name, bars) = match &self.answer {
            Some(Answer::Network(name, bars)) => (name.clone(), *bars),
            _ => (self.saved.kind.info().name(env.fr).into(), None),
        };
        Card {
            title: match name.is_empty() {
                true => t(env.fr, "Hors ligne", "Offline").into(),
                false => name,
            },
            value: format!("↓ {}", speed(down.unwrap_or(0.0), env.fr)),
            detail: format!("↑ {}", speed(up.unwrap_or(0.0), env.fr)),
            history: self.pings.clone(),
            rows: vec![self.test_line(env.fr)],
            art: Art::Network(bars),
            ..Default::default()
        }
    }

    fn remember(&mut self, measure: Option<u32>) {
        if self.pings.len() == PINGS {
            self.pings.remove(0);
        }
        self.pings.push(measure);
    }

    fn volume(&self, env: &Env, now: levels::Volume, output: Option<String>) -> Card {
        let part = if now.muted {
            0.0
        } else {
            now.percent as f32 / 100.0
        };
        Card {
            title: self.saved.kind.info().name(env.fr).into(),
            value: match now.muted {
                true => t(env.fr, "Coupé", "Muted").into(),
                false => format!("{} %", now.percent),
            },
            detail: output.unwrap_or_default(),
            art: Art::Knob(part),
            ..Default::default()
        }
    }

    pub(super) fn say(&self, words: &str) -> View {
        View::Card(Card {
            detail: words.into(),
            ..Default::default()
        })
    }

    /// What a server said, kept while it does not answer any more.
    pub(super) fn online(&self, env: &Env) -> Card {
        let fr = env.fr;
        let kind = self.saved.kind;
        let place = self.place();
        let mut card = Card {
            title: match (&place, kind) {
                (_, Kind::Ping | Kind::Site) => online::host(&self.saved.text).into(),
                (Some(place), Kind::Weather | Kind::Air | Kind::Scene | Kind::Wind) => {
                    place.name.clone()
                }
                _ => kind.info().name(fr).into(),
            },
            ..Default::default()
        };
        if kind == Kind::Ping {
            card.history = self.pings.clone();
        }
        match &self.answer {
            Some(Answer::Weather(weather)) => {
                let (picture, words) = online::sky_of(weather.code, weather.day, fr);
                card.value = format!("{:.0}°", whole(weather.degrees));
                card.detail = format!("{picture} {words}");
                let today = (self.there(env) / time::DAY).floor() as i64;
                let coming = weather.days.iter().filter(|d| d.0 >= today);
                let row = |&(day, code, high, low): &(i64, u32, f64, f64)| Row {
                    label: format!(
                        "{} {}",
                        online::sky_of(code, true, fr).0,
                        env.date(day as f64 * time::DAY, "ddd d")
                    ),
                    value: format!("{:.0}° {:.0}°", whole(low), whole(high)),
                    gauge: None,
                };
                card.rows = coming.map(row).collect();
                card.credit = "Open-Meteo.com";
                card.art = Art::Weather(Box::new(self.forecast(env, weather)));
            }
            Some(Answer::Air(air)) => {
                card.value = format!("{:.0}", whole(air.index));
                card.detail = online::air_name(air.index, fr).into();
                let row = |(name, amount): &(&str, f64)| Row {
                    label: (*name).into(),
                    value: format!("{:.0} µg/m³", whole(*amount)),
                    gauge: None,
                };
                card.rows = air.parts.iter().map(row).collect();
                card.credit = "Open-Meteo.com, CAMS ENSEMBLE";
            }
            Some(Answer::Rate(rate, date)) => {
                if let Some((amount, from, to)) = online::currencies(&self.saved.text) {
                    card.title = format!("{from} → {to}");
                    card.value = calc::show(online::cents(amount * rate), fr);
                    let amount = calc::show(amount, fr);
                    // A small one would cut the date.
                    card.detail = match self.saved.size {
                        Size::Small => format!("{amount} {from}"),
                        _ => format!("{amount} {from}, {date}"),
                    };
                    card.credit = "Frankfurter";
                }
            }
            Some(Answer::Ping(Some(ms))) => {
                card.value = ms.to_string();
                card.unit = "ms";
                let (jitter, lost) = online::steadiness(&self.pings);
                let words = t(fr, "de perte", "lost");
                card.detail = format!("±{jitter} · {lost} % {words}");
            }
            Some(Answer::Site(Some((status, ms)))) => {
                card.value = if *status < 400 { "OK" } else { "✕" }.into();
                let words = t(fr, "Réponse", "Status");
                card.detail = format!("{words} {status}, {ms} ms");
            }
            Some(Answer::Ping(None) | Answer::Site(None)) => {
                card.value = "✕".into();
                card.detail = t(fr, "Pas de réponse", "No reply").into();
            }
            Some(Answer::GitHub(times, more)) => {
                let today = (env.local() / time::DAY).floor() as i64;
                card.days = feeds::by_day(times, today, env.offset);
                let total: u32 = card.days.iter().sum();
                card.title = feeds::github_user(&self.saved.text).unwrap_or_default();
                card.value = format!("{total}{}", if *more { "+" } else { "" });
                card.detail = t(fr, "actions en 30 jours", "actions in 30 days").into();
                card.credit = "GitHub";
            }
            Some(Answer::Followers(count)) => {
                if let Some(account) = feeds::account(&self.saved.text) {
                    card.title = account.name().into();
                    card.value = feeds::thousands(*count, fr);
                    card.detail = t(fr, "abonnés", "followers").into();
                    card.credit = account.source().0;
                }
            }
            Some(Answer::Stocks(quotes)) => {
                let crypto = kind == Kind::Crypto;
                card.credit = if crypto { COINS } else { STOCKS };
                let small = self.saved.size == Size::Small && !self.bar;
                let show = |q: &feeds::Quote| {
                    let change = feeds::change(q.change, fr);
                    (feeds::price(q.price, fr), change)
                };
                match &quotes[..] {
                    [] => card.detail = kind.info().ask(fr).into(),
                    [(symbol, None)] => {
                        card.title = symbol.clone();
                        card.value = "?".into();
                        card.detail = match crypto {
                            true => t(fr, "Monnaie inconnue", "Unknown coin"),
                            false => t(fr, "Action ou clé inconnue", "Unknown stock or key"),
                        }
                        .into();
                    }
                    [(symbol, Some(quote))] => {
                        let (price, change) = show(quote);
                        card.title = symbol.clone();
                        card.value = price;
                        card.detail = format!("{change}, {}", quote.day);
                    }
                    _ => {
                        let row = |(symbol, quote): &(String, Option<feeds::Quote>)| Row {
                            label: symbol.clone(),
                            value: quote.as_ref().map_or("?".into(), |q| {
                                let (price, change) = show(q);
                                if small {
                                    price
                                } else {
                                    format!("{price}  {change}")
                                }
                            }),
                            gauge: None,
                        };
                        card.rows = quotes.iter().map(row).collect();
                        // The day of the prices, which are not live.
                        let day = quotes.iter().filter_map(|q| Some(&q.1.as_ref()?.day)).max();
                        card.detail = day.cloned().unwrap_or_default();
                        if crypto && small {
                            // Room for the three of them.
                            card.title = std::mem::take(&mut card.detail);
                        }
                    }
                }
            }
            Some(Answer::Unknown) => {
                card.value = "?".into();
                card.detail = match kind {
                    Kind::Currency => t(fr, "Devise inconnue", "Unknown currency"),
                    Kind::GitHub | Kind::Followers => t(fr, "Compte inconnu", "Unknown account"),
                    Kind::Stocks => t(fr, "Clé refusée", "Key refused"),
                    _ => t(fr, "Ville inconnue", "Unknown city"),
                }
                .into();
            }
            // What was typed cannot be asked.
            _ if self.question(env).is_none() => {
                card.detail = kind.info().ask(fr).into();
            }
            _ if self.failed && kind == Kind::Stocks => {
                let words = "Hors ligne, ou limite de la clé atteinte";
                card.detail = t(fr, words, "Offline, or limit of the key reached").into();
            }
            _ if self.failed => card.detail = t(fr, "Hors ligne", "Offline").into(),
            _ => card.detail = "…".into(),
        }
        card.detail += self.stale(fr);
        card
    }

    /// Said after what is still shown while the server does not answer.
    pub(super) fn stale(&self, fr: bool) -> &'static str {
        match self.failed && self.answer.is_some() {
            true => t(fr, " (hors ligne)", " (offline)"),
            false => "",
        }
    }

    fn forecast(&self, env: &Env, weather: &online::Weather) -> Forecast {
        /// Hours drawn, one in `NAMED` with its name.
        const HOURS: usize = 13;
        const NAMED: usize = 3;
        let there = self.there(env);
        let today = (there / time::DAY).floor() as i64;
        let hour = (there / 3600.0).floor() as i64;
        let range = |low, high| format!("{:.0}° {:.0}°", whole(low), whole(high));
        let coming = weather.hours.iter().filter(|h| h.at >= hour);
        let named = |(i, h): (usize, &online::Hour)| {
            let name = match i {
                0 => t(env.fr, "Maint.", "Now").into(),
                i if i % NAMED == 0 => hour_name(h.at.rem_euclid(24), env.fr),
                _ => String::new(),
            };
            (h.degrees as f32, name)
        };
        let days = weather.days.iter().filter(|d| d.0 > today);
        let this_day = weather.days.iter().find(|d| d.0 == today);
        Forecast {
            code: weather.code,
            day: weather.day,
            range: this_day.map_or(String::new(), |d| {
                format!("↓ {:.0}°  ↑ {:.0}°", whole(d.3), whole(d.2))
            }),
            hours: coming.take(HOURS).enumerate().map(named).collect(),
            days: days
                .take(5)
                .map(|&(day, code, high, low)| {
                    let name = env.date(day as f64 * time::DAY, "ddd d");
                    (name, code, range(low, high))
                })
                .collect(),
        }
    }

    /// The local time of the place, or of this PC when its zone is not known.
    pub(super) fn there(&self, env: &Env) -> f64 {
        let zone = self.saved.place.as_ref().map(|p| &p.zone);
        let offset = zone.and_then(|z| zone::offset(z, env.now));
        env.now + offset.unwrap_or(env.offset)
    }

    fn sky(&self, env: &Env) -> Card {
        let fr = env.fr;
        let Some(place) = self.place() else {
            return self.online(env);
        };
        let there = self.there(env);
        let offset = there - env.now;
        let noon = ((there / time::DAY).floor() + 0.5) * time::DAY - offset;
        let row = |label: &str, value: String| Row {
            label: label.into(),
            value,
            gauge: None,
        };
        let mut rows = match sky::sun(noon, place.latitude, place.longitude) {
            sky::Sun::Day { rise, set } => vec![
                row(t(fr, "Lever", "Sunrise"), time::clock(rise + offset)),
                row(t(fr, "Coucher", "Sunset"), time::clock(set + offset)),
            ],
            sky::Sun::AlwaysUp => vec![row(
                t(fr, "Soleil", "Sun"),
                t(fr, "toujours levé", "always up").into(),
            )],
            sky::Sun::AlwaysDown => vec![row(
                t(fr, "Soleil", "Sun"),
                t(fr, "jamais levé", "never up").into(),
            )],
        };
        let phase = sky::moon(env.now);
        let lit = (sky::lit(phase) * 100.0).round();
        rows.push(row(t(fr, "Lune", "Moon"), format!("{lit} %")));
        let art = match self.saved.size {
            Size::Large => Art::SunPath(SunPath {
                moon: Some(sky::moon_seen(phase, place.latitude < 0.0)),
                ..self.path(env, &place)
            }),
            _ => Art::None,
        };
        Card {
            title: place.name,
            detail: sky::phase_name(phase, fr).into(),
            rows,
            credit: self.place_credit(),
            art,
            ..Default::default()
        }
    }

    /// Who found the city, when it was not typed as two numbers.
    pub(super) fn place_credit(&self) -> &'static str {
        match self.saved.place {
            Some(_) => "Open-Meteo.com",
            None => "",
        }
    }

    fn spent(&self, env: &Env) -> Card {
        let games = self.saved.kind == Kind::GameTime;
        let today = (env.local() / time::DAY).floor() as i64;
        let apps = env.usage.day(today, games);
        let total: f64 = apps.iter().map(|a| a.seconds).sum();
        let week = usage::show(env.usage.week(games));
        let words = t(env.fr, "Sur 7 jours :", "Over 7 days:");
        Card {
            title: self.saved.kind.info().name(env.fr).into(),
            value: usage::show(total),
            detail: format!("{words} {week}"),
            rows: apps
                .iter()
                .take(8)
                .map(|a| Row {
                    label: a.name.clone(),
                    value: usage::show(a.seconds),
                    gauge: None,
                })
                .collect(),
            ..Default::default()
        }
    }

    /// Works without a typed text.
    fn has_default(&self) -> bool {
        self.saved.kind == Kind::Timer
    }

    fn world(&self, env: &Env) -> Card {
        let read = |(city, zone): &(String, Option<String>)| {
            let Some(offset) = zone.as_ref().and_then(|z| zone::offset(z, env.now)) else {
                let detail = t(env.fr, "Ville inconnue", "Unknown city");
                return (city.clone(), "?".to_string(), detail.to_string());
            };
            let there = env.now + offset;
            let days = (there / time::DAY).floor() - (env.local() / time::DAY).floor();
            let day = match days as i32 {
                0 => t(env.fr, "Aujourd'hui", "Today"),
                1 => t(env.fr, "Demain", "Tomorrow"),
                _ => t(env.fr, "Hier", "Yesterday"),
            };
            let hours = (offset - env.offset) / 3600.0;
            let hours = calc::show(hours.abs(), env.fr);
            let sign = if offset < env.offset { "−" } else { "+" };
            (
                city.clone(),
                time::clock(there),
                format!("{day}, {sign}{hours} h"),
            )
        };
        let mut all = self.zones.iter().map(read);
        let art = self.globe(env);
        if self.zones.len() == 1 {
            let (title, value, detail) = all.next().unwrap_or_default();
            return Card {
                title,
                value,
                detail,
                art,
                ..Default::default()
            };
        }
        // Four cities matter more than a title in a small one.
        let title = match self.saved.size {
            Size::Small => "",
            _ => self.saved.kind.info().name(env.fr),
        };
        let large = self.saved.size == Size::Large;
        Card {
            title: title.into(),
            rows: all
                .map(|(label, value, detail)| Row {
                    label,
                    // The day too when it is another one.
                    value: match detail.split_once(',') {
                        Some((day, _)) if large && day != t(env.fr, "Aujourd'hui", "Today") => {
                            format!("{day} {value}")
                        }
                        _ => value,
                    },
                    gauge: None,
                })
                .collect(),
            art,
            ..Default::default()
        }
    }

    /// Beside the cities when there is room: up to four of them, but in a small one.
    fn globe(&self, env: &Env) -> Art {
        let large = self.saved.size == Size::Large;
        if self.saved.size == Size::Small || self.zones.len() > if large { 6 } else { 4 } {
            return Art::None;
        }
        let zones = self.zones.iter().filter_map(|z| z.1.as_ref());
        let cities: Vec<_> = zones.filter_map(|z| globe::city(z)).collect();
        // It moves by less than a degree in three minutes.
        let sun = sky::overhead((env.now / 180.0).floor() * 180.0);
        Art::Globe(Globe {
            center: globe::best_side(&cities),
            sun: (sun.0 as f32, sun.1 as f32),
            cities,
        })
    }

    /// `x` and `y` are in units of `Canvas`, from the corner of the widget.
    pub fn click(&mut self, env: &Env, x: f32, y: f32) -> Click {
        let (w, h) = self.saved.units();
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
        if let View::Card(Card { credit, .. }) = &self.view
            && !credit.is_empty()
            && draw::credit_rect(all).contains(x, y)
        {
            return Click::Page(match self.saved.kind {
                Kind::Currency => "https://frankfurter.dev/",
                Kind::GitHub => "https://github.com/",
                Kind::Followers => {
                    let account = feeds::account(&self.saved.text);
                    account.map_or("https://github.com/", |a| a.source().1)
                }
                Kind::Crypto => "https://www.coingecko.com/",
                Kind::Stocks => "https://www.alphavantage.co/support/#api-key",
                _ => "https://open-meteo.com/",
            });
        }
        match self.saved.kind {
            Kind::Timer => {
                self.timer.click(env.now, self.full());
                Click::Nothing
            }
            Kind::Calculator if h > KEYS_FROM => {
                if let Some((key, _)) = keys(w, h).find(|(_, r)| r.contains(x, y)) {
                    let key = if key == "," && !env.fr { "." } else { key };
                    press_key(&mut self.saved.text, key, env.fr);
                }
                Click::Nothing
            }
            Kind::Tasks => {
                let mut tasks = typed::tasks(&self.saved.text);
                let line = ((y - TOP) / TASK).max(0.0) as usize;
                let shown = tasks_shown(h);
                let i = self.first + line;
                if line < shown && i < tasks.len() && x < PAD + 22.0 {
                    tasks[i].0 = !tasks[i].0;
                    self.saved.text = typed::write_tasks(&tasks);
                    return Click::Changed;
                }
                let task = (line < shown && i < tasks.len()).then_some(i);
                let line = if task.is_some() { line } else { shown };
                Click::Edit {
                    field: Field::Task(task),
                    at: Rect {
                        x: PAD,
                        y: TOP + line as f32 * TASK,
                        w: w - 2.0 * PAD,
                        h: TASK,
                    },
                    text: task.map_or(String::new(), |i| tasks[i].1.clone()),
                }
            }
            Kind::Note | Kind::Text => self.edit(),
            Kind::Bin if matches!(self.answer, Some(Answer::Bin(_, 1..))) => {
                let text = t(
                    env.fr,
                    "Vider la corbeille ? Ce qu'elle contient sera effacé pour toujours.",
                    "Empty the recycle bin? What it holds will be erased for ever.",
                );
                Click::Confirm(text.into(), Ask::EmptyBin)
            }
            Kind::Cover if self.record() && env.track.is_some() => {
                let buttons = song_buttons(w, h);
                let on = buttons.iter().position(|b| b.contains(x, y));
                let actions = [Action::Previous, Action::PlayPause, Action::Next];
                if let Some(i) = on {
                    crate::media::press(actions[i]);
                }
                Click::Nothing
            }
            Kind::Volume => {
                if let Some((all, now)) = volume_now() {
                    all.set_muted(!now.muted);
                }
                Click::Nothing
            }
            Kind::Photos if !self.saved.text.is_empty() => {
                self.ask_again(false);
                Click::Nothing
            }
            // The key is missing.
            Kind::Stocks if matches!(&self.answer, Some(Answer::Stocks(q)) if q.is_empty()) => {
                self.edit()
            }
            // The text asked for is not there yet.
            kind if self.saved.text.trim().is_empty() && !kind.info().ask.0.is_empty() => {
                self.edit()
            }
            _ => self.click_newer(env, x, y),
        }
    }

    /// Types the text of the widget.
    pub fn edit(&self) -> Click {
        if matches!(self.saved.kind, Kind::Photos | Kind::Cube) {
            return Click::Folder;
        }
        if self.saved.kind == Kind::Gif {
            return Click::File;
        }
        let (w, h) = self.saved.units();
        let line = Rect {
            x: 8.0,
            y: h - 38.0,
            w: w - 16.0,
            h: 28.0,
        };
        Click::Edit {
            field: Field::All,
            at: match self.saved.kind {
                Kind::Note => Rect {
                    x: 8.0,
                    y: 8.0,
                    w: w - 16.0,
                    h: h - 16.0,
                },
                _ => line,
            },
            text: self.saved.text.clone(),
        }
    }

    /// The user ended typing.
    pub fn typed(&mut self, field: Field, text: String) {
        match field {
            Field::All if self.saved.kind == Kind::Stocks => {
                let (key, rest) = feeds::take_key(&text);
                if let Some(key) = &key
                    && let Err(e) = worker::save_stock_key(key)
                {
                    crate::log(&format!("widgets, stocks: key not saved: {e}"));
                }
                // A new key alone goes with the stocks already there.
                if key.is_none() || !rest.is_empty() {
                    self.saved.text = rest;
                }
            }
            Field::All => {
                self.saved.text = text;
                self.saved.place = None;
            }
            Field::Task(i) => {
                let mut tasks = typed::tasks(&self.saved.text);
                let empty = text.trim().is_empty();
                match i {
                    Some(i) if i < tasks.len() && empty => {
                        tasks.remove(i);
                    }
                    Some(i) if i < tasks.len() => tasks[i].1 = text,
                    _ if empty => {}
                    _ => {
                        tasks.push((false, text));
                        self.first = tasks.len();
                    }
                }
                self.saved.text = typed::write_tasks(&tasks);
            }
        }
        self.read_text();
    }

    pub fn has_done_tasks(&self) -> bool {
        self.saved.kind == Kind::Tasks && typed::tasks(&self.saved.text).iter().any(|t| t.0)
    }

    pub fn clear_done_tasks(&mut self) {
        let mut tasks = typed::tasks(&self.saved.text);
        tasks.retain(|t| !t.0);
        self.saved.text = typed::write_tasks(&tasks);
    }

    /// The timer goes back to its whole duration.
    pub fn reset_timer(&mut self) {
        self.read_text();
    }

    pub fn wheel(&mut self, delta: i32) {
        let lines = crate::logic::notches(&mut self.wheel, delta);
        if self.saved.kind == Kind::Volume {
            if let Some((all, now)) = volume_now().filter(|_| lines != 0) {
                let to = (now.percent as i32 - lines * 5).clamp(0, 100) as u8;
                // Otherwise nothing would be heard.
                if now.muted && to > 0 {
                    all.set_muted(false);
                }
                all.set_volume(to);
            }
            return;
        }
        self.first = self.first.saturating_add_signed(lines as isize);
    }

    /// A key typed on the calculator.
    pub fn key(&mut self, env: &Env, key: &str) {
        press_key(&mut self.saved.text, key, env.fr);
    }
}

pub(super) fn volume_now() -> Option<(&'static levels::Levels, levels::Volume)> {
    let all = levels::SHARED.get()?;
    let state = all.state.lock().unwrap_or_else(|e| e.into_inner());
    Some((all, state.volume?))
}

/// Of the record, in a second: a real one would be too fast for the eye.
const TURNS: f64 = 0.12;

fn capital(word: &str) -> String {
    let mut letters = word.chars();
    let first = letters.next().map(|c| c.to_uppercase().to_string());
    first.unwrap_or_default() + letters.as_str()
}

pub(super) fn hour_name(hour: i64, fr: bool) -> String {
    match (fr, hour) {
        (true, h) => format!("{h} h"),
        (_, h) => format!("{} {}", (h + 11) % 12 + 1, if h < 12 { "AM" } else { "PM" }),
    }
}

/// Rounded, without the sign of a zero.
pub(super) fn whole(number: f64) -> f64 {
    number.round() + 0.0
}

/// Part of the time the processors worked between two sights.
fn load(before: (u64, u64), now: (u64, u64)) -> f32 {
    let idle = now.0.saturating_sub(before.0) as f32;
    let total = now.1.saturating_sub(before.1) as f32;
    if total > 0.0 {
        (1.0 - idle / total).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The event going on and the next one today, beside the date when there is room, then those of the
/// next days.
fn agenda(env: &Env, size: Size) -> Card {
    let small = small_agenda(env.fr);
    if size == Size::Small {
        return small;
    }
    let date = |format| env.date(env.local(), format);
    let day = crate::agenda::today(env.fr);
    let events = day.into_iter().flat_map(|d| [d.current, d.next]).flatten();
    let events: Vec<_> = events.map(|row| (row.time, row.event.title)).collect();
    let mut coming = match size {
        Size::Large => crate::agenda::coming(env.fr),
        _ => vec![],
    };
    if coming.is_empty() && !events.is_empty() {
        let after = t(env.fr, "Ensuite", "After that");
        let nothing = t(env.fr, "Rien d'autre de prévu", "Nothing else planned");
        coming.push([after.into(), String::new(), nothing.into()]);
    }
    Card {
        art: Art::Day(Day {
            weekday: date("dddd").to_uppercase(),
            number: date("d"),
            month: date("MMMM"),
            events,
            coming,
        }),
        ..small
    }
}

fn month(env: &Env, size: Size) -> Card {
    let local = env.local();
    let date = |format| env.date(local, format);
    let today = (local / time::DAY).floor() as i64;
    let title = capital(&date("MMMM yyyy"));
    if size == Size::Small {
        return Card {
            title: capital(&date("dddd")),
            value: date("d"),
            detail: title,
            ..Default::default()
        };
    }
    let (first, count) = time::month(today, env.fr);
    // The week starts on Monday in French, on Sunday in English. 1970 started on a Thursday.
    let start = if env.fr { 4 } else { 3 };
    let letter = |i: i64| {
        let name = env.date((start + i) as f64 * time::DAY, "ddd");
        name.chars().take(1).flat_map(char::to_uppercase).collect()
    };
    Card {
        title,
        art: Art::Month(Month {
            day: Day {
                weekday: date("dddd").to_uppercase(),
                number: date("d"),
                month: date("MMMM"),
                events: vec![],
                coming: vec![],
            },
            letters: (0..7).map(letter).collect(),
            first,
            count,
            today: time::date(today).2 as usize,
        }),
        ..Default::default()
    }
}

fn small_agenda(fr: bool) -> Card {
    let alone = |detail: &str| Card {
        title: t(fr, "Agenda", "Calendar").into(),
        detail: detail.into(),
        ..Default::default()
    };
    let Some(day) = crate::agenda::today(fr) else {
        return alone(t(
            fr,
            "À relier dans l'onglet Journée",
            "Connect it in the Day tab",
        ));
    };
    let nothing = day.nothing(fr);
    match day.first() {
        Some(row) if row.event.all_day => Card {
            title: row.time,
            detail: row.event.title,
            ..Default::default()
        },
        Some(row) => Card {
            // Left out before the event: its name then has two lines.
            title: match row.time.starts_with('→') {
                true => t(fr, "En cours", "Now").into(),
                false => String::new(),
            },
            value: row.time,
            detail: row.event.title,
            ..Default::default()
        },
        None => alone(nothing),
    }
}

fn progress(env: &Env) -> Card {
    let local = env.local();
    let today = (local / time::DAY).floor() as i64;
    let (year, month, _) = time::date(today);
    let days = local / time::DAY;
    let part = |from: i64, to: i64| (days - from as f64) / (to - from) as f64;
    // 1970 started on a Thursday; a week starts on Monday here, and on Sunday in English.
    let week = today - (today + if env.fr { 3 } else { 4 }).rem_euclid(7);
    let next_month = time::day_number(year + month / 12, month % 12 + 1, 1);
    let first = time::day_number(year, 1, 1);
    let parts = [
        (t(env.fr, "Jour", "Day"), part(today, today + 1)),
        (t(env.fr, "Semaine", "Week"), part(week, week + 7)),
        (
            t(env.fr, "Mois", "Month"),
            part(time::day_number(year, month, 1), next_month),
        ),
        (
            &year.to_string(),
            part(first, time::day_number(year + 1, 1, 1)),
        ),
    ];
    let rows = parts.map(|(label, part)| {
        // Whole percents: nothing to draw again in between.
        let percent = (part * 100.0).floor();
        Row {
            label: label.into(),
            value: format!("{percent} %"),
            gauge: Some(percent as f32 / 100.0),
        }
    });
    Card {
        rows: rows.into(),
        ..Default::default()
    }
}
