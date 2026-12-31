//! Quick reminders: typed on one line, announced above everything, snoozed or ticked off.
//!
//! The thread sleeps until the next due time. Windows ends that sleep itself, also when the time
//! passed while the PC was asleep or when somebody set the clock.

use crate::ics::Event;
use crate::json::{Json, object, parse_json};
use crate::when::{DAY, date, days, moment, to_utc, weekday};

const MAX_REMINDERS: usize = 500;
/// Characters of one reminder.
pub const MAX_TEXT: usize = 200;
/// "dans 2 jours" goes at most this far.
const MAX_AHEAD: i64 = 3660 * DAY;
/// An event of the agenda that began longer ago than this is not announced any more.
const TOO_LATE: i64 = 3600;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Repeat {
    #[default]
    Never,
    Daily,
    Weekdays,
    Weekly,
}

impl Repeat {
    pub const ALL: [Repeat; 4] = [
        Repeat::Never,
        Repeat::Daily,
        Repeat::Weekdays,
        Repeat::Weekly,
    ];

    pub fn name(self, french: bool) -> &'static str {
        match (self, french) {
            (Repeat::Never, true) => "Jamais",
            (Repeat::Daily, true) => "Chaque jour",
            (Repeat::Weekdays, true) => "En semaine",
            (Repeat::Weekly, true) => "Chaque semaine",
            (Repeat::Never, false) => "Never",
            (Repeat::Daily, false) => "Every day",
            (Repeat::Weekdays, false) => "Weekdays",
            (Repeat::Weekly, false) => "Every week",
        }
    }

    /// The first of the times `wall`, `wall` + 1 day… that comes after `after`. Both are local.
    fn next(self, wall: i64, after: i64) -> i64 {
        let step = if self == Repeat::Weekly { 7 * DAY } else { DAY };
        let mut next = wall;
        if after >= wall {
            next += ((after - wall) / step + 1) * step;
        }
        while self == Repeat::Weekdays && weekday(next.div_euclid(DAY)) > 4 {
            next += DAY;
        }
        next
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum When {
    /// In this many seconds, whatever the clock says.
    In(i64),
    /// At this local time.
    At(i64),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Parsed {
    pub text: String,
    pub when: When,
    pub repeat: Repeat,
}

/// Reads "dans 20 min pâtes" or "dentist tomorrow 9am": the time comes first or last.
/// `None` when no time to come is found.
pub fn parse(line: &str, now_local: i64) -> Option<Parsed> {
    let words: Vec<&str> = line.split_whitespace().collect();
    let plain: Vec<String> = words
        .iter()
        .map(|w| {
            let w = w.to_lowercase().replace('\u{2019}', "'");
            w.trim_end_matches([',', ';', ':', '.']).into()
        })
        .collect();
    let (hint, text) = (0..words.len()).find_map(|start| {
        let (hint, end) = Hint::read(&plain, start);
        match (start, end) {
            (0, end) if end > 0 => Some((hint, words[end..].join(" "))),
            (_, end) if start > 0 && end == words.len() => Some((hint, words[..start].join(" "))),
            _ => None,
        }
    })?;
    let text = text
        .trim_matches(|c: char| c.is_whitespace() || ",;:-–—".contains(c))
        .to_string();
    let repeat = hint.repeat.unwrap_or_default();
    Some(Parsed {
        text,
        when: hint.resolve(now_local, repeat)?,
        repeat,
    })
}

/// What the words say about the time.
#[derive(Default)]
struct Hint {
    seconds: Option<i64>,
    /// Days from today.
    ahead: Option<i64>,
    /// "dans 2 jours": at the same time as now, unless told.
    same_time: bool,
    weekday: Option<i64>,
    /// Seconds from midnight.
    time: Option<i64>,
    /// The time when only a part of the day is given.
    part: Option<i64>,
    repeat: Option<Repeat>,
}

const REPEATS: &[(&str, Repeat)] = &[
    ("chaque jour de semaine", Repeat::Weekdays),
    ("chaque jour", Repeat::Daily),
    ("tous les jours", Repeat::Daily),
    ("every day", Repeat::Daily),
    ("daily", Repeat::Daily),
    ("en semaine", Repeat::Weekdays),
    ("every weekday", Repeat::Weekdays),
    ("on weekdays", Repeat::Weekdays),
    ("weekdays", Repeat::Weekdays),
    ("chaque semaine", Repeat::Weekly),
    ("toutes les semaines", Repeat::Weekly),
    ("every week", Repeat::Weekly),
    ("weekly", Repeat::Weekly),
];

const MORNING: i64 = 9 * 3600;
const AFTERNOON: i64 = 14 * 3600;
const EVENING: i64 = 20 * 3600;

/// Days from today, and the part of the day when the words name one.
const DAYS: &[(&str, i64, Option<i64>)] = &[
    ("après-demain", 2, None),
    ("apres-demain", 2, None),
    ("après demain", 2, None),
    ("the day after tomorrow", 2, None),
    ("day after tomorrow", 2, None),
    ("demain", 1, None),
    ("tomorrow", 1, None),
    ("aujourd'hui", 0, None),
    ("today", 0, None),
    ("ce matin", 0, Some(MORNING)),
    ("this morning", 0, Some(MORNING)),
    ("cet après-midi", 0, Some(AFTERNOON)),
    ("this afternoon", 0, Some(AFTERNOON)),
    ("ce soir", 0, Some(EVENING)),
    ("this evening", 0, Some(EVENING)),
    ("tonight", 0, Some(EVENING)),
];

/// Only after a day: "demain matin".
const PARTS: &[(&str, i64)] = &[
    ("matin", MORNING),
    ("morning", MORNING),
    ("après-midi", AFTERNOON),
    ("afternoon", AFTERNOON),
    ("soir", EVENING),
    ("evening", EVENING),
];

const WEEKDAYS: [(&str, &str); 7] = [
    ("lundi", "monday"),
    ("mardi", "tuesday"),
    ("mercredi", "wednesday"),
    ("jeudi", "thursday"),
    ("vendredi", "friday"),
    ("samedi", "saturday"),
    ("dimanche", "sunday"),
];

/// How many words `phrase` takes when `words` begins with it.
fn begins(words: &[String], phrase: &str) -> Option<usize> {
    let mut words = words.iter();
    let mut count = 0;
    for part in phrase.split(' ') {
        if words.next()? != part {
            return None;
        }
        count += 1;
    }
    Some(count)
}

fn find<'a, T>(words: &[String], table: &'a [T], phrase: fn(&T) -> &str) -> Option<(&'a T, usize)> {
    table
        .iter()
        .find_map(|entry| Some((entry, begins(words, phrase(entry))?)))
}

/// "30min" is 30 and "min".
fn number(word: &str) -> Option<(i64, &str)> {
    let end = word
        .find(|c: char| !c.is_ascii_digit())
        .unwrap_or(word.len());
    // Four digits at most: nothing can overflow afterwards.
    let digits = word.get(..end).filter(|d| (1..=4).contains(&d.len()))?;
    Some((digits.parse().ok()?, &word[end..]))
}

/// The time on a clock at the start of `words`, in seconds, and how many words it takes.
/// `bare` accepts "9" alone.
fn clock_time(words: &[String], bare: bool) -> Option<(i64, usize)> {
    let first = words.first()?;
    match first.as_str() {
        "midi" | "noon" => return Some((12 * 3600, 1)),
        "minuit" | "midnight" => return Some((0, 1)),
        _ => {}
    }
    let (mut hour, mut rest) = number(first)?;
    let mut used = 1;
    if rest.is_empty()
        && let Some(next) = words.get(1)
        && ["h", "heure", "heures"].contains(&next.as_str())
    {
        rest = next;
        used = 2;
    }
    let mut minute = 0;
    let mut marked = false;
    let spaced = used == 2;
    for mark in ["heures", "heure", "h", ":"] {
        let Some(after) = rest.strip_prefix(mark) else {
            continue;
        };
        marked = true;
        rest = after;
        if let Some((n, after)) = number(after) {
            if after.len() + 2 != rest.len() {
                return None;
            }
            (minute, rest) = (n, after);
        } else if mark == ":" {
            return None;
        } else if spaced
            && let Some(next) = words.get(2).filter(|w| w.len() == 2)
            && let Some((n, "")) = number(next)
        {
            (minute, used) = (n, 3);
        }
        break;
    }
    if rest.is_empty()
        && let Some(half) = words.get(used).filter(|w| *w == "am" || *w == "pm")
    {
        (rest, used) = (half, used + 1);
    }
    match rest {
        "" if marked || bare => {}
        "am" | "pm" if (1..=12).contains(&hour) => {
            hour = hour % 12 + if rest == "pm" { 12 } else { 0 };
        }
        _ => return None,
    }
    (hour < 24 && minute < 60).then_some((hour * 3600 + minute * 60, used))
}

/// The length of a time after "dans" or "in": seconds, days, and how many words it takes.
fn length(words: &[String]) -> Option<(i64, i64, usize)> {
    for (phrase, minutes) in [
        ("une demi-heure", 30),
        ("half an hour", 30),
        ("un quart d'heure", 15),
    ] {
        if let Some(used) = begins(words, phrase) {
            return Some((minutes * 60, 0, used));
        }
    }
    let (mut seconds, mut days, mut used) = (0, 0, 0);
    while let Some(word) = words.get(used) {
        let (n, mut unit) = match word.as_str() {
            "un" | "une" | "a" | "an" | "one" => (1, ""),
            word => match number(word) {
                Some(found) => found,
                None => break,
            },
        };
        let mut taken = 1;
        if unit.is_empty() {
            let Some(next) = words.get(used + 1) else {
                break;
            };
            (unit, taken) = (next, 2);
        }
        // "1h30", or "1 h 30".
        let end = unit
            .find(|c: char| c.is_ascii_digit())
            .unwrap_or(unit.len());
        let (unit, glued) = unit.split_at(end);
        let glued = match number(glued) {
            Some((n, "")) if glued.len() == 2 => n,
            None if glued.is_empty() => 0,
            _ => break,
        };
        match unit {
            "min" | "mins" | "mn" | "minute" | "minutes" if glued == 0 => seconds += n * 60,
            "h" | "hr" | "hrs" | "heure" | "heures" | "hour" | "hours" => {
                seconds += n * 3600 + glued * 60;
                if glued == 0
                    && let Some((n, "")) = words.get(used + taken).and_then(|w| number(w))
                    && words[used + taken].len() == 2
                    // "1 h 30 min" is read by the next turn.
                    && !words
                        .get(used + taken + 1)
                        .is_some_and(|w| w.starts_with("min") || w == "mn")
                {
                    seconds += n * 60;
                    taken += 1;
                }
            }
            "j" | "jour" | "jours" | "d" | "day" | "days" if glued == 0 => days += n,
            "semaine" | "semaines" | "week" | "weeks" if glued == 0 => days += n * 7,
            _ => break,
        }
        used += taken;
    }
    let found = seconds + days > 0 && days * DAY + seconds <= MAX_AHEAD;
    found.then_some((seconds, days, used))
}

impl Hint {
    /// Everything about the time from word `start` on, and the word after it (`start` if none).
    fn read(words: &[String], start: usize) -> (Hint, usize) {
        let mut hint = Hint::default();
        let mut at = start;
        while let Some(used) = hint.step(&words[at..]) {
            at += used;
        }
        (hint, at)
    }

    /// Reads one thing not known yet, and tells how many words it takes.
    fn step(&mut self, words: &[String]) -> Option<usize> {
        let first = words.first()?.as_str();
        let has_day = self.ahead.is_some() || self.weekday.is_some();
        if self.repeat.is_none()
            && let Some((found, used)) = find(words, REPEATS, |r| r.0)
        {
            self.repeat = Some(found.1);
            return Some(used);
        }
        if !has_day && self.seconds.is_none() {
            if let Some((found, used)) = find(words, DAYS, |d| d.0) {
                self.ahead = Some(found.1);
                self.part = found.2;
                return Some(used);
            }
            if self.time.is_none()
                && ["dans", "in", "d'ici"].contains(&first)
                && let Some((seconds, days, used)) = length(&words[1..])
            {
                if days > 0 {
                    self.ahead = Some(days);
                    self.same_time = true;
                }
                if seconds > 0 || days == 0 {
                    self.seconds = Some(seconds);
                }
                return Some(1 + used);
            }
            if let Some(used) = self.weekday(words) {
                return Some(used);
            }
        }
        if has_day
            && self.part.is_none()
            && let Some((found, used)) = find(words, PARTS, |p| p.0)
        {
            self.part = Some(found.1);
            return Some(used);
        }
        if self.time.is_none() && self.seconds.is_none() {
            let linked = ["à", "a", "at", "@", "vers"].contains(&first);
            let skipped = usize::from(linked);
            if let Some((time, used)) = clock_time(&words[skipped..], linked) {
                self.time = Some(time);
                return Some(skipped + used);
            }
        }
        None
    }

    fn weekday(&mut self, words: &[String]) -> Option<usize> {
        let mut used = 0;
        for (phrase, every) in [
            ("tous les", true),
            ("chaque", true),
            ("every", true),
            ("le", false),
            ("ce", false),
            ("on", false),
            ("this", false),
            ("next", false),
        ] {
            if let Some(n) = begins(words, phrase) {
                if every && self.repeat.is_some() {
                    return None;
                }
                used = n;
                break;
            }
        }
        let every = used > 0 && ["tous", "chaque", "every"].contains(&words[0].as_str());
        let name = words.get(used)?.as_str();
        let name = if words[0] == "tous" {
            name.strip_suffix('s')?
        } else {
            name
        };
        let day = WEEKDAYS
            .iter()
            .position(|(french, english)| name == *french || name == *english)?;
        used += 1;
        if words.get(used).is_some_and(|w| w == "prochain") {
            used += 1;
        }
        self.weekday = Some(day as i64);
        if every {
            self.repeat = Some(Repeat::Weekly);
        }
        Some(used)
    }

    fn resolve(&self, now: i64, repeat: Repeat) -> Option<When> {
        if let Some(seconds) = self.seconds {
            return Some(When::In(self.ahead.unwrap_or(0) * DAY + seconds));
        }
        let today = now.div_euclid(DAY);
        let time = match (self.time, self.part) {
            // "ce soir 8h"
            (Some(time), Some(AFTERNOON | EVENING)) if time < 12 * 3600 => time + 12 * 3600,
            (Some(time), _) => time,
            (None, Some(part)) => part,
            (None, None) if self.same_time => now.rem_euclid(DAY),
            (None, None) => MORNING,
        };
        let day = match (self.ahead, self.weekday) {
            (Some(ahead), _) => today + ahead,
            (_, Some(day)) => today + (day - weekday(today)).rem_euclid(7),
            _ => today,
        };
        let wall = day * DAY + time;
        let missed = wall <= now;
        Some(When::At(match repeat {
            Repeat::Never if !missed => wall,
            // "aujourd'hui 8h" at noon: nothing to come.
            Repeat::Never if self.ahead.is_some() => return None,
            Repeat::Never if self.weekday.is_some() => wall + 7 * DAY,
            Repeat::Never => wall + DAY,
            repeat => repeat.next(wall, now),
        }))
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Reminder {
    id: u64,
    text: String,
    repeat: Repeat,
    /// The local time asked for: it follows the clock on the wall, also through a clock change.
    wall: i64,
    /// Replaces `wall` for "in 20 min" and for a snooze.
    instant: Option<i64>,
}

impl Reminder {
    fn due(&self, offset: &dyn Fn(i64) -> i64) -> i64 {
        self.instant.unwrap_or_else(|| to_utc(self.wall, offset))
    }
}

/// A reminder ready to show.
#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub id: u64,
    pub text: String,
    /// "18:30", "Demain 09:00"
    pub when: String,
    pub repeat: Repeat,
    /// An instant, in seconds from 1970.
    pub due: i64,
    /// The time has come, and nobody answered yet.
    pub ringing: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Refusal {
    NoText,
    NoTime,
    Past,
    TooMany,
}

impl Refusal {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Refusal::NoText, true) => "Écris ce qu'il faut te rappeler",
            (Refusal::NoTime, true) => "Il manque l'heure",
            (Refusal::Past, true) => "Cette heure est déjà passée",
            (Refusal::TooMany, true) => "La liste est pleine",
            (Refusal::NoText, false) => "Type what to remind you of",
            (Refusal::NoTime, false) => "The time is missing",
            (Refusal::Past, false) => "This time has already passed",
            (Refusal::TooMany, false) => "The list is full",
        }
    }
}

/// What a line of input gives. `chosen` is the local time picked by hand, used when the line
/// holds none; `repeat` too gives way to the line.
pub fn draft(
    line: &str,
    chosen: Option<i64>,
    repeat: Repeat,
    now_local: i64,
) -> Result<Parsed, Refusal> {
    let mut draft = match (parse(line, now_local), chosen) {
        (Some(mut parsed), _) => {
            if parsed.repeat == Repeat::Never && repeat != Repeat::Never {
                parsed.repeat = repeat;
                if let When::At(wall) = parsed.when {
                    parsed.when = When::At(repeat.next(wall, now_local));
                }
            }
            parsed
        }
        (None, Some(wall)) => Parsed {
            text: line.split_whitespace().collect::<Vec<_>>().join(" "),
            when: When::At(match repeat {
                Repeat::Never if wall <= now_local => return Err(Refusal::Past),
                Repeat::Never => wall,
                repeat => repeat.next(wall, now_local),
            }),
            repeat,
        },
        (None, None) => return Err(Refusal::NoTime),
    };
    draft.text.retain(|c| !c.is_control());
    if draft.text.is_empty() {
        return Err(Refusal::NoText);
    }
    draft.text = draft.text.chars().take(MAX_TEXT).collect();
    Ok(draft)
}

/// The list. Each change needs the time, and local minus UTC at an instant.
#[derive(Default)]
struct Book {
    list: Vec<Reminder>,
    last_id: u64,
    /// From the agenda, not saved.
    events: Vec<Event>,
    /// Start and title of the events that became reminders, to announce each only once.
    told: Vec<(i64, String)>,
    /// Changed since it was written to the disk.
    unsaved: bool,
}

impl Book {
    fn add(&mut self, d: Parsed, now: i64, offset: &dyn Fn(i64) -> i64) -> Result<(), Refusal> {
        if self.list.len() >= MAX_REMINDERS {
            return Err(Refusal::TooMany);
        }
        let (wall, instant) = match d.when {
            When::At(wall) => (wall, None),
            When::In(seconds) => (now + seconds + offset(now + seconds), Some(now + seconds)),
        };
        self.last_id += 1;
        self.list.push(Reminder {
            id: self.last_id,
            text: d.text,
            repeat: d.repeat,
            wall,
            instant,
        });
        self.unsaved = true;
        Ok(())
    }

    /// The events that began become reminders. An event missed while the PC was off only does if
    /// it still goes on.
    fn begin(&mut self, now: i64, offset: &dyn Fn(i64) -> i64) {
        let recent = |start: i64| start > now - TOO_LATE;
        let events = std::mem::take(&mut self.events);
        for e in &events {
            let text: String = e.title.chars().take(MAX_TEXT).collect();
            let going = e.start <= now && recent(e.start) && now < e.over();
            let told = |t: &(i64, String)| t.0 == e.start && t.1 == text;
            if !going || self.list.len() >= MAX_REMINDERS || self.told.iter().any(told) {
                continue;
            }
            self.told.retain(|t| recent(t.0));
            self.told.push((e.start, text.clone()));
            self.last_id += 1;
            self.list.push(Reminder {
                id: self.last_id,
                text,
                repeat: Repeat::Never,
                wall: e.start + offset(e.start),
                instant: Some(e.start),
            });
            self.unsaved = true;
        }
        self.events = events;
    }

    /// When a reminder or an event is due next.
    fn next(&self, now: i64, offset: &dyn Fn(i64) -> i64) -> Option<i64> {
        let reminders = self.list.iter().map(|r| r.due(offset));
        let events = self.events.iter().map(|e| e.start);
        reminders.chain(events).filter(|due| *due > now).min()
    }

    fn remove(&mut self, id: u64) {
        self.list.retain(|r| r.id != id);
        self.unsaved = true;
    }

    fn snooze(&mut self, id: u64, minutes: i64, now: i64) {
        if let Some(r) = self.list.iter_mut().find(|r| r.id == id) {
            r.instant = Some(now + minutes.clamp(1, 24 * 60) * 60);
            self.unsaved = true;
        }
    }

    /// Ticked off: gone, or moved to its next time.
    fn done(&mut self, id: u64, now: i64, offset: &dyn Fn(i64) -> i64) {
        let Some(r) = self.list.iter_mut().find(|r| r.id == id) else {
            return;
        };
        if r.repeat == Repeat::Never {
            return self.remove(id);
        }
        // Ticked off early, the coming time is the one to skip.
        r.wall = r.repeat.next(r.wall, r.wall.max(now + offset(now)));
        r.instant = None;
        self.unsaved = true;
    }

    /// By due time: what rings comes first.
    fn items(&self, now: i64, french: bool, offset: &dyn Fn(i64) -> i64) -> Vec<Item> {
        let mut items: Vec<Item> = self
            .list
            .iter()
            .map(|r| {
                let due = r.due(offset);
                Item {
                    id: r.id,
                    text: r.text.clone(),
                    when: moment(due + offset(due), now + offset(now), french),
                    repeat: r.repeat,
                    due,
                    ringing: due <= now,
                }
            })
            .collect();
        items.sort_by_key(|i| (i.due, i.id));
        items
    }

    fn encode(&self) -> String {
        let list = self.list.iter().map(|r| {
            object([
                ("id", Json::Number(r.id as f64)),
                ("text", r.text.as_str().into()),
                (
                    "repeat",
                    match r.repeat {
                        Repeat::Never => "never",
                        Repeat::Daily => "daily",
                        Repeat::Weekdays => "weekdays",
                        Repeat::Weekly => "weekly",
                    }
                    .into(),
                ),
                ("local", stamp(r.wall).as_str().into()),
                (
                    "instant",
                    r.instant.map_or(Json::Null, |i| Json::Number(i as f64)),
                ),
            ])
        });
        let told = self.told.iter().map(|(at, text)| {
            object([
                ("at", Json::Number(*at as f64)),
                ("text", text.as_str().into()),
            ])
        });
        object([
            ("reminders", Json::Array(list.collect())),
            ("told", Json::Array(told.collect())),
        ])
        .to_string()
    }

    fn decode(bytes: &[u8]) -> Option<Book> {
        let json = parse_json(bytes)?;
        json.get("reminders")?;
        let list = json.list("reminders").iter().map(|r| {
            let whole = |key| {
                r.number(key)
                    .filter(|n| (0.0..1e11).contains(n))
                    .map(|n| n as i64)
            };
            Some(Reminder {
                id: whole("id")? as u64,
                text: r.str("text")?.chars().take(MAX_TEXT).collect(),
                repeat: match r.str("repeat")? {
                    "never" => Repeat::Never,
                    "daily" => Repeat::Daily,
                    "weekdays" => Repeat::Weekdays,
                    "weekly" => Repeat::Weekly,
                    _ => return None,
                },
                wall: read_stamp(r.str("local")?)?,
                instant: whole("instant"),
            })
        });
        let list: Vec<Reminder> = list.take(MAX_REMINDERS).collect::<Option<_>>()?;
        let told = json.list("told").iter();
        let told = told.filter_map(|t| Some((t.number("at")? as i64, t.str("text")?.into())));
        Some(Book {
            events: Vec::new(),
            told: told.collect(),
            last_id: list.iter().map(|r| r.id).max().unwrap_or(0),
            list,
            unsaved: false,
        })
    }
}

/// "2026-12-28 18:30:00", which a person can read in the file.
fn stamp(local: i64) -> String {
    let (y, m, d) = date(local.div_euclid(DAY));
    let s = local.rem_euclid(DAY);
    format!(
        "{y:04}-{m:02}-{d:02} {:02}:{:02}:{:02}",
        s / 3600,
        s / 60 % 60,
        s % 60
    )
}

fn read_stamp(text: &str) -> Option<i64> {
    let mut parts = text.split(['-', ' ', ':']).map(|p| Some(number(p)?.0));
    let mut next = |range: std::ops::Range<i64>| parts.next()?.filter(|n| range.contains(n));
    let day = days(next(1970..10_000)?, next(1..13)?, next(1..32)?);
    Some(day * DAY + next(0..24)? * 3600 + next(0..60)? * 60 + next(0..60)?)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{self, *};
    use crate::when::{self, now, offset, windows_time};
    use crate::{prompt, store};
    use std::path::PathBuf;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{E_FAIL, HANDLE, WAIT_OBJECT_0};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, PCWSTR, Result, w};

    /// Runs until the app ends: a reminder must ring even when the island shows something else.
    pub struct Reminders {
        book: Arc<Mutex<Book>>,
        waker: Waker,
        french: bool,
    }

    impl Reminders {
        /// `notify` runs on the reminders thread after each change, also when one starts to ring.
        pub fn start(notify: impl Fn() + Send + 'static) -> Result<Reminders> {
            Self::start_with(store::path("reminders.json"), notify)
        }

        pub fn start_with(
            path: Option<PathBuf>,
            notify: impl Fn() + Send + 'static,
        ) -> Result<Reminders> {
            let book = Arc::new(Mutex::new(Book::default()));
            let french = when::french();
            let theirs = book.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let ready = |waker| {
                    let _ = tx.send(waker);
                };
                if let Err(e) = run(&theirs, path, french, ready, notify) {
                    crate::log(&format!("reminders stopped: {e}"));
                }
            });
            Ok(Reminders {
                book,
                waker: rx.recv().map_err(|_| Error::from(E_FAIL))?,
                french,
            })
        }

        /// Takes the events of the agenda, each time they are read.
        pub fn events(&self) -> impl Fn(Vec<Event>) + Send + use<> {
            let (book, waker) = (self.book.clone(), self.waker);
            move |events| {
                let mut book = book.lock().unwrap();
                if book.events != events {
                    book.events = events;
                    waker.wake();
                }
            }
        }

        /// By due time, those that ring first.
        pub fn list(&self) -> Vec<Item> {
            let book = self.book.lock().unwrap();
            book.items(now(), self.french, &offset)
        }

        pub fn remove(&self, id: u64) {
            self.book.lock().unwrap().remove(id);
            self.waker.wake();
        }

        pub fn snooze(&self, id: u64, minutes: i64) {
            self.book.lock().unwrap().snooze(id, minutes, now());
            self.waker.wake();
        }

        pub fn done(&self, id: u64) {
            self.book.lock().unwrap().done(id, now(), &offset);
            self.waker.wake();
        }

        /// Opens the box to type a reminder. To be called from a click or a hotkey, or Windows
        /// does not give it the keyboard.
        pub fn prompt(&self) {
            let (book, waker, french) = (self.book.clone(), self.waker, self.french);
            prompt::open(prompt::Kind::Reminder, french, move |form| {
                add(&book, waker, &form.text, Some(form.chosen), form.repeat)
                    .map_err(|r| r.text(french))
            });
        }
    }

    fn add(
        book: &Mutex<Book>,
        waker: Waker,
        line: &str,
        chosen: Option<i64>,
        repeat: Repeat,
    ) -> std::result::Result<(), Refusal> {
        let now = now();
        let draft = draft(line, chosen, repeat, now + offset(now))?;
        book.lock().unwrap().add(draft, now, &offset)?;
        waker.wake();
        Ok(())
    }

    const SNOOZES: [(i64, &str); 3] = [(5, "5 min"), (15, "15 min"), (60, "1 h")];
    const WIDTH: f32 = 372.0;
    const HEIGHT: f32 = 122.0;
    const MARGIN: f32 = 16.0;
    /// A panel that appears under the pointer must not take a click meant for what was there.
    const SETTLE: Duration = Duration::from_millis(500);

    /// The snoozes, then "done".
    fn buttons() -> [Rect; 4] {
        [(82.0, 58.0), (144.0, 58.0), (206.0, 58.0), (272.0, 84.0)].map(|(x, w)| Rect {
            x,
            y: 78.0,
            w,
            h: 30.0,
        })
    }

    fn run(
        shared: &Mutex<Book>,
        mut path: Option<PathBuf>,
        french: bool,
        ready: impl FnOnce(Waker),
        notify: impl Fn(),
    ) -> Result<()> {
        if let Some(p) = &path {
            match store::load(p, Book::decode) {
                Ok(Some(saved)) => *shared.lock().unwrap() = saved,
                Ok(None) if p.with_extension("bad").exists() => {
                    crate::log("reminders: an unreadable file was moved aside");
                }
                Ok(None) => {}
                Err(e) => {
                    crate::log(&format!("reminders: unreadable file, saving is off: {e}"));
                    path = None;
                }
            }
        }
        // Also made for its window: Windows tells windows when the clock is set.
        let mut alert = Panel::new(Options::default())?;
        let waker = Waker::here();
        let timer = Timer::new(waker)?;
        ready(waker);

        let mut ringing: Vec<Item> = Vec::new();
        let mut asked = Instant::now();
        let (mut hover, mut pressed) = (None, None);
        // The panel has to go to the screen in use, above the other windows.
        let mut raise = false;
        loop {
            let (items, next, unsaved) = {
                let mut book = shared.lock().unwrap();
                // The same instant for all, or one that falls due in between would be lost.
                let now = now();
                book.begin(now, &offset);
                let unsaved = std::mem::take(&mut book.unsaved).then(|| book.encode());
                let items = book.items(now, french, &offset);
                (items, book.next(now, &offset), unsaved)
            };
            if let (Some(text), Some(path)) = (unsaved, &path)
                && let Err(e) = store::replace_file(path, text.as_bytes())
            {
                crate::log(&format!("reminders not saved: {e}"));
            }
            timer.set(next)?;
            let new: Vec<Item> = items.into_iter().filter(|i| i.ringing).collect();
            let old = std::mem::replace(&mut ringing, new);
            let key = |i: &Item| (i.id, i.due);
            if ringing.first().map(key) != old.first().map(key) {
                asked = Instant::now();
                pressed = None;
            }
            if ringing
                .iter()
                .any(|i| !old.iter().any(|o| key(o) == key(i)))
            {
                // The sound chosen for reminders in the settings of Windows.
                let sound = w!("Notification.Reminder");
                let _ = unsafe { PlaySoundW(sound, None, SND_ALIAS | SND_ASYNC) };
                raise = true;
            }
            notify();

            let mut changed = false;
            while !changed {
                if let Some(item) = ringing.first() {
                    let shown = show(&mut alert, raise, item, ringing.len(), hover, french)
                        .or_else(|_| {
                            // The graphics driver may have restarted.
                            alert = Panel::new(Options::default())?;
                            show(&mut alert, true, item, ringing.len(), hover, french)
                        });
                    if let Err(e) = shown {
                        crate::log(&format!("reminders: not shown: {e}"));
                    }
                    raise = false;
                } else {
                    alert.hide();
                    hover = None;
                }
                let Some(events) = panel::wait(None) else {
                    return Ok(());
                };
                for (_, input) in events {
                    let hit = |x, y| buttons().iter().position(|b| b.contains(x, y));
                    match input {
                        Input::Wake | Input::Clock => changed = true,
                        Input::Screen => raise = true,
                        Input::Move(x, y) => hover = hit(x, y),
                        Input::Leave => hover = None,
                        Input::Down(x, y) => pressed = hit(x, y),
                        Input::Up(x, y) => {
                            let button = pressed.take().filter(|_| asked.elapsed() > SETTLE);
                            if let (Some(b), Some(item)) = (button, ringing.first())
                                && hit(x, y) == Some(b)
                                && !changed
                            {
                                let mut book = shared.lock().unwrap();
                                match SNOOZES.get(b) {
                                    Some((minutes, _)) => book.snooze(item.id, *minutes, now()),
                                    None => book.done(item.id, now(), &offset),
                                }
                                changed = true;
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }

    fn show(
        alert: &mut Panel,
        raise: bool,
        item: &Item,
        count: usize,
        hover: Option<usize>,
        french: bool,
    ) -> Result<()> {
        if raise {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                let monitor = MonitorFromWindow(GetForegroundWindow(), MONITOR_DEFAULTTOPRIMARY);
                GetMonitorInfoW(monitor, &mut info).ok()?;
            }
            let work = info.rcWork;
            // On that screen first: its scale is only known there.
            alert.place(work.left, work.top, WIDTH, HEIGHT)?;
            let s = alert.scale();
            alert.place(
                work.right - ((WIDTH + MARGIN) * s) as i32,
                work.top + (MARGIN * s) as i32,
                WIDTH,
                HEIGHT,
            )?;
        }
        let title = if now() - item.due < 120 {
            item.when.clone()
        } else if french {
            format!("En retard · {}", item.when)
        } else {
            format!("Late · {}", item.when)
        };
        let queue = if count > 1 {
            format!("1 / {count}")
        } else {
            String::new()
        };
        alert.draw(|c| {
            let area = |x, y, w, h| Rect { x, y, w, h };
            let all = area(0.0, 0.0, c.w, c.h);
            let faint = color(0xffffff, 0.6);
            let small = Text {
                size: 12.0,
                color: faint,
                ..Default::default()
            };
            c.fill(all, 20.0, color(0x101014, 0.96));
            c.outline(all, 20.0, 1.0, color(0xffffff, 0.12));
            c.text(&title, area(16.0, 12.0, 260.0, 18.0), &small);
            let right = Text {
                align: Align::Right,
                ..small
            };
            c.text(&queue, area(276.0, 12.0, 80.0, 18.0), &right);
            let big = Text {
                size: 15.0,
                bold: true,
                wrap: true,
                ..Default::default()
            };
            c.text(&item.text, area(16.0, 32.0, WIDTH - 32.0, 42.0), &big);
            let later = if french { "Reporter" } else { "Snooze" };
            c.text(later, area(16.0, 78.0, 64.0, 30.0), &small);
            let done = if french { "Valider" } else { "Done" };
            let labels = SNOOZES.map(|s| s.1).into_iter().chain([done]);
            for (i, (r, label)) in buttons().into_iter().zip(labels).enumerate() {
                let main = i == SNOOZES.len();
                let light = if hover == Some(i) { 0.22 } else { 0.12 };
                let (back, front) = if main {
                    (color(0xffffff, light + 0.7), BLACK)
                } else {
                    (color(0xffffff, light), WHITE)
                };
                c.fill(r, 15.0, back);
                let style = Text {
                    align: Align::Center,
                    bold: main,
                    color: front,
                    ..Default::default()
                };
                c.text(label, r, &style);
            }
        })?;
        if raise {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            unsafe { SetWindowPos(alert.window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags)? };
        }
        Ok(())
    }

    /// Wakes the thread at an instant. Windows moves it along when the clock is set, and ends it
    /// as soon as the PC is awake again when the instant passed meanwhile.
    struct Timer(HANDLE);

    impl Timer {
        fn new(waker: Waker) -> Result<Timer> {
            // SAFETY: the timer is never closed, so both threads can use it.
            unsafe {
                let access = TIMER_ALL_ACCESS.0;
                let timer = CreateWaitableTimerExW(None, PCWSTR::null(), 0, access)?;
                let address = timer.0 as usize;
                std::thread::spawn(move || {
                    while WaitForSingleObject(HANDLE(address as _), INFINITE) == WAIT_OBJECT_0 {
                        waker.wake();
                    }
                });
                Ok(Timer(timer))
            }
        }

        fn set(&self, instant: Option<i64>) -> Result<()> {
            unsafe {
                match instant {
                    Some(t) => SetWaitableTimer(self.0, &windows_time(t), 0, None, None, false),
                    None => CancelWaitableTimer(self.0),
                }
            }
        }
    }

    /// `--probe-reminders`: a reminder that rings after five seconds, and the box to type others.
    /// The list is a temporary one: the real reminders are neither read nor changed. The log gets
    /// how late each one rang, never its text. Ends after two minutes.
    pub fn probe() -> Result<()> {
        let path = std::env::temp_dir().join(format!("orbit-probe-{}.json", std::process::id()));
        let (tx, rx) = channel();
        let reminders = Reminders::start_with(Some(path.clone()), move || {
            let _ = tx.send(());
        })?;
        let now_utc = now();
        crate::log(&format!(
            "reminders: local time is UTC {:+} min",
            offset(now_utc) / 60
        ));
        let test = Parsed {
            text: "Essai / Test".into(),
            when: When::In(5),
            repeat: Repeat::Never,
        };
        let _ = reminders.book.lock().unwrap().add(test, now_utc, &offset);
        reminders.waker.wake();
        reminders.prompt();
        let end = Instant::now() + Duration::from_secs(120);
        let mut rang = Vec::new();
        while rx
            .recv_timeout(end.saturating_duration_since(Instant::now()))
            .is_ok()
        {
            let list = reminders.list();
            for item in list.iter().filter(|i| i.ringing) {
                if !rang.contains(&(item.id, item.due)) {
                    rang.push((item.id, item.due));
                    crate::log(&format!("reminders: rang {} s late", now() - item.due));
                }
            }
            crate::log(&format!("reminders: {} in the list", list.len()));
        }
        let _ = std::fs::remove_file(path);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::tests::{at, paris};

    /// Monday 28 December 2026, 10:00.
    fn now() -> i64 {
        at(2026, 12, 28, 10, 0)
    }

    fn check(line: &str, text: &str, when: When, repeat: Repeat) {
        let expected = Parsed {
            text: text.into(),
            when,
            repeat,
        };
        assert_eq!(parse(line, now()), Some(expected), "{line}");
    }

    #[test]
    fn lengths() {
        for (line, minutes) in [
            ("dans 20 min pâtes", 20),
            ("dans 20min pâtes", 20),
            ("in 20 minutes pâtes", 20),
            ("dans 1h30 pâtes", 90),
            ("dans 1 h 30 pâtes", 90),
            ("dans 1 h 30 min pâtes", 90),
            ("in 1h 5min pâtes", 65),
            ("dans une heure pâtes", 60),
            ("in an hour, pâtes", 60),
            ("Dans une demi-heure : pâtes", 30),
            ("in half an hour pâtes", 30),
            ("pâtes dans 20 min", 20),
            ("dans 1 jour 2h pâtes", 26 * 60),
        ] {
            check(line, "pâtes", When::In(minutes * 60), Repeat::Never);
        }
    }

    #[test]
    fn times() {
        let today = |h, m| at(2026, 12, 28, h, m);
        let next = |days, h, m| today(h, m) + days * DAY;
        for (line, wall) in [
            ("demain 9h x", next(1, 9, 0)),
            ("demain à 9h30 x", next(1, 9, 30)),
            ("demain 9 h 30 x", next(1, 9, 30)),
            ("9h demain x", next(1, 9, 0)),
            ("tomorrow at 9 x", next(1, 9, 0)),
            ("tomorrow 9pm x", next(1, 21, 0)),
            ("x tomorrow 9:15 am", next(1, 9, 15)),
            ("18:30 x", today(18, 30)),
            ("8:30 x", next(1, 8, 30)),
            ("midi x", today(12, 0)),
            ("minuit x", next(1, 0, 0)),
            ("12am x", next(1, 0, 0)),
            ("demain x", next(1, 9, 0)),
            ("demain matin x", next(1, 9, 0)),
            ("ce soir x", today(20, 0)),
            ("ce soir 8h x", today(20, 0)),
            ("après-demain 8h x", next(2, 8, 0)),
            ("vendredi 14h x", next(4, 14, 0)),
            ("next friday 2pm x", next(4, 14, 0)),
            ("lundi 18h x", today(18, 0)),
            ("lundi 8h x", next(7, 8, 0)),
            ("lundi prochain 8h x", next(7, 8, 0)),
            ("dans 3 jours x", next(3, 10, 0)),
            ("dans 2 jours x", next(2, 10, 0)),
            ("in 2 weeks at 9am x", next(14, 9, 0)),
            ("aujourd\u{2019}hui 11h x", today(11, 0)),
        ] {
            check(line, "x", When::At(wall), Repeat::Never);
        }
    }

    #[test]
    fn repeats() {
        let next = |days, h| at(2026, 12, 28, h, 0) + days * DAY;
        check("chaque jour 8h x", "x", When::At(next(1, 8)), Repeat::Daily);
        check("9am every day x", "x", When::At(next(1, 9)), Repeat::Daily);
        check(
            "en semaine 18h x",
            "x",
            When::At(next(0, 18)),
            Repeat::Weekdays,
        );
        check(
            "every friday 9am x",
            "x",
            When::At(next(4, 9)),
            Repeat::Weekly,
        );
        check(
            "tous les mardis 9h x",
            "x",
            When::At(next(1, 9)),
            Repeat::Weekly,
        );
        // Friday evening, then Monday.
        let friday = at(2027, 1, 1, 18, 0);
        assert_eq!(Repeat::Weekdays.next(friday, friday), friday + 3 * DAY);
        // Missed for a month.
        let late = Repeat::Weekly.next(friday, friday + 30 * DAY);
        assert_eq!(late, friday + 35 * DAY);
    }

    #[test]
    fn no_time() {
        for line in [
            "",
            "pâtes",
            "acheter 3 pommes",
            "3 pommes",
            "appeler midi libre demain peut-être",
            "dans la boîte",
            "dans 99999 min x",
            "dans 9999 semaines x",
            "25h x",
            "9:75 x",
            "9:5 x",
            "13pm x",
            "aujourd'hui 8h x",
            "in",
            "dans 20",
            "à",
            "tous les",
            "chaque",
            "1é x",
            "dans 1é x",
            "dans 1h3 x",
        ] {
            assert_eq!(parse(line, now()), None, "{line}");
        }
        assert!(parse("demain 9h", now()).is_some_and(|p| p.text.is_empty()));
    }

    #[test]
    fn drafts() {
        let six = at(2026, 12, 28, 18, 0);
        let picked = draft("x  y", Some(six), Repeat::Never, now()).unwrap();
        assert_eq!((picked.text.as_str(), picked.when), ("x y", When::At(six)));
        assert_eq!(
            draft("x", Some(now()), Repeat::Never, now()),
            Err(Refusal::Past)
        );
        let daily = draft("x", Some(now()), Repeat::Daily, now()).unwrap();
        assert_eq!(daily.when, When::At(now() + DAY));
        assert_eq!(draft("x", None, Repeat::Never, now()), Err(Refusal::NoTime));
        assert_eq!(
            draft("demain 9h", None, Repeat::Never, now()),
            Err(Refusal::NoText)
        );
        // The line gives the time, the buttons how often: Saturday is no weekday.
        let d = draft("samedi 9h x", None, Repeat::Weekdays, now()).unwrap();
        assert_eq!(d.when, When::At(at(2027, 1, 4, 9, 0)));
    }

    #[test]
    fn life_of_a_reminder() {
        let mut book = Book::default();
        // The evening before the clocks go forward.
        let begun = at(2026, 3, 28, 19, 0);
        let mut add = |line| {
            let d = draft(line, None, Repeat::Never, begun + 3600).unwrap();
            book.add(d, begun, &paris).unwrap();
        };
        add("chaque jour 21h daily");
        add("dans 10 min soon");
        let ids = |b: &Book, now| -> Vec<(u64, bool)> {
            b.items(now, true, &paris)
                .iter()
                .map(|i| (i.id, i.ringing))
                .collect()
        };
        assert_eq!(ids(&book, begun), [(2, false), (1, false)]);
        assert_eq!(ids(&book, begun + 600), [(2, true), (1, false)]);
        book.snooze(2, 5, begun + 600);
        assert_eq!(ids(&book, begun + 899), [(2, false), (1, false)]);
        assert_eq!(ids(&book, begun + 900), [(2, true), (1, false)]);
        book.done(2, begun + 900, &paris);
        assert_eq!(ids(&book, begun + 900), [(1, false)]);
        // Still 21:00 on the clock the next day, 23 hours later.
        let first = book.items(begun, true, &paris)[0].due;
        assert_eq!(first, at(2026, 3, 28, 20, 0));
        book.done(1, first, &paris);
        assert_eq!(
            book.items(first, true, &paris)[0].due,
            at(2026, 3, 29, 19, 0)
        );
        // Off for days: rings once, then waits for the next evening.
        let later = first + 5 * DAY;
        assert_eq!(ids(&book, later), [(1, true)]);
        book.done(1, later, &paris);
        assert_eq!(ids(&book, later), [(1, false)]);

        let copy = Book::decode(book.encode().as_bytes()).unwrap();
        assert_eq!(copy.list, book.list);
        assert_eq!(copy.last_id, 1);
    }

    /// From the file of a calendar to what rings.
    #[test]
    fn events_ring_once_when_they_begin() {
        // Every day at 9:00 in Paris, through the clock change of 29 March, and a whole day.
        let file = "BEGIN:VCALENDAR\r\nBEGIN:VEVENT\r\nUID:a\r\nDTSTART:20260327T080000Z\r\n\
            DURATION:PT30M\r\nSUMMARY:utc\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nUID:b\r\nDTSTART:20260327T090000\r\nDURATION:PT2H\r\n\
            RRULE:FREQ=DAILY\r\nSUMMARY:daily\r\nEND:VEVENT\r\n\
            BEGIN:VEVENT\r\nDTSTART;VALUE=DATE:20260327\r\nSUMMARY:day\r\nEND:VEVENT\r\n\
            END:VCALENDAR\r\n";
        let (from, to) = (at(2026, 3, 26, 0, 0), at(2026, 4, 10, 0, 0));
        let read = || {
            let all = crate::ics::read(file.as_bytes(), from, to, &paris).unwrap();
            let timed = all.events.into_iter().filter(|e| !e.all_day);
            timed.collect::<Vec<_>>()
        };
        let mut book = Book {
            events: read(),
            ..Default::default()
        };
        let rings = |b: &mut Book, now| {
            b.begin(now, &paris);
            let items = b.items(now, true, &paris).into_iter();
            let ringing = items.filter(|i| i.ringing);
            ringing.map(|i| (i.text, i.when)).collect::<Vec<_>>()
        };
        let first = at(2026, 3, 27, 8, 0);
        assert_eq!(rings(&mut book, first - 1), []);
        assert_eq!(book.next(first - 1, &paris), Some(first));
        let mut both = rings(&mut book, first);
        both.sort();
        let said = |text: &str| (text.to_string(), "09:00".to_string());
        assert_eq!(both, [said("daily"), said("utc")]);
        assert!(book.unsaved);

        // Ticked off, then read again, also after a restart: not twice.
        book.done(1, first, &paris);
        book.done(2, first, &paris);
        let mut book = Book::decode(book.encode().as_bytes()).unwrap();
        book.events = read();
        assert_eq!(rings(&mut book, first + 60), []);

        // The day after the clock change: an hour earlier in UTC. The PC wakes up a bit late.
        let third = at(2026, 3, 29, 7, 0);
        assert_eq!(book.next(third - 1, &paris), Some(third));
        assert_eq!(rings(&mut book, third + 1200), [said("daily")]);
        book.snooze(1, 5, third + 1200);
        assert_eq!(rings(&mut book, third + 1260), []);
        assert_eq!(rings(&mut book, third + 1500).len(), 1);
        book.done(1, third + 1500, &paris);

        // Too late to be of use, though it still goes on.
        assert_eq!(rings(&mut book, third + DAY + 3600), []);
        // Taken out of the calendar in time.
        book.events.clear();
        assert_eq!(rings(&mut book, third + 2 * DAY), []);
        assert_eq!(book.next(third, &paris), None);
    }

    #[test]
    fn damaged_files() {
        for bad in [
            "",
            "{}",
            "[]",
            r#"{"reminders":[{}]}"#,
            r#"{"reminders":[{"id":-1,"text":"x","repeat":"never","local":"2026-01-01 09:00:00"}]}"#,
            r#"{"reminders":[{"id":1,"text":"x","repeat":"never","local":"2026-13-01 09:00:00"}]}"#,
            r#"{"reminders":[{"id":1,"text":"x","repeat":"never","local":"2026-01-01"}]}"#,
        ] {
            assert!(Book::decode(bad.as_bytes()).is_none(), "{bad}");
        }
        assert!(Book::decode(br#"{"reminders":[]}"#).is_some());
    }
}
