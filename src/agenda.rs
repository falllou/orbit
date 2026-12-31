//! The events of the day, from calendars the user adds: a .ics file, or the secret https
//! address that Google, Outlook and Apple give.
//!
//! Nothing reaches the network before a source is added. The addresses open the calendar of the
//! user to anyone: they are encrypted on the disk, and never logged.

use crate::ics::Event;
use crate::json::{Json, object, parse_json};
use crate::when::{DAY, clock, day_name, moment, to_utc};
use std::time::{Duration, Instant};

const REFRESH: Duration = Duration::from_secs(15 * 60);
const RETRY: Duration = Duration::from_secs(60);
/// Days read around today.
pub const BEHIND: i64 = 14;
pub const AHEAD: i64 = 90;
const MAX_SOURCES: usize = 20;
#[cfg(windows)]
const MAX_FILE: u64 = 16 << 20;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Status {
    Loading,
    Ready,
    /// Network, server or disk problem: tried again on its own.
    Unreachable,
    /// The server knows no such address any more.
    Refused,
    NotACalendar,
}

impl Status {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Status::Loading, true) => "Chargement…",
            (Status::Ready, true) => "À jour",
            (Status::Unreachable, true) => "Injoignable, nouvel essai bientôt",
            (Status::Refused, true) => "Adresse refusée par le serveur",
            (Status::NotACalendar, true) => "Ce n'est pas un agenda iCalendar",
            (Status::Loading, false) => "Loading…",
            (Status::Ready, false) => "Up to date",
            (Status::Unreachable, false) => "Unreachable, will try again soon",
            (Status::Refused, false) => "Address refused by the server",
            (Status::NotACalendar, false) => "Not an iCalendar calendar",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    NotHttps,
    NotAFile,
    Known,
    TooMany,
}

impl Refusal {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Refusal::NotHttps, true) => "L'adresse doit commencer par https://",
            (Refusal::NotAFile, true) => "Il faut une adresse https ou un fichier .ics",
            (Refusal::Known, true) => "Cet agenda est déjà ajouté",
            (Refusal::TooMany, true) => "La liste est pleine",
            (Refusal::NotHttps, false) => "The address must begin with https://",
            (Refusal::NotAFile, false) => "Give an https address or a .ics file",
            (Refusal::Known, false) => "This calendar is already there",
            (Refusal::TooMany, false) => "The list is full",
        }
    }
}

/// Checks what the user typed or pasted, and puts it in the form that is kept.
fn read_place(text: &str) -> Result<String, Refusal> {
    // Explorer copies a path with quotes.
    let text = text.trim().trim_matches('"');
    let scheme = |name: &str| {
        text.get(..name.len())
            .filter(|s| s.eq_ignore_ascii_case(name))
            .map(|_| &text[name.len()..])
    };
    if let Some(rest) = scheme("https://").or_else(|| scheme("webcal://")) {
        let host = rest.split(['/', '?', '#']).next().unwrap_or("");
        let clean = rest.len() < 4000 && rest.bytes().all(|b| b.is_ascii_graphic());
        if host.is_empty() || host.contains(['@', '\\']) || !clean {
            return Err(Refusal::NotHttps);
        }
        return Ok(format!("https://{rest}"));
    }
    if text.contains("://") {
        return Err(Refusal::NotHttps);
    }
    let absolute = text.starts_with("\\\\") || text.get(1..3) == Some(":\\");
    let calendar = text.to_lowercase().ends_with(".ics");
    if !absolute || !calendar || text.len() > 1000 || text.contains(char::is_control) {
        return Err(Refusal::NotAFile);
    }
    Ok(text.into())
}

/// The server or the file, without anything secret.
fn short_name(place: &str) -> String {
    match place.strip_prefix("https://") {
        Some(rest) => rest.split(['/', '?', '#', ':']).next().unwrap_or("").into(),
        None => place.rsplit('\\').next().unwrap_or("").into(),
    }
}

struct Source {
    id: u64,
    /// Secret: only for the request and the encrypted file.
    place: String,
    name: String,
    status: Status,
    /// From the last version that could be read.
    events: Vec<Event>,
    /// When to read it again.
    next: Instant,
    failures: u32,
}

impl Source {
    fn new(id: u64, place: String) -> Source {
        Source {
            id,
            name: short_name(&place),
            place,
            status: Status::Loading,
            events: Vec::new(),
            next: Instant::now(),
            failures: 0,
        }
    }
}

#[derive(Default)]
struct Book {
    sources: Vec<Source>,
    last_id: u64,
    unsaved: bool,
}

impl Book {
    fn add(&mut self, text: &str) -> Result<(), Refusal> {
        let place = read_place(text)?;
        if self.sources.iter().any(|s| s.place == place) {
            return Err(Refusal::Known);
        }
        if self.sources.len() >= MAX_SOURCES {
            return Err(Refusal::TooMany);
        }
        self.last_id += 1;
        self.sources.push(Source::new(self.last_id, place));
        self.unsaved = true;
        Ok(())
    }

    fn encode(&self) -> String {
        let list = self.sources.iter().map(|s| s.place.as_str().into());
        object([("sources", Json::Array(list.collect()))]).to_string()
    }

    fn decode(bytes: &[u8]) -> Option<Book> {
        let json = parse_json(bytes)?;
        json.get("sources")?;
        let mut book = Book::default();
        for place in json.list("sources") {
            let Json::String(place) = place else {
                return None;
            };
            book.add(place).ok()?;
        }
        book.unsaved = false;
        Some(book)
    }

    /// Notes what reading a source gave. A failure keeps the events already there.
    fn update(&mut self, id: u64, result: Result<crate::ics::Calendar, Status>, wait: Duration) {
        let Some(source) = self.sources.iter_mut().find(|s| s.id == id) else {
            return;
        };
        let mut pause = REFRESH;
        match result {
            Ok(calendar) => {
                source.status = Status::Ready;
                source.failures = 0;
                source.events = calendar.events;
                if !calendar.name.is_empty() {
                    source.name = calendar.name;
                }
            }
            Err(status) => {
                source.status = status;
                if status == Status::Unreachable {
                    // Often a PC that just woke up: soon again, then less and less.
                    pause = (RETRY * (1 << source.failures.min(4))).min(REFRESH);
                    source.failures += 1;
                }
            }
        }
        source.next = Instant::now() + pause.max(wait);
    }

    fn events(&self) -> impl Iterator<Item = (u64, &Event)> {
        self.sources
            .iter()
            .flat_map(|s| s.events.iter().map(move |e| (s.id, e)))
    }

    /// `None` without any calendar.
    fn glance(&self, now: i64, french: bool, offset: &dyn Fn(i64) -> i64) -> Option<Glance> {
        if self.sources.is_empty() {
            return None;
        }
        let local = |utc| utc + offset(utc);
        let row = |time, (source, event): (u64, &Event)| Row {
            time,
            source,
            event: event.clone(),
        };
        let running = |e: &Event| e.start <= now && now < e.over();
        let timed = || self.events().filter(|(_, e)| !e.all_day);
        let next = timed()
            .filter(|(_, e)| e.start > now)
            .min_by_key(|(_, e)| (e.start, e.end))
            .map(|e| row(moment(local(e.1.start), local(now), french), e));
        // Of several at once, the one that began last. A whole day only counts without any other.
        let current = timed()
            .filter(|(_, e)| running(e))
            .max_by_key(|(_, e)| (e.start, -e.end))
            .map(|e| {
                let end = moment(local(e.1.over()), local(now), french);
                row(format!("→ {end}"), e)
            })
            .or_else(|| {
                let whole = self.events().find(|(_, e)| e.all_day && running(e))?;
                Some(row(all_day(french), whole))
            });
        Some(Glance {
            current,
            next,
            problem: self.problem(),
        })
    }

    /// The same, without what comes after today.
    fn today(&self, now: i64, french: bool, offset: &dyn Fn(i64) -> i64) -> Option<Glance> {
        let day = |utc| (utc + offset(utc)).div_euclid(DAY);
        let mut glance = self.glance(now, french, offset)?;
        glance.next = glance.next.filter(|r| day(r.event.start) == day(now));
        Some(glance)
    }

    /// The events of `count` days from the day `first`, whole days before the others. `None`
    /// without any calendar.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn days(&self, first: i64, count: i64, offset: &dyn Fn(i64) -> i64) -> Option<Vec<Vec<Event>>> {
        if self.sources.is_empty() {
            return None;
        }
        let days = (first..first + count).map(|day| {
            let from = to_utc(day * DAY, offset);
            let to = to_utc((day + 1) * DAY, offset);
            let there = |e: &&Event| e.start < to && e.end.max(e.start + 1) > from;
            let mut events: Vec<Event> = self
                .events()
                .map(|(_, e)| e)
                .filter(there)
                .cloned()
                .collect();
            events.sort_by_key(|e| (!e.all_day, e.start, e.end));
            events
        });
        Some(days.collect())
    }

    fn problem(&self) -> Option<Status> {
        let mut all = self.sources.iter().map(|s| s.status);
        all.find(|s| *s != Status::Ready)
    }

    /// What `today` leaves out, over the next days: the day, the time and the title of each.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn coming(&self, now: i64, french: bool, offset: &dyn Fn(i64) -> i64) -> Vec<[String; 3]> {
        const MOST: usize = 8;
        let local = |utc| utc + offset(utc);
        let today = local(now).div_euclid(DAY);
        let day = |e: &Event| local(e.start).div_euclid(DAY).max(today);
        let shown = self.today(now, french, offset).unwrap_or_default();
        let shown = [shown.current, shown.next];
        let known = |e: &Event| shown.iter().flatten().any(|r| r.event == *e);
        let events = self.events().map(|(_, e)| e);
        let mut events: Vec<&Event> = events.filter(|e| e.over() > now && !known(e)).collect();
        events.sort_by_key(|e| (day(e), !e.all_day, e.start));
        let line = |e: &&Event| {
            let time = match (e.all_day, french) {
                (true, true) => "Journée".into(),
                (true, false) => "All day".into(),
                // One that began before today or earlier in the day.
                _ if e.start <= now => format!("→ {}", clock(local(e.over()))),
                _ => clock(local(e.start)),
            };
            [day_name(day(e), today, french), time, e.title.clone()]
        };
        events.iter().take(MOST).map(line).collect()
    }

    /// The timed events that may still have to be announced.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn to_announce(&self, now: i64) -> Vec<Event> {
        let timed = self.events().map(|(_, e)| e);
        timed
            .filter(|e| !e.all_day && e.start > now - DAY)
            .cloned()
            .collect()
    }
}

fn all_day(french: bool) -> String {
    if french {
        "Toute la journée"
    } else {
        "All day"
    }
    .into()
}

/// An event ready to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// For the next event, "Demain 09:00"; for the one going on, "→ 10:00" or "Toute la journée".
    pub time: String,
    /// The `id` of its `SourceItem`.
    pub source: u64,
    /// `event.link` is the meeting to join, already checked.
    pub event: Event,
}

/// What is going on, and what comes next.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Glance {
    pub current: Option<Row>,
    pub next: Option<Row>,
    /// Of the first calendar that is not up to date.
    pub problem: Option<Status>,
}

impl Glance {
    /// Where there is only room for one: a whole day gives way to what has a time.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn first(self) -> Option<Row> {
        let (day, current) = match self.current {
            Some(row) if row.event.all_day => (Some(row), None),
            current => (None, current),
        };
        current.or(self.next).or(day)
    }

    /// When there is nothing to show.
    #[cfg_attr(not(windows), allow(dead_code))]
    pub fn nothing(&self, french: bool) -> &'static str {
        let free = if french {
            "Rien de prévu aujourd'hui"
        } else {
            "Nothing planned today"
        };
        self.problem.map_or(free, |p| p.text(french))
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct SourceItem {
    pub id: u64,
    pub name: String,
    pub status: Status,
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::ics::{self, Calendar};
    use crate::reminders::Reminders;
    use crate::when::{self, clock, now, offset};
    use crate::{clipboard, net, prompt, store};
    use std::path::PathBuf;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex};

    /// The one of the island, for the widgets, which live on other threads.
    static SHOWN: Mutex<Option<Arc<Mutex<Book>>>> = Mutex::new(None);

    /// What goes on and comes next today, `None` without any calendar.
    pub fn today(french: bool) -> Option<Glance> {
        let shown = SHOWN.lock().unwrap().clone()?;
        let book = shown.lock().unwrap();
        book.today(now(), french, &offset)
    }

    /// The events of `count` days from the day `first`, counted from 1970, and what is wrong with a
    /// calendar. `None` without any.
    pub fn days(first: i64, count: i64) -> Option<(Vec<Vec<Event>>, Option<Status>)> {
        let shown = SHOWN.lock().unwrap().clone()?;
        let book = shown.lock().unwrap();
        Some((book.days(first, count, &offset)?, book.problem()))
    }

    /// What comes after that, day by day: the day, the time and the title of each.
    pub fn coming(french: bool) -> Vec<[String; 3]> {
        let shown = SHOWN.lock().unwrap().clone();
        shown.map_or(vec![], |book| {
            book.lock().unwrap().coming(now(), french, &offset)
        })
    }

    /// Dropping it ends the thread.
    pub struct Agenda {
        book: Arc<Mutex<Book>>,
        tx: Sender<()>,
        french: bool,
    }

    impl Agenda {
        /// `notify` runs on the agenda thread after each change, with the events to announce.
        pub fn start(notify: impl Fn(Vec<Event>) + Send + 'static) -> Agenda {
            let agenda = Self::start_with(store::path("agenda.dat"), notify);
            *SHOWN.lock().unwrap() = Some(agenda.book.clone());
            agenda
        }

        fn start_with(
            path: Option<PathBuf>,
            notify: impl Fn(Vec<Event>) + Send + 'static,
        ) -> Agenda {
            let book = Arc::new(Mutex::new(Book::default()));
            let (tx, rx) = channel();
            let theirs = book.clone();
            std::thread::spawn(move || run(&theirs, path, rx, notify));
            Agenda {
                book,
                tx,
                french: when::french(),
            }
        }

        /// `None` without any calendar.
        pub fn glance(&self) -> Option<Glance> {
            let book = self.book.lock().unwrap();
            book.glance(now(), self.french, &offset)
        }

        pub fn sources(&self) -> Vec<SourceItem> {
            let book = self.book.lock().unwrap();
            book.sources
                .iter()
                .map(|s| SourceItem {
                    id: s.id,
                    name: s.name.clone(),
                    status: s.status,
                })
                .collect()
        }

        /// An https address, or the whole path of a .ics file.
        pub fn add(&self, place: &str) -> Result<(), Refusal> {
            self.book.lock().unwrap().add(place)?;
            let _ = self.tx.send(());
            Ok(())
        }

        pub fn remove(&self, id: u64) {
            let mut book = self.book.lock().unwrap();
            book.sources.retain(|s| s.id != id);
            book.unsaved = true;
            let _ = self.tx.send(());
        }

        /// Reads every source again now.
        pub fn refresh(&self) {
            for source in &mut self.book.lock().unwrap().sources {
                source.next = Instant::now();
            }
            let _ = self.tx.send(());
        }

        /// Opens the box to add a source. To be called from a click or a hotkey, or Windows does
        /// not give it the keyboard.
        pub fn prompt(&self) {
            let (book, tx, french) = (self.book.clone(), self.tx.clone(), self.french);
            prompt::open(prompt::Kind::Source, french, move |form| {
                let added = book.lock().unwrap().add(&form.text);
                added.map_err(|r| r.text(french))?;
                let _ = tx.send(());
                Ok(())
            });
        }
    }

    fn run(
        shared: &Mutex<Book>,
        mut path: Option<PathBuf>,
        rx: Receiver<()>,
        notify: impl Fn(Vec<Event>),
    ) {
        if let Some(p) = &path {
            let decode = |b: &[u8]| Book::decode(&clipboard::crypt(b, false).ok()?);
            match store::load(p, decode) {
                Ok(Some(mut saved)) => {
                    let mut book = shared.lock().unwrap();
                    // A source may have been added while the file was read.
                    for new in std::mem::take(&mut book.sources) {
                        let _ = saved.add(&new.place);
                    }
                    *book = saved;
                }
                Ok(None) => {}
                Err(e) => {
                    crate::log(&format!("agenda: unreadable file, saving is off: {e}"));
                    path = None;
                }
            }
        }
        loop {
            let (unsaved, due, next) = {
                let mut book = shared.lock().unwrap();
                let unsaved = std::mem::take(&mut book.unsaved).then(|| book.encode());
                let first = book.sources.iter().min_by_key(|s| s.next);
                let due = first
                    .filter(|s| s.next <= Instant::now())
                    .map(|s| (s.id, s.place.clone()));
                (unsaved, due, first.map(|s| s.next))
            };
            if let (Some(text), Some(p)) = (unsaved, &path) {
                let saved = clipboard::crypt(text.as_bytes(), true)
                    .map_err(std::io::Error::other)
                    .and_then(|bytes| store::replace_file(p, &bytes));
                if let Err(e) = saved {
                    crate::log(&format!("agenda not saved: {e}"));
                }
            }
            let events = shared.lock().unwrap().to_announce(now());
            notify(events);
            if let Some((id, place)) = due {
                let wanted = || shared.lock().unwrap().sources.iter().any(|s| s.id == id);
                let (result, wait) = fetch(id, &place, &wanted);
                shared.lock().unwrap().update(id, result, wait);
                continue;
            }
            // shortcut: this wait stops while the PC sleeps, so the agenda may be 15 minutes late
            // after that; use a timer like the one of `reminders` if it shows
            let ended = match next {
                Some(next) => {
                    let left = next.saturating_duration_since(Instant::now());
                    rx.recv_timeout(left) == Err(RecvTimeoutError::Disconnected)
                }
                None => rx.recv().is_err(),
            };
            if ended {
                return;
            }
            while rx.try_recv().is_ok() {}
        }
    }

    /// Also gives how long the server asks to wait.
    fn fetch(
        id: u64,
        place: &str,
        wanted: &dyn Fn() -> bool,
    ) -> (Result<Calendar, Status>, Duration) {
        let mut wait = Duration::ZERO;
        let body = if place.starts_with("https://") {
            match net::get(place, wanted) {
                Ok(response) => {
                    let seconds = response.retry_after.unwrap_or(0).min(DAY as u32);
                    wait = Duration::from_secs(seconds as u64);
                    match response.status {
                        200 => Ok(response.body),
                        status => {
                            crate::log(&format!("agenda: source {id}: status {status}"));
                            Err(match status {
                                400..=407 | 410 => Status::Refused,
                                _ => Status::Unreachable,
                            })
                        }
                    }
                }
                Err(e) => {
                    crate::log(&format!("agenda: source {id}: error {:#x}", e.code().0));
                    Err(Status::Unreachable)
                }
            }
        } else {
            let file = std::fs::metadata(place).and_then(|m| {
                if m.is_file() && m.len() <= MAX_FILE {
                    std::fs::read(place)
                } else {
                    Err(std::io::ErrorKind::InvalidInput.into())
                }
            });
            file.map_err(|e| {
                crate::log(&format!("agenda: source {id}: {:?}", e.kind()));
                Status::Unreachable
            })
        };
        let now = now();
        let mut calendar = body.and_then(|body| {
            ics::read(&body, now - BEHIND * DAY, now + AHEAD * DAY, &offset)
                .ok_or(Status::NotACalendar)
        });
        let unnamed = if when::french() {
            "Sans titre"
        } else {
            "Untitled"
        };
        for event in calendar.iter_mut().flat_map(|c| &mut c.events) {
            if event.title.is_empty() {
                event.title = unnamed.into();
            }
        }
        (calendar, wait)
    }

    /// Some made up events, the first one soon, for the probe of the widgets. `None` is without any
    /// calendar.
    pub fn show_sample(count: Option<usize>) {
        let mut source = Source::new(1, String::new());
        source.status = Status::Ready;
        let midnight = (now() + offset(now())).div_euclid(DAY) * DAY - offset(now());
        let events = [
            ("Rendez-vous chez le dentiste", now() + 60, false),
            ("Point avec l'équipe", now() - 600, false),
            ("Anniversaire de Léa", midnight, true),
            ("Courses", now() + 5400, false),
            ("Train pour Lyon", midnight + DAY + 30_600, false),
            (
                "Déjeuner avec toute la famille à la maison",
                midnight + DAY + 45_000,
                false,
            ),
            ("Vacances", midnight + 5 * DAY, true),
        ];
        for (title, start, all_day) in events.into_iter().take(count.unwrap_or(0)) {
            source.events.push(Event {
                title: title.into(),
                place: String::new(),
                start,
                end: start + if all_day { DAY } else { 1800 },
                all_day,
                link: None,
            });
        }
        let book = Book {
            sources: vec![source],
            ..Default::default()
        };
        *SHOWN.lock().unwrap() = count.map(|_| Arc::new(Mutex::new(book)));
    }

    /// `--probe-agenda`: reads a small calendar made for the test, whose event rings after 20
    /// seconds, then opens the box to add a source. The saved list is a temporary one: the real
    /// sources are neither read nor changed.
    /// The log gets counts and states, never a title or an address. Ends after two minutes.
    pub fn probe() -> std::io::Result<()> {
        let id = std::process::id();
        let file = std::env::temp_dir().join(format!("orbit-probe-{id}.ics"));
        let saved = std::env::temp_dir().join(format!("orbit-probe-{id}.dat"));
        // Not on a whole minute: the reminder has to come at that very second.
        let start = now() + 20;
        let (y, m, d) = when::date(start.div_euclid(DAY));
        let time = format!("{}{:02}", clock(start).replace(':', ""), start % 60);
        std::fs::write(
            &file,
            format!(
                "BEGIN:VCALENDAR\r\nX-WR-CALNAME:Test\r\nBEGIN:VEVENT\r\n\
                 DTSTART:{y:04}{m:02}{d:02}T{time}Z\r\nDURATION:PT30M\r\nSUMMARY:Test\r\n\
                 LOCATION:https://meet.google.com/abc-defg-hij\r\n\
                 END:VEVENT\r\nEND:VCALENDAR\r\n"
            ),
        )?;
        let (tx, rx) = channel();
        let begun = tx.clone();
        let reminders = Reminders::start_with(None, move || {
            let _ = begun.send(());
        })?;
        let announce = reminders.events();
        let agenda = Agenda::start_with(Some(saved.clone()), move |events| {
            announce(events);
            let _ = tx.send(());
        });
        let added = agenda.add(&file.to_string_lossy());
        crate::log(&format!("agenda: test file added: {added:?}"));
        agenda.prompt();
        let end = Instant::now() + Duration::from_secs(120);
        while rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .is_ok()
        {
            let states: Vec<Status> = agenda.sources().iter().map(|s| s.status).collect();
            for r in reminders.list().iter().filter(|r| r.ringing) {
                crate::log(&format!(
                    "agenda: rings, {} s after the start",
                    now() - r.due
                ));
            }
            let next = agenda.glance().and_then(|g| g.next);
            crate::log(&format!(
                "agenda: {states:?}, next at {:?}, with a meeting: {}",
                next.as_ref().map(|n| &n.time),
                next.as_ref().is_some_and(|n| n.event.link.is_some()),
            ));
        }
        let bytes = std::fs::read(&saved)?;
        let readable = bytes.windows(4).any(|w| w == b".ics" || w == b"http");
        crate::log(&format!("agenda: saved list encrypted: {}", !readable));
        let _ = std::fs::remove_file(file);
        std::fs::remove_file(saved)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::tests::{at, paris};

    #[test]
    fn places() {
        let ok = |text: &str| read_place(text).unwrap();
        assert_eq!(ok(" https://a.com/x.ics?k=1 "), "https://a.com/x.ics?k=1");
        assert_eq!(ok("webcal://p1.icloud.com/a"), "https://p1.icloud.com/a");
        assert_eq!(ok("HTTPS://a.com/B"), "https://a.com/B");
        assert_eq!(ok("\"C:\\été\\a.ICS\""), "C:\\été\\a.ICS");
        assert_eq!(ok("\\\\nas\\a.ics"), "\\\\nas\\a.ics");
        for bad in [
            "http://a.com/x.ics",
            "https://",
            "https:///a",
            "https://user@a.com/",
            "https://a.com/a b",
            "https://a.com/\r\nX: y",
            "file:///C:/a.ics",
            "ftp://a.com/a.ics",
        ] {
            assert_eq!(read_place(bad), Err(Refusal::NotHttps), "{bad}");
        }
        for bad in ["", "a.ics", "C:\\a.txt", "é", "éé:\\a.ics", "\\a.ics"] {
            assert_eq!(read_place(bad), Err(Refusal::NotAFile), "{bad}");
        }
        assert_eq!(short_name("https://a.com:8443/secret"), "a.com");
        assert_eq!(short_name("C:\\x\\work.ics"), "work.ics");
    }

    #[test]
    fn what_comes_after_today() {
        let now = at(2026, 1, 5, 12, 0) - 3600;
        let (hour, day) = (3600, DAY);
        let mut events = vec![
            event(now + 26 * hour, now + 27 * hour, false),
            event(now + hour, now + 2 * hour, false),
            event(now + 3 * hour, now + 4 * hour, false),
            event(now - hour, now + hour, false),
            event(now - 3 * hour, now - 2 * hour, false),
            event(now - 12 * hour, now + 12 * hour, true),
            event(now + 3 * day, now + 3 * day + hour, false),
        ];
        for (i, e) in events.iter_mut().enumerate() {
            e.title = i.to_string();
        }
        // The one going on and the next one are shown elsewhere, and what is over is gone.
        let coming = with(events).coming(now, true, &paris);
        let coming: Vec<String> = coming.iter().map(|l| l.join("|")).collect();
        assert_eq!(
            coming,
            [
                "Aujourd'hui|Journée|5",
                "Aujourd'hui|15:00|2",
                "Demain|14:00|0",
                "jeu. 8 janv.|12:00|6",
            ]
        );
        assert!(Book::default().coming(now, true, &paris).is_empty());
    }

    #[test]
    fn saved_sources() {
        let mut book = Book::default();
        book.add("https://a.com/x").unwrap();
        book.add("C:\\a.ics").unwrap();
        assert_eq!(book.add("webcal://a.com/x"), Err(Refusal::Known));
        let copy = Book::decode(book.encode().as_bytes()).unwrap();
        let places: Vec<&str> = copy.sources.iter().map(|s| s.place.as_str()).collect();
        assert_eq!(places, ["https://a.com/x", "C:\\a.ics"]);
        for bad in ["", "{}", r#"{"sources":[1]}"#, r#"{"sources":["x"]}"#] {
            assert!(Book::decode(bad.as_bytes()).is_none());
        }
    }

    fn event(start: i64, end: i64, all_day: bool) -> Event {
        Event {
            title: "x".into(),
            place: String::new(),
            start,
            end,
            all_day,
            link: None,
        }
    }

    fn with(events: Vec<Event>) -> Book {
        let mut book = Book::default();
        book.add("https://a.com/x").unwrap();
        let name = "Work".into();
        let calendar = crate::ics::Calendar { name, events };
        book.update(1, Ok(calendar), Duration::ZERO);
        book
    }

    #[test]
    fn each_day_has_its_events() {
        let day = at(2026, 12, 30, 0, 0) / DAY;
        let evening = at(2026, 12, 30, 22, 0);
        let midnight = at(2026, 12, 31, 0, 0);
        let book = with(vec![
            event(evening, midnight + 3600, false),
            event(midnight, midnight + DAY, true),
        ]);
        let days = book.days(day, 3, &|_| 0).unwrap();
        let count: Vec<usize> = days.iter().map(Vec::len).collect();
        assert_eq!(count, [1, 2, 0]);
        assert!(days[1][0].all_day, "it comes first");
        assert!(Book::default().days(day, 1, &|_| 0).is_none());
    }

    #[test]
    fn now_and_next() {
        let utc = |d, h| at(2026, 12, d, h, 0) - 3600;
        let book = with(vec![
            event(utc(28, 0), utc(29, 0), true),
            event(utc(28, 9), utc(28, 11), false),
            event(utc(28, 10), utc(28, 11), false),
            event(utc(29, 9), utc(29, 9), false),
        ]);
        let glance = |now| {
            let g = book.glance(now, true, &paris).unwrap();
            let time = |r: Option<Row>| r.map_or(String::new(), |r| r.time);
            (time(g.current), time(g.next))
        };
        let said = |now: &str, next: &str| (now.to_string(), next.to_string());
        assert_eq!(glance(utc(28, 8)), said("Toute la journée", "09:00"));
        // Until its end, not only while it begins.
        assert_eq!(glance(utc(28, 9) + 3000), said("→ 11:00", "10:00"));
        let last = book.glance(utc(28, 10), true, &paris).unwrap().current;
        assert_eq!(last.unwrap().event.start, utc(28, 10));
        let first = |now| book.glance(now, true, &paris)?.first().map(|r| r.time);
        assert_eq!(first(utc(28, 8)).unwrap(), "09:00");
        assert_eq!(first(utc(28, 10)).unwrap(), "→ 11:00");
        let evening = said("Toute la journée", "Demain 09:00");
        assert_eq!(glance(utc(28, 11)), evening);
        // Without a length, it lasts a moment.
        assert_eq!(glance(utc(29, 9) + 60), said("→ 09:10", ""));
        assert_eq!(glance(utc(29, 12)), said("", ""));
        assert_eq!(Book::default().glance(0, true, &paris), None);

        let next = |now| book.today(now, true, &paris).unwrap().next;
        assert_eq!(next(utc(28, 8)).unwrap().time, "09:00");
        // Tomorrow is not today, and the day changes at midnight here, not in London.
        assert_eq!(next(utc(28, 11)), None);
        assert_eq!(next(utc(29, 0) - 1), None);
        assert_eq!(next(utc(29, 0)).unwrap().time, "09:00");
    }

    #[test]
    fn a_failure_keeps_the_events() {
        let mut book = with(vec![event(0, 1, false)]);
        for _ in 0..40 {
            book.update(1, Err(Status::Unreachable), Duration::ZERO);
        }
        let source = &book.sources[0];
        assert_eq!((source.events.len(), source.name.as_str()), (1, "Work"));
        assert_eq!(source.status, Status::Unreachable);
        assert!(source.next <= Instant::now() + REFRESH);
        // Removed meanwhile.
        book.update(7, Err(Status::Refused), Duration::ZERO);
    }
}
