//! iCalendar (RFC 5545), read only: what a calendar holds between two instants.
//!
//! Files come from the network: every size and every loop here is bounded.

use crate::when::{DAY, date, days, month_length, to_utc, weekday};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// Events given for one calendar.
const MAX_EVENTS: usize = 5000;
/// Periods looked at for all the repetitions of a file, far above any real one.
const MAX_STEPS: u32 = 2_000_000;
/// Longest event, in days.
const MAX_LENGTH: i64 = 3660;
const MAX_TITLE: usize = 300;

#[derive(Clone, Debug, PartialEq)]
pub struct Event {
    pub title: String,
    pub place: String,
    /// Instants, in seconds from 1970. An event of whole days goes from one local midnight to
    /// another.
    pub start: i64,
    pub end: i64,
    pub all_day: bool,
    /// The video meeting, on a known host only.
    pub link: Option<String>,
}

impl Event {
    /// When it is over. One without a length lasts ten minutes.
    pub fn over(&self) -> i64 {
        self.end.max(self.start + 600)
    }
}

#[derive(Debug, PartialEq)]
pub struct Calendar {
    pub name: String,
    pub events: Vec<Event>,
}

struct Property<'a> {
    name: String,
    parameters: Vec<(String, &'a str)>,
    value: &'a str,
}

impl<'a> Property<'a> {
    fn read(line: &'a str) -> Option<Property<'a>> {
        // Separators inside quotes belong to a parameter.
        let mut quoted = false;
        let mut cuts = Vec::new();
        let mut colon = None;
        for (i, c) in line.char_indices() {
            match c {
                '"' => quoted = !quoted,
                ';' if !quoted => cuts.push(i),
                ':' if !quoted => {
                    colon = Some(i);
                    break;
                }
                _ => {}
            }
        }
        let colon = colon?;
        cuts.push(colon);
        let parameters = cuts.windows(2).filter_map(|w| {
            let (key, value) = line[w[0] + 1..w[1]].split_once('=')?;
            Some((key.to_ascii_uppercase(), value.trim_matches('"')))
        });
        Some(Property {
            name: line[..cuts[0]].to_ascii_uppercase(),
            parameters: parameters.collect(),
            value: &line[colon + 1..],
        })
    }

    fn parameter(&self, key: &str) -> Option<&'a str> {
        self.parameters
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| *v)
    }
}

/// What a local time is counted from.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Clock {
    Utc,
    /// The clock of whoever reads.
    Here,
    /// A whole day, for whoever reads.
    Date,
    /// An index in `Zones`.
    Zone(usize),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Stamp {
    local: i64,
    clock: Clock,
}

/// "20261228", "20261228T183000" or "20261228T173000Z": local seconds, UTC?, whole day?
fn read_time(text: &str) -> Option<(i64, bool, bool)> {
    let digits = |from: usize, to: usize| -> Option<i64> {
        let part = text.get(from..to)?;
        part.bytes()
            .all(|b| b.is_ascii_digit())
            .then(|| part.parse().ok())?
    };
    let (year, month, day) = (digits(0, 4)?, digits(4, 6)?, digits(6, 8)?);
    if year < 1 || !(1..=12).contains(&month) || !(1..=month_length(year, month)).contains(&day) {
        return None;
    }
    let midnight = days(year, month, day) * DAY;
    if text.len() == 8 {
        return Some((midnight, false, true));
    }
    let utc = match text.len() {
        15 => false,
        16 if text.ends_with('Z') => true,
        _ => return None,
    };
    let (hour, minute, second) = (digits(9, 11)?, digits(11, 13)?, digits(13, 15)?);
    if !text[8..].starts_with('T') || hour > 23 || minute > 59 || second > 60 {
        return None;
    }
    let time = hour * 3600 + minute * 60 + second.min(59);
    Some((midnight + time, utc, false))
}

/// "PT1H30M", "P1D", "-P2W": seconds.
fn read_duration(text: &str) -> Option<i64> {
    let (sign, text) = match text.strip_prefix('-') {
        Some(rest) => (-1, rest),
        None => (1, text.strip_prefix('+').unwrap_or(text)),
    };
    let mut total = 0;
    let mut n: Option<i64> = None;
    for c in text.strip_prefix('P')?.chars() {
        if let Some(digit) = c.to_digit(10) {
            n = Some((n.unwrap_or(0) * 10 + digit as i64).min(1_000_000));
            continue;
        }
        let unit = match c {
            'T' => continue,
            'W' => 7 * DAY,
            'D' => DAY,
            'H' => 3600,
            'M' => 60,
            'S' => 1,
            _ => return None,
        };
        total += n.take()? * unit;
    }
    Some(sign * total)
}

/// "+0130": seconds.
fn read_offset(text: &str) -> Option<i64> {
    let sign = match text.as_bytes().first()? {
        b'+' => 1,
        b'-' => -1,
        _ => return None,
    };
    let digits = text.get(1..)?;
    if !matches!(digits.len(), 4 | 6) || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let pair = |i: usize| digits.get(i..i + 2).map_or(Ok(0), str::parse::<i64>);
    let seconds = pair(0).ok()? * 3600 + pair(2).ok()? * 60 + pair(4).ok()?;
    (seconds < DAY).then_some(sign * seconds)
}

fn unescape(text: &str) -> String {
    let mut out = String::new();
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        out.push(match c {
            '\\' => match chars.next() {
                Some('n' | 'N') => '\n',
                Some(c) => c,
                None => break,
            },
            c => c,
        });
    }
    out
}

/// One line, of a length fit for a list.
fn title(text: &str) -> String {
    let words: Vec<String> = unescape(text)
        .split_whitespace()
        .map(|w| w.replace(char::is_control, ""))
        .collect();
    words.join(" ").chars().take(MAX_TITLE).collect()
}

#[derive(Clone, Copy, PartialEq)]
enum Frequency {
    Daily,
    Weekly,
    Monthly,
    Yearly,
}

struct Rule {
    frequency: Frequency,
    interval: i64,
    count: Option<u32>,
    /// The last instant, or local time when not marked UTC.
    until: Option<(i64, bool)>,
    /// The number is 2 in "2TU", 0 in "TU". Monday is 0.
    weekdays: Vec<(i64, i64)>,
    month_days: Vec<i64>,
    months: Vec<i64>,
    positions: Vec<i64>,
    week_start: i64,
}

fn read_weekday(text: &str) -> Option<i64> {
    ["MO", "TU", "WE", "TH", "FR", "SA", "SU"]
        .iter()
        .position(|d| *d == text)
        .map(|d| d as i64)
}

impl Rule {
    /// `None` for what no common calendar writes, such as a repetition every hour.
    fn read(text: &str) -> Option<Rule> {
        let mut rule = Rule {
            frequency: Frequency::Daily,
            interval: 1,
            count: None,
            until: None,
            weekdays: Vec::new(),
            month_days: Vec::new(),
            months: Vec::new(),
            positions: Vec::new(),
            week_start: 0,
        };
        let mut known = false;
        let numbers = |value: &str, max: i64| -> Option<Vec<i64>> {
            let read = |n: &str| {
                let n = n.parse::<i64>().ok()?;
                (n != 0 && (-max..=max).contains(&n)).then_some(n)
            };
            value.split(',').map(read).collect()
        };
        let text = text.to_ascii_uppercase();
        for part in text.split(';').filter(|p| !p.is_empty()) {
            let (key, value) = part.split_once('=')?;
            match key {
                "FREQ" => {
                    known = true;
                    rule.frequency = match value {
                        "DAILY" => Frequency::Daily,
                        "WEEKLY" => Frequency::Weekly,
                        "MONTHLY" => Frequency::Monthly,
                        "YEARLY" => Frequency::Yearly,
                        _ => return None,
                    }
                }
                "INTERVAL" => rule.interval = value.parse().ok()?,
                "COUNT" => rule.count = Some(value.parse().ok()?),
                "UNTIL" => {
                    let (local, utc, whole_day) = read_time(value)?;
                    rule.until = Some((local + if whole_day { DAY - 1 } else { 0 }, utc));
                }
                "BYDAY" => {
                    for day in value.split(',') {
                        let split = day.len().checked_sub(2)?;
                        let (nth, name) = (day.get(..split)?, day.get(split..)?);
                        let nth = match nth {
                            "" => 0,
                            nth => *numbers(nth, 53)?.first()?,
                        };
                        rule.weekdays.push((nth, read_weekday(name)?));
                    }
                }
                "BYMONTHDAY" => rule.month_days = numbers(value, 31)?,
                "BYMONTH" => rule.months = numbers(value, 12)?,
                "BYSETPOS" => rule.positions = numbers(value, 366)?,
                "WKST" => rule.week_start = read_weekday(value)?,
                _ => return None,
            }
        }
        // shortcut: "the 20th Monday of the year" is not read, add it if a calendar uses it
        let odd = rule.frequency == Frequency::Yearly
            && !rule.weekdays.is_empty()
            && rule.months.is_empty();
        (known && !odd && (1..=10_000).contains(&rule.interval)).then_some(rule)
    }

    /// The days of a month that `BYMONTHDAY` and `BYDAY` keep.
    fn month(&self, year: i64, month: i64, start_day: i64, out: &mut Vec<i64>) {
        let length = month_length(year, month);
        let first = days(year, month, 1);
        out.extend((1..=length).filter_map(|day| {
            let from_end = day - length - 1;
            let by_date = if self.month_days.is_empty() {
                !self.weekdays.is_empty() || day == start_day
            } else {
                self.month_days.contains(&day) || self.month_days.contains(&from_end)
            };
            let day_number = first + day - 1;
            let by_weekday = self.weekdays.is_empty()
                || self.weekdays.iter().any(|(nth, name)| {
                    weekday(day_number) == *name
                        && (*nth == 0 || *nth == (day + 6) / 7 || *nth == (from_end - 6) / 7)
                });
            (by_date && by_weekday).then_some(day_number)
        }));
    }

    /// Calls `each` with the local start of each time, in order, from the one at `start`, until
    /// it returns false. Times outside of `range`, in local time, may be left out.
    fn expand(
        &self,
        start: i64,
        range: Range<i64>,
        steps: &Cell<u32>,
        utc: &dyn Fn(i64) -> i64,
        each: &mut dyn FnMut(i64) -> bool,
    ) {
        let (first, time) = (start.div_euclid(DAY), start.rem_euclid(DAY));
        let (year, month, start_day) = date(first);
        let week = first - (weekday(first) - self.week_start).rem_euclid(7);
        // A number of times has to be counted from the start; anything else can begin near the range.
        let behind = match self.count {
            None => (range.start.div_euclid(DAY) - first).max(0),
            Some(_) => 0,
        };
        // Days in one period, at least and at most.
        let (least, most) = match self.frequency {
            Frequency::Daily => (1, 1),
            Frequency::Weekly => (7, 7),
            Frequency::Monthly => (28, 31),
            Frequency::Yearly => (365, 366),
        };
        let mut period = (behind / most / self.interval - 1).max(0);
        let mut seen = 0;
        let mut found = Vec::new();
        loop {
            let Some(left) = steps.get().checked_sub(1) else {
                return;
            };
            steps.set(left);
            let step = period * self.interval;
            period += 1;
            // Also ends a rule that never gives anything. A period begins up to a year before
            // the day counted from.
            if first + step * least - 366 > range.end.div_euclid(DAY) {
                return;
            }
            found.clear();
            match self.frequency {
                Frequency::Daily => found.push(first + step),
                Frequency::Weekly if self.weekdays.is_empty() => found.push(first + step * 7),
                Frequency::Weekly => {
                    let days = (0..7).map(|d| week + step * 7 + d);
                    found.extend(days.filter(|d| self.weekdays.iter().any(|w| w.1 == weekday(*d))));
                }
                Frequency::Monthly => {
                    let months = year * 12 + month - 1 + step;
                    let (year, month) = (months.div_euclid(12), months.rem_euclid(12) + 1);
                    self.month(year, month, start_day, &mut found);
                }
                Frequency::Yearly => {
                    for m in 1..=12 {
                        let kept = if !self.months.is_empty() {
                            self.months.contains(&m)
                        } else {
                            m == month || !self.month_days.is_empty()
                        };
                        if kept {
                            self.month(year + step, m, start_day, &mut found);
                        }
                    }
                }
            }
            found.retain(|day| {
                let (_, month, _) = date(*day);
                let in_month = self.months.is_empty() || self.months.contains(&month);
                let daily = self.frequency == Frequency::Daily;
                in_month
                    && (!daily
                        || (self.weekdays.is_empty()
                            || self.weekdays.iter().any(|w| w.1 == weekday(*day)))
                            && (self.month_days.is_empty() || {
                                let (y, m, d) = date(*day);
                                self.month_days.contains(&d)
                                    || self.month_days.contains(&(d - month_length(y, m) - 1))
                            }))
            });
            let count = found.len() as i64;
            for (i, day) in found.iter().enumerate() {
                let i = i as i64;
                let kept = self.positions.is_empty()
                    || self.positions.contains(&(i + 1))
                    || self.positions.contains(&(i - count));
                if !kept || *day < first {
                    continue;
                }
                let local = day * DAY + time;
                let over = self.until.is_some_and(|(until, is_utc)| {
                    (if is_utc { utc(local) } else { local }) > until
                });
                if over || self.count.is_some_and(|count| seen >= count) || !each(local) {
                    return;
                }
                seen += 1;
            }
        }
    }
}

/// The time zones a file describes.
#[derive(Default)]
struct Zones {
    names: HashMap<String, usize>,
    /// For each: the instants where the offset changes, with the offsets before and after.
    changes: Vec<Vec<(i64, i64, i64)>>,
}

impl Zones {
    fn offset(&self, zone: usize, utc: i64) -> i64 {
        let changes = &self.changes[zone];
        match changes.partition_point(|c| c.0 <= utc) {
            0 => changes.first().map_or(0, |c| c.1),
            n => changes[n - 1].2,
        }
    }
}

/// A part of a file between BEGIN and END.
#[derive(Default)]
struct Block<'a> {
    name: &'a str,
    properties: Vec<Property<'a>>,
    blocks: Vec<Block<'a>>,
}

impl<'a> Block<'a> {
    fn get(&self, name: &str) -> Option<&Property<'a>> {
        self.properties.iter().find(|p| p.name == name)
    }

    fn all<'b>(&'b self, name: &'b str) -> impl Iterator<Item = &'b Property<'a>> {
        self.properties.iter().filter(move |p| p.name == name)
    }

    fn text(&self, name: &str) -> String {
        self.get(name).map_or_else(String::new, |p| title(p.value))
    }
}

/// The lines, with those cut in several pieces put back together. The cut may be in the middle
/// of a character, so this comes before reading the bytes as text.
fn unfold(bytes: &[u8]) -> String {
    let bytes = bytes.strip_prefix(b"\xef\xbb\xbf").unwrap_or(bytes);
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    for line in bytes.split(|b| *b == b'\n') {
        let line = line.strip_suffix(b"\r").unwrap_or(line);
        match line.first() {
            Some(b' ' | b'\t') => out.extend(&line[1..]),
            _ => {
                out.push(b'\n');
                out.extend(line);
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// The calendars of a file, or `None` if it holds none.
fn blocks(text: &str) -> Option<Vec<Block<'_>>> {
    let mut open: Vec<Block> = Vec::new();
    let mut calendars = Vec::new();
    for line in text.lines() {
        let Some(property) = Property::read(line) else {
            continue;
        };
        match property.name.as_str() {
            // Real files stop at three levels.
            "BEGIN" if open.len() >= 16 => return None,
            "BEGIN" => open.push(Block {
                name: property.value.trim(),
                ..Default::default()
            }),
            "END" => {
                let Some(done) = open.pop() else { continue };
                match open.last_mut() {
                    Some(parent) => parent.blocks.push(done),
                    None if done.name.eq_ignore_ascii_case("VCALENDAR") => calendars.push(done),
                    None => {}
                }
            }
            _ => {
                if let Some(block) = open.last_mut() {
                    block.properties.push(property);
                }
            }
        }
    }
    (!calendars.is_empty()).then_some(calendars)
}

/// Reads a file, for the events between the instants `from` and `to`. `here` gives local minus
/// UTC at an instant, for whoever reads. `None` when this is no calendar.
pub fn read(bytes: &[u8], from: i64, to: i64, here: &dyn Fn(i64) -> i64) -> Option<Calendar> {
    let text = unfold(bytes);
    let calendars = blocks(&text)?;
    let mut reader = Reader {
        zones: Zones::default(),
        from,
        to,
        here,
        steps: Cell::new(MAX_STEPS),
    };
    let mut events = Vec::new();
    for calendar in &calendars {
        for block in calendar.blocks.iter() {
            if block.name.eq_ignore_ascii_case("VTIMEZONE") {
                reader.zone(block);
            }
        }
        let list: Vec<&Block> = calendar
            .blocks
            .iter()
            .filter(|b| b.name.eq_ignore_ascii_case("VEVENT"))
            .collect();
        // The times of a series that have an entry of their own.
        let mut moved: HashMap<&str, Vec<Stamp>> = HashMap::new();
        for event in &list {
            if let Some(original) = event.get("RECURRENCE-ID")
                && let Some(uid) = event.get("UID")
            {
                let stamps = reader.stamps(original);
                moved.entry(uid.value).or_default().extend(stamps);
            }
        }
        for event in &list {
            reader.event(event, &moved, &mut events);
        }
    }
    events.sort_by_key(|e| (e.start, e.end));
    Some(Calendar {
        name: calendars[0].text("X-WR-CALNAME"),
        events,
    })
}

struct Reader<'a> {
    zones: Zones,
    from: i64,
    to: i64,
    here: &'a dyn Fn(i64) -> i64,
    steps: Cell<u32>,
}

impl Reader<'_> {
    fn zone(&mut self, block: &Block) {
        let Some(name) = block.get("TZID") else {
            return;
        };
        let mut changes = Vec::new();
        for part in &block.blocks {
            let read = |name| read_offset(part.get(name)?.value.trim());
            let (Some(before), Some(after)) = (read("TZOFFSETFROM"), read("TZOFFSETTO")) else {
                continue;
            };
            let Some((start, _, _)) = part.get("DTSTART").and_then(|p| read_time(p.value.trim()))
            else {
                continue;
            };
            let mut add = |local: i64| {
                changes.push((local - before, before, after));
                local < self.to + DAY
            };
            add(start);
            for dates in part.all("RDATE") {
                for (local, _, _) in dates.value.split(',').filter_map(read_time) {
                    add(local);
                }
            }
            if let Some(rule) = part.get("RRULE").and_then(|p| Rule::read(p.value.trim())) {
                rule.expand(
                    start,
                    i64::MIN..self.to + DAY,
                    &self.steps,
                    &|l| l - before,
                    &mut add,
                );
            }
        }
        if changes.is_empty() {
            return;
        }
        changes.sort_unstable();
        self.zones.names.insert(
            name.value.trim_matches('"').into(),
            self.zones.changes.len(),
        );
        self.zones.changes.push(changes);
    }

    fn utc(&self, stamp: Stamp) -> i64 {
        match stamp.clock {
            Clock::Utc => stamp.local,
            Clock::Here | Clock::Date => to_utc(stamp.local, self.here),
            Clock::Zone(zone) => to_utc(stamp.local, &|utc| self.zones.offset(zone, utc)),
        }
    }

    /// The times of a property, which may be a list.
    fn stamps(&self, property: &Property) -> Vec<Stamp> {
        let zone = property.parameter("TZID");
        let read = |text: &str| {
            // A period: only its start matters here.
            let text = text.trim().split('/').next()?;
            let (local, utc, whole_day) = read_time(text)?;
            let clock = if whole_day {
                Clock::Date
            } else if utc {
                Clock::Utc
            } else if let Some(zone) = zone {
                match self.zones.names.get(zone) {
                    Some(zone) => Clock::Zone(*zone),
                    None if ["UTC", "Etc/UTC", "GMT"].contains(&zone) => Clock::Utc,
                    // shortcut: a zone the file names but does not describe, against the norm, is
                    // read as the zone of the PC; ask Windows (ICU) if real files do that
                    None => Clock::Here,
                }
            } else {
                Clock::Here
            };
            Some(Stamp { local, clock })
        };
        property.value.split(',').filter_map(read).collect()
    }

    fn event(&self, block: &Block, moved: &HashMap<&str, Vec<Stamp>>, out: &mut Vec<Event>) {
        let cancelled = block
            .get("STATUS")
            .is_some_and(|p| p.value.trim().eq_ignore_ascii_case("CANCELLED"));
        let time = |name| self.stamps(block.get(name)?).into_iter().next();
        let Some(start) = time("DTSTART").filter(|_| !cancelled) else {
            return;
        };
        let all_day = start.clock == Clock::Date;
        let length = if let Some(end) = time("DTEND") {
            if all_day {
                end.local - start.local
            } else {
                self.utc(end) - self.utc(start)
            }
        } else if let Some(length) = block.get("DURATION") {
            read_duration(length.value.trim()).unwrap_or(0)
        } else {
            0
        };
        let shortest = if all_day { DAY } else { 0 };
        let length = length.clamp(shortest, MAX_LENGTH * DAY);

        // Times that are not part of the series: taken out, or listed by an entry of their own.
        let mut skipped: Vec<Stamp> = block.all("EXDATE").flat_map(|p| self.stamps(p)).collect();
        let is_moved = block.get("RECURRENCE-ID").is_some();
        if !is_moved && let Some(stamps) = block.get("UID").and_then(|uid| moved.get(uid.value)) {
            skipped.extend(stamps);
        }
        let skipped_days: HashSet<i64> = skipped
            .iter()
            .filter(|s| s.clock == Clock::Date)
            .map(|s| s.local.div_euclid(DAY))
            .collect();
        let skipped_times: HashSet<i64> = skipped
            .iter()
            .filter(|s| s.clock != Clock::Date)
            .map(|s| self.utc(*s))
            .collect();

        let mut starts: Vec<Stamp> = Vec::new();
        let mut each = |local: i64| {
            let stamp = Stamp { local, ..start };
            let begin = self.utc(stamp);
            let end = begin + length;
            // A whole day may end an hour later than counted.
            if end + 3600 >= self.from && begin < self.to {
                starts.push(stamp);
            }
            begin < self.to && starts.len() < MAX_EVENTS
        };
        let rule = block.get("RRULE").filter(|_| !is_moved);
        match rule.and_then(|p| Rule::read(p.value.trim())) {
            // An offset is less than a day, on both sides.
            Some(rule) => {
                let from = self.from - length - 2 * DAY;
                let utc = |local| self.utc(Stamp { local, ..start });
                rule.expand(
                    start.local,
                    from..self.to + DAY,
                    &self.steps,
                    &utc,
                    &mut each,
                );
            }
            None => {
                each(start.local);
            }
        }
        for extra in block.all("RDATE").flat_map(|p| self.stamps(p)) {
            // Kept in the clock of the event.
            let begin = self.utc(extra);
            if begin + length >= self.from && begin < self.to && starts.len() < MAX_EVENTS {
                starts.push(extra);
            }
        }

        let link = if starts.is_empty() {
            None
        } else {
            meeting(block)
        };
        for stamp in starts {
            let begin = self.utc(stamp);
            if skipped_times.contains(&begin)
                || skipped_days.contains(&stamp.local.div_euclid(DAY))
                || out.len() >= MAX_EVENTS
            {
                continue;
            }
            let end = if all_day {
                self.utc(Stamp {
                    local: stamp.local + length,
                    ..stamp
                })
            } else {
                begin + length
            };
            if end > self.from || begin >= self.from {
                out.push(Event {
                    title: block.text("SUMMARY"),
                    place: block.text("LOCATION"),
                    start: begin,
                    end,
                    all_day,
                    link: link.clone(),
                });
            }
        }
    }
}

/// The first link to a video meeting, where calendars put them.
fn meeting(event: &Block) -> Option<String> {
    [
        "X-GOOGLE-CONFERENCE",
        "X-MICROSOFT-SKYPETEAMSMEETINGURL",
        "URL",
        "LOCATION",
        "DESCRIPTION",
        "X-ALT-DESC",
    ]
    .iter()
    .find_map(|name| find_link(&unescape(event.get(name)?.value)))
}

fn find_link(text: &str) -> Option<String> {
    text.match_indices("https://").find_map(|(at, _)| {
        let link = &text[at..];
        // Whatever cannot be in an address ends it: only plain ASCII is kept.
        let end = link
            .find(|c: char| !c.is_ascii_graphic() || "\"'<>()[]{}|\\^`,".contains(c))
            .unwrap_or(link.len());
        let link = link[..end]
            .trim_end_matches(['.', ';', ':', '!', '?'])
            .replace("&amp;", "&");
        is_meeting(&link).then_some(link)
    })
}

/// Only an address that joins a meeting on a host we know: the button must never open anything
/// else that a stranger put in an invitation.
pub fn is_meeting(link: &str) -> bool {
    let Some(rest) = link.strip_prefix("https://").filter(|l| l.len() < 2000) else {
        return false;
    };
    let clean = |c: char| c.is_ascii_graphic() && !"\"'<>\\^`{}|".contains(c);
    let (host, path) = rest.split_once('/').unwrap_or((rest, ""));
    let host = host.to_ascii_lowercase();
    let begins = |starts: &[&str]| {
        starts
            .iter()
            .any(|s| path.strip_prefix(s).is_some_and(|rest| !rest.is_empty()))
    };
    link.chars().all(clean)
        && match host.as_str() {
            // "abc-defg-hij"
            "meet.google.com" => {
                begins(&["lookup/"])
                    || path.split(['?', '/']).next().is_some_and(|code| {
                        code.len() >= 10
                            && code.bytes().all(|b| b.is_ascii_lowercase() || b == b'-')
                    })
            }
            "teams.microsoft.com" | "teams.live.com" | "teams.cloud.microsoft" => {
                begins(&["l/meetup-join/", "meet/"])
            }
            // The rest of the name is a region or a company: no other character can be in it.
            host => {
                let name = |c: char| c.is_ascii_alphanumeric() || c == '-' || c == '.';
                (host == "zoom.us" || host.ends_with(".zoom.us"))
                    && host.chars().all(name)
                    && begins(&["j/", "my/", "w/", "s/"])
            }
        }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::tests::{at, paris};

    const PARIS: &str = "BEGIN:VTIMEZONE\r\nTZID:Europe/Paris\r\n\
        BEGIN:DAYLIGHT\r\nTZOFFSETFROM:+0100\r\nTZOFFSETTO:+0200\r\nDTSTART:19700329T020000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=3;BYDAY=-1SU\r\nEND:DAYLIGHT\r\n\
        BEGIN:STANDARD\r\nTZOFFSETFROM:+0200\r\nTZOFFSETTO:+0100\r\nDTSTART:19701025T030000\r\n\
        RRULE:FREQ=YEARLY;BYMONTH=10;BYDAY=-1SU\r\nEND:STANDARD\r\nEND:VTIMEZONE\r\n\
        BEGIN:VTIMEZONE\r\nTZID:Eastern Standard Time\r\n\
        BEGIN:STANDARD\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0400\r\nTZOFFSETTO:-0500\r\n\
        RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=1SU;BYMONTH=11\r\nEND:STANDARD\r\n\
        BEGIN:DAYLIGHT\r\nDTSTART:16010101T020000\r\nTZOFFSETFROM:-0500\r\nTZOFFSETTO:-0400\r\n\
        RRULE:FREQ=YEARLY;INTERVAL=1;BYDAY=2SU;BYMONTH=3\r\nEND:DAYLIGHT\r\nEND:VTIMEZONE\r\n";

    fn file(events: &[&str]) -> String {
        let events: String = events
            .iter()
            .map(|e| format!("BEGIN:VEVENT\r\nSUMMARY:x\r\n{e}\r\nEND:VEVENT\r\n"))
            .collect();
        format!("BEGIN:VCALENDAR\r\nVERSION:2.0\r\n{PARIS}{events}END:VCALENDAR\r\n")
    }

    /// The local days of 2026 on which the events start, as (month, day).
    fn starts(events: &[&str]) -> Vec<(i64, i64)> {
        let text = file(events);
        let (from, to) = (at(2025, 12, 31, 23, 0), at(2026, 12, 31, 23, 0));
        let calendar = read(text.as_bytes(), from, to, &paris).unwrap();
        let day = |e: &Event| date((e.start + paris(e.start)).div_euclid(DAY));
        calendar
            .events
            .iter()
            .map(|e| (day(e).1, day(e).2))
            .collect()
    }

    fn one(event: &str) -> Event {
        let text = file(&[event]);
        let (from, to) = (at(2026, 1, 1, 0, 0), at(2027, 1, 1, 0, 0));
        let mut calendar = read(text.as_bytes(), from, to, &paris).unwrap();
        assert_eq!(calendar.events.len(), 1, "{event}");
        calendar.events.remove(0)
    }

    #[test]
    fn clocks() {
        for (event, start, end) in [
            (
                "DTSTART;TZID=Europe/Paris:20260705T090000\r\nDTEND;TZID=Europe/Paris:20260705T100000",
                at(2026, 7, 5, 7, 0),
                at(2026, 7, 5, 8, 0),
            ),
            (
                "DTSTART;TZID=\"Europe/Paris\":20260105T090000\r\nDURATION:PT1H30M",
                at(2026, 1, 5, 8, 0),
                at(2026, 1, 5, 9, 30),
            ),
            // Between the changes of the two continents.
            (
                "DTSTART;TZID=Eastern Standard Time:20260316T090000",
                at(2026, 3, 16, 13, 0),
                at(2026, 3, 16, 13, 0),
            ),
            (
                "DTSTART:20260705T090000Z\r\nDTEND:20260705T080000Z",
                at(2026, 7, 5, 9, 0),
                at(2026, 7, 5, 9, 0),
            ),
            (
                "DTSTART:20260705T090000",
                at(2026, 7, 5, 7, 0),
                at(2026, 7, 5, 7, 0),
            ),
        ] {
            let e = one(event);
            assert_eq!((e.start, e.end, e.all_day), (start, end, false), "{event}");
        }
        // The day of the change has 23 hours.
        let e = one("DTSTART;VALUE=DATE:20260329\r\nDTEND;VALUE=DATE:20260330");
        assert!(e.all_day);
        assert_eq!(e.start, at(2026, 3, 28, 23, 0));
        assert_eq!(e.end, at(2026, 3, 29, 22, 0));
        let e = one("DTSTART;VALUE=DATE:20260105");
        assert_eq!(e.end - e.start, DAY);
    }

    #[test]
    fn repetitions() {
        let rule = |start: &str, rule: &str| {
            starts(&[&format!(
                "DTSTART;TZID=Europe/Paris:{start}T090000\r\nRRULE:{rule}"
            )])
        };
        let first = |start, r, n| rule(start, r).into_iter().take(n).collect::<Vec<_>>();
        assert_eq!(
            rule("20260105", "FREQ=DAILY;INTERVAL=2;COUNT=3"),
            [(1, 5), (1, 7), (1, 9)]
        );
        assert_eq!(rule("20200101", "FREQ=DAILY").len(), 365);
        assert_eq!(
            rule("20260105", "FREQ=DAILY;UNTIL=20260107T080000Z"),
            [(1, 5), (1, 6), (1, 7)]
        );
        assert_eq!(
            rule("20260105", "FREQ=DAILY;UNTIL=20260106"),
            [(1, 5), (1, 6)]
        );
        // From a Wednesday, two weeks apart.
        assert_eq!(
            first("20260107", "FREQ=WEEKLY;INTERVAL=2;BYDAY=MO,WE", 4),
            [(1, 7), (1, 19), (1, 21), (2, 2)]
        );
        // Begun long before, in the same weeks: 7 January 2026 is 6 weeks after 26 November 2025.
        assert_eq!(
            first("20251126", "FREQ=WEEKLY;INTERVAL=2;BYDAY=WE", 2),
            [(1, 7), (1, 21)]
        );
        assert_eq!(first("20250102", "FREQ=WEEKLY", 2), [(1, 1), (1, 8)]);
        // The norm's own example: the week start changes the result.
        assert_eq!(
            rule(
                "20260804",
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=MO"
            ),
            [(8, 4), (8, 9), (8, 18), (8, 23)]
        );
        assert_eq!(
            rule(
                "20260804",
                "FREQ=WEEKLY;INTERVAL=2;COUNT=4;BYDAY=TU,SU;WKST=SU"
            ),
            [(8, 4), (8, 16), (8, 18), (8, 30)]
        );
        // Months without a 31st are passed over.
        assert_eq!(
            first("20260131", "FREQ=MONTHLY", 3),
            [(1, 31), (3, 31), (5, 31)]
        );
        assert_eq!(
            first("20250909", "FREQ=MONTHLY;BYDAY=2TU", 3),
            [(1, 13), (2, 10), (3, 10)]
        );
        assert_eq!(
            first("20250930", "FREQ=MONTHLY;BYMONTHDAY=-1", 2),
            [(1, 31), (2, 28)]
        );
        // Last working day.
        assert_eq!(
            first(
                "20250930",
                "FREQ=MONTHLY;BYDAY=MO,TU,WE,TH,FR;BYSETPOS=-1",
                2
            ),
            [(1, 30), (2, 27)]
        );
        assert_eq!(rule("19900714", "FREQ=YEARLY"), [(7, 14)]);
        assert_eq!(
            rule("20251127", "FREQ=YEARLY;BYMONTH=11;BYDAY=4TH"),
            [(11, 26)]
        );
        assert_eq!(rule("20240229", "FREQ=YEARLY"), []);
        assert_eq!(rule("20200101", "FREQ=DAILY;COUNT=10"), []);
        // Not read: the first time is still shown.
        assert_eq!(rule("20260105", "FREQ=HOURLY"), [(1, 5)]);
    }

    #[test]
    fn the_clock_stays_through_the_change() {
        let text = file(&["DTSTART;TZID=Europe/Paris:20260327T090000\r\nRRULE:FREQ=DAILY;COUNT=4"]);
        let calendar = read(text.as_bytes(), 0, at(2027, 1, 1, 0, 0), &paris).unwrap();
        let hours: Vec<i64> = calendar
            .events
            .iter()
            .map(|e| e.start / 3600 % 24)
            .collect();
        assert_eq!(hours, [8, 8, 7, 7]);
    }

    #[test]
    fn exceptions() {
        let series =
            "UID:a\r\nDTSTART;TZID=Europe/Paris:20260105T090000\r\nRRULE:FREQ=DAILY;COUNT=5";
        assert_eq!(
            starts(&[&format!(
                "{series}\r\nEXDATE;TZID=Europe/Paris:20260106T090000,20260107T090000"
            )]),
            [(1, 5), (1, 8), (1, 9)]
        );
        assert_eq!(
            starts(&[&format!(
                "{series}\r\nEXDATE:20260106T080000Z\r\nEXDATE;VALUE=DATE:20260107"
            )]),
            [(1, 5), (1, 8), (1, 9)]
        );
        // One moved to the 20th, one cancelled, and another event left alone.
        assert_eq!(
            starts(&[
                "UID:a\r\nRECURRENCE-ID;TZID=Europe/Paris:20260106T090000\r\nDTSTART:20260120T080000Z",
                series,
                "UID:a\r\nRECURRENCE-ID:20260107T080000Z\r\nSTATUS:CANCELLED\r\nDTSTART:20260107T080000Z",
                "UID:b\r\nDTSTART;TZID=Europe/Paris:20260106T090000",
            ]),
            [(1, 5), (1, 6), (1, 8), (1, 9), (1, 20)]
        );
        assert_eq!(
            starts(&["DTSTART:20260105T080000Z\r\nSTATUS:CANCELLED"]),
            []
        );
    }

    #[test]
    fn long_events_around_the_window() {
        let text = file(&[
            "DTSTART;VALUE=DATE:20260101\r\nDTEND;VALUE=DATE:20260110",
            "DTSTART:20260104T220000Z\r\nDTEND:20260105T080000Z",
            "DTSTART:20260104T220000Z\r\nDTEND:20260105T000000Z",
            "DTSTART:20260106T000000Z",
        ]);
        let (from, to) = (at(2026, 1, 5, 0, 0), at(2026, 1, 6, 0, 0));
        let calendar = read(text.as_bytes(), from, to, &paris).unwrap();
        assert_eq!(calendar.events.len(), 2);
    }

    #[test]
    fn texts() {
        let e = one(
            "LOCATION:Salle 1\\, étage 2\\nBât. \r\n B\r\nDTSTART:20260105T080000Z\r\nBEGIN:VALARM\r\nDTSTART:20250105T080000Z\r\nEND:VALARM",
        );
        assert_eq!(e.place, "Salle 1, étage 2 Bât. B");
        // Cut in the middle of "é".
        let mut bytes = b"\xef\xbb\xbfBEGIN:VCALENDAR\nX-WR-CALNAME:\xc3".to_vec();
        bytes.extend(b"\n \xa9t\xc3\xa9\nEND:VCALENDAR");
        let calendar = read(&bytes, 0, 1, &paris).unwrap();
        assert_eq!((calendar.name.as_str(), calendar.events.len()), ("été", 0));
    }

    #[test]
    fn meetings() {
        for (text, link) in [
            (
                "Rejoindre : https://meet.google.com/abc-defg-hij.",
                "https://meet.google.com/abc-defg-hij",
            ),
            (
                "<a href=\"https://teams.microsoft.com/l/meetup-join/19%3ax/0?a=1&amp;b=2\">",
                "https://teams.microsoft.com/l/meetup-join/19%3ax/0?a=1&b=2",
            ),
            (
                "https://example.com/ (https://us02web.zoom.us/j/123?pwd=a)",
                "https://us02web.zoom.us/j/123?pwd=a",
            ),
        ] {
            assert_eq!(find_link(text).as_deref(), Some(link));
        }
        for bad in [
            "http://meet.google.com/abc-defg-hij",
            "https://meet.google.com.evil.com/abc-defg-hij",
            "https://meet.google.com@evil.com/abc-defg-hij",
            "https://meet.google.com:444/abc-defg-hij",
            "https://meet.google.com/",
            "https://evil.com/https://meet.google.com",
            "https://evil.com?.zoom.us/j/1",
            "https://evil.com#.zoom.us/j/1",
            "https://evil.com\\.zoom.us/j/1",
            "https://evilzoom.us/j/1",
            "https://zoom.us/download",
            "https://teams.microsoft.com/meetingOptions/?x",
            "https://zoom.us/j/1 2",
            "https://zoom.us/j/é",
            "https://",
        ] {
            assert!(!is_meeting(bad), "{bad}");
        }
        let e = one(
            "DTSTART:20260105T080000Z\r\nX-GOOGLE-CONFERENCE:https://meet.google.com/abc-defg-hij",
        );
        assert!(e.link.is_some());
    }

    #[test]
    fn hostile_files() {
        let far = (at(2026, 1, 1, 0, 0), at(2026, 3, 1, 0, 0));
        let read = |text: &str| read(text.as_bytes(), far.0, far.1, &paris);
        assert!(read("").is_none());
        assert!(read("<!DOCTYPE html><html>").is_none());
        assert!(read("END:VCALENDAR\nBEGIN:VCALENDAR").is_none());
        assert!(read(&"BEGIN:VCALENDAR\n".repeat(100_000)).is_none());
        // Rules that never end, or never give anything.
        let begun = std::time::Instant::now();
        for rule in [
            "FREQ=DAILY;COUNT=4294967295",
            "FREQ=MONTHLY;BYMONTHDAY=31;BYMONTH=2",
            "FREQ=DAILY;INTERVAL=10000;BYMONTHDAY=31;BYMONTH=2",
            "FREQ=YEARLY;BYDAY=53MO;BYMONTH=2",
            "FREQ=DAILY;INTERVAL=0",
            "FREQ=DAILY;INTERVAL=99999999999999999999",
            "FREQ=WEEKLY;BYDAY=é",
            "FREQ=WEEKLY;BYDAY=",
            "FREQ=MONTHLY;BYSETPOS=0",
            "FREQ",
            "",
        ] {
            let event = format!("DTSTART:00010101T080000Z\r\nRRULE:{rule}");
            read(&file(&[event.as_str(); 50])).unwrap();
        }
        assert!(begun.elapsed().as_secs() < 60);
        for start in [
            "99991231T235959Z",
            "00000101T000000Z",
            "20260230",
            "2026é101",
            "20260105T080",
            "20260105T2500",
        ] {
            let event = format!("DTSTART:{start}\r\nDTEND:99991231T235959Z\r\nRRULE:FREQ=YEARLY");
            read(&file(&[&event])).unwrap();
        }
        // Every beginning of a real file.
        let whole = file(&[
            "DTSTART;TZID=Europe/Paris:20260105T090000\r\nDURATION:P1DT2H\r\nRRULE:FREQ=WEEKLY;BYDAY=MO",
        ]);
        for n in 0..whole.len() {
            read(&whole[..n]);
        }
        assert_eq!(read_duration("P99999999999999W"), Some(1_000_000 * 7 * DAY));
        assert_eq!(read_duration("P"), Some(0));
        assert_eq!(read_duration("PXH"), None);
        assert_eq!(read_offset("+é1"), None);
        assert_eq!(read_offset("-0330"), Some(-12_600));
    }
}
