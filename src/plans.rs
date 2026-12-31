//! How much of the plans of Claude and Codex is used, from what both leave on this PC.
//!
//! Codex writes its limits next to the tokens, in its sessions. Claude Code only writes the
//! tokens: it gives its limits to a status line, which is `orbit.exe --claude-limits` once the user
//! turns it on (see `agents::connect_limits`). For a ring, which the user chooses, we also ask its
//! `/usage` command, which costs no token and needs no terminal left open. Only numbers, times and hashes of ids are kept.

use crate::json::{Json, object, parse_json};
use crate::widgets::{Card, Row, Size, t, time};
use std::collections::HashMap;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const HOUR: f64 = 3600.0;
const FIVE_HOURS: u32 = 300;
const WEEK: u32 = 7 * 24 * 60;
/// Longer than a day, even the one when the clocks go back.
const KEPT: f64 = 30.0 * HOUR;
/// A figure older than this says its age.
const STALE: f64 = 900.0;
const MAX_LINE: u64 = 4 << 20;
/// Of a file, the first time.
// shortcut: older lines of a larger file are not counted, search the start of the day in it if one
// session writes more than that in a day
const MAX_FIRST: u64 = 512 << 20;
const MAX_FILES: usize = 1000;
const MAX_ENTRIES: usize = 100_000;
const MAX_USES: usize = 100_000;
const MAX_STATUS: u64 = 1 << 20;
const FILE: &str = "claude-limits.json";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Plan {
    Claude,
    Codex,
}

/// One limit: so many percent of what is allowed in so many minutes.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Window {
    minutes: u32,
    used: f64,
    /// Seconds from 1970, like all times here.
    resets: Option<f64>,
}

impl Window {
    fn new(minutes: f64, used: f64, resets: Option<f64>) -> Option<Window> {
        let known = (1.0..=600_000.0).contains(&minutes) && used.is_finite();
        known.then(|| Window {
            minutes: minutes as u32,
            used: used.clamp(0.0, 100.0),
            resets: resets.filter(|r| (0.0..1e11).contains(r)),
        })
    }

    /// Once it started again, nothing is used until told otherwise.
    fn at(self, now: f64) -> Window {
        match self.resets {
            Some(t) if t <= now => Window {
                used: 0.0,
                resets: None,
                ..self
            },
            _ => self,
        }
    }

    fn label(&self, short: bool, fr: bool) -> String {
        match self.minutes {
            WEEK if !short => t(fr, "Semaine", "Week").into(),
            m if m < 60 => format!("{m} min"),
            m if m < 24 * 60 => format!("{} h", m / 60),
            m => format!("{} {}", m / (24 * 60), t(fr, "j", "d")),
        }
    }

    fn percent(&self) -> String {
        format!("{:.0} %", self.used)
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Limits {
    /// When they were told.
    seen: f64,
    /// The shortest first.
    windows: Vec<Window>,
}

/// What a widget shows: a word kept in its settings, the window drawn as a ring, or `None` for the
/// list, then its name.
pub const LOOKS: [(&str, Option<u32>, &str, &str); 3] = [
    ("", None, "Liste", "List"),
    (
        "ring-5h",
        Some(FIVE_HOURS),
        "Rond, 5 heures",
        "Ring, 5 hours",
    ),
    ("ring-week", Some(WEEK), "Rond, semaine", "Ring, week"),
];

/// Where a word stands in `LOOKS`: the list for one that is not known.
pub fn look(word: &str) -> usize {
    LOOKS.iter().position(|l| l.0 == word).unwrap_or(0)
}

/// Blue while there is room, orange when it gets short, red with 15 % left.
fn tone(used: f64) -> u32 {
    match used {
        85.0.. => 0xff453a,
        60.0.. => 0xff9e0a,
        _ => 0x66a6ff,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Missing {
    Program,
    /// The login of the desktop app is not given to others.
    Login,
    Answer,
}

/// What a widget needs.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Figures {
    limits: Option<Limits>,
    /// Why Claude Code told no limit when asked.
    missing: Option<Missing>,
    /// Tokens of the last five hours, and since midnight. `None` without any file of the agent.
    tokens: Option<(u64, u64)>,
}

/// `2026-12-28T12:33:59.797Z`, always in UTC in these files.
fn read_time(text: &str) -> Option<f64> {
    let n = |at: std::ops::Range<usize>| text.get(at)?.parse::<u32>().ok().map(i64::from);
    let (year, month, day) = (n(0..4)?, n(5..7)?, n(8..10)?);
    let (h, m, s) = (n(11..13)?, n(14..16)?, n(17..19)?);
    if !(1..=12).contains(&month) || !(1..=31).contains(&day) || h > 23 || m > 59 || s > 60 {
        return None;
    }
    Some(time::day_number(year, month, day) as f64 * time::DAY + (h * 3600 + m * 60 + s) as f64)
}

fn count(json: &Json, key: &str) -> u64 {
    json.number(key).unwrap_or(0.0).clamp(0.0, 1e12) as u64
}

fn hash(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// Where the reading of a file stopped.
#[derive(Default)]
struct Place {
    offset: u64,
    /// In the middle of a line too long to matter.
    skipping: bool,
    /// Codex writes there each answer with its id, which newer versions do.
    records: bool,
}

/// Remembers what it read: only what is new is read again.
#[derive(Default)]
struct Reader {
    files: HashMap<PathBuf, Place>,
    /// Time and tokens of each answer. The same one is on several lines, and in the copy that
    /// going on with a session can make.
    uses: HashMap<u64, (f64, u64)>,
    limits: Option<Limits>,
    bytes: u64,
}

impl Reader {
    /// False when the agent left no file.
    fn read(&mut self, plan: Plan, root: &Path, now: f64, wanted: &dyn Fn() -> bool) -> bool {
        self.uses.retain(|_, (time, _)| *time > now - KEPT);
        let mut files = Vec::new();
        list(root, 0, &mut MAX_ENTRIES.clone(), &mut files);
        files.sort_by_key(|f| std::cmp::Reverse(f.0));
        let recent = |modified: SystemTime| {
            let modified = modified.duration_since(UNIX_EPOCH).unwrap_or_default();
            modified.as_secs_f64() > now - KEPT
        };
        let found = !files.is_empty();
        // The newest is read whatever its age: its limits may still hold.
        let mut n = 0;
        files.retain(|f| {
            n += 1;
            n == 1 || (n <= MAX_FILES && recent(f.0))
        });
        self.files.retain(|p, _| files.iter().any(|f| f.1 == *p));
        for (_, path) in files {
            if !wanted() {
                break;
            }
            let mut place = self.files.remove(&path).unwrap_or_default();
            // One that cannot be opened now will be the next time.
            let _ = self.read_file(plan, &path, &mut place, now);
            self.files.insert(path, place);
        }
        found
    }

    fn read_file(
        &mut self,
        plan: Plan,
        path: &Path,
        place: &mut Place,
        now: f64,
    ) -> std::io::Result<()> {
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        if len < place.offset {
            // Written again from the start.
            *place = Place::default();
        }
        if len == place.offset {
            return Ok(());
        }
        if place.offset == 0 && len > MAX_FIRST {
            (place.offset, place.skipping) = (len - MAX_FIRST, true);
        }
        file.seek(SeekFrom::Start(place.offset))?;
        // Up to the length seen: a file that grows all the time must not hold the thread.
        let mut file = BufReader::with_capacity(64 << 10, file.take(len - place.offset));
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = file.by_ref().take(MAX_LINE).read_until(b'\n', &mut line)? as u64;
            let whole = line.last() == Some(&b'\n');
            if n == 0 || (!whole && n < MAX_LINE) {
                // The end of the last line is not written yet.
                return Ok(());
            }
            place.offset += n;
            self.bytes += n;
            if whole && !place.skipping {
                self.line(plan, &line, place, now);
            }
            place.skipping = !whole;
        }
    }

    fn line(&mut self, plan: Plan, line: &[u8], place: &mut Place, now: f64) {
        let Ok(text) = std::str::from_utf8(line) else {
            return;
        };
        // Most lines hold no number: they are not worth parsing.
        let may = match plan {
            Plan::Claude => text.contains("\"usage\""),
            Plan::Codex => text.contains("\"token_count\"") || text.contains("_usage_record\""),
        };
        let Some(json) = may.then(|| parse_json(line)).flatten() else {
            return;
        };
        let Some(time) = json.str("timestamp").and_then(read_time) else {
            return;
        };
        if time > now + HOUR {
            return;
        }
        let kind = json.str("type").unwrap_or_default();
        match plan {
            Plan::Claude if kind == "assistant" => {
                let message = json.get("message").unwrap_or(&Json::Null);
                if let (Some(id), Some(usage)) = (message.str("id"), message.get("usage")) {
                    // What is read again from the cache would hide all the rest.
                    let tokens = count(usage, "input_tokens")
                        + count(usage, "cache_creation_input_tokens")
                        + count(usage, "output_tokens");
                    self.add(hash(id), time, tokens, now);
                }
            }
            Plan::Codex => {
                let payload = json.get("payload").unwrap_or(&Json::Null);
                if kind == "token_usage_record" {
                    place.records = true;
                    if let (Some(id), Some(usage)) =
                        (payload.str("response_id"), payload.get("usage"))
                    {
                        self.add(hash(id), time, codex_tokens(usage), now);
                    }
                } else if kind == "event_msg" && payload.str("type") == Some("token_count") {
                    if !place.records
                        && let Some(info) = payload.get("info")
                        && let Some(last) = info.get("last_token_usage")
                        && let Some(total) = info.get("total_token_usage")
                    {
                        // Told again with each change of the limits, and in the copy of a session:
                        // the same sums are the same answer.
                        let sums = ["input_tokens", "output_tokens", "total_tokens"]
                            .map(|key| (count(last, key), count(total, key)));
                        self.add(hash(sums), time, codex_tokens(last), now);
                    }
                    let limits = payload.get("rate_limits").and_then(codex_windows);
                    if let Some(windows) = limits
                        && self.limits.as_ref().is_none_or(|l| l.seen <= time)
                    {
                        self.limits = Some(Limits {
                            seen: time,
                            windows,
                        });
                    }
                }
            }
            _ => {}
        }
    }

    fn add(&mut self, id: u64, time: f64, tokens: u64, now: f64) {
        if let Some((_, known)) = self.uses.get_mut(&id) {
            // The first lines of an answer are written before its end is counted.
            *known = tokens.max(*known);
        } else if time > now - KEPT && self.uses.len() < MAX_USES {
            self.uses.insert(id, (time, tokens));
        }
    }

    /// Tokens of the last five hours, and since midnight on this PC.
    fn tokens(&self, now: f64, offset: f64) -> (u64, u64) {
        let midnight = ((now + offset) / time::DAY).floor() * time::DAY - offset;
        let since = |start| {
            let uses = self.uses.values().filter(|u| u.0 >= start);
            uses.map(|u| u.1).sum()
        };
        (since(now - 5.0 * HOUR), since(midnight))
    }
}

/// The input holds what came from the cache.
fn codex_tokens(usage: &Json) -> u64 {
    let input = count(usage, "input_tokens").saturating_sub(count(usage, "cached_input_tokens"));
    input + count(usage, "output_tokens")
}

fn codex_windows(limits: &Json) -> Option<Vec<Window>> {
    // Some models have a limit of their own, which is not the one of the plan.
    if !matches!(limits.str("limit_id"), None | Some("codex")) {
        return None;
    }
    let window = |key| {
        let w = limits.get(key)?;
        Window::new(
            w.number("window_minutes")?,
            w.number("used_percent")?,
            w.number("resets_at"),
        )
    };
    let mut windows: Vec<Window> = ["primary", "secondary"]
        .into_iter()
        .filter_map(window)
        .collect();
    windows.sort_by_key(|w| w.minutes);
    (!windows.is_empty()).then_some(windows)
}

/// The sessions under a folder, with the time of their last change.
fn list(folder: &Path, depth: usize, left: &mut usize, out: &mut Vec<(SystemTime, PathBuf)>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        if *left == 0 {
            return;
        }
        *left -= 1;
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        let path = entry.path();
        if kind.is_dir() && depth < 6 {
            list(&path, depth + 1, left, out);
        } else if kind.is_file()
            && path.extension().is_some_and(|e| e == "jsonl")
            && let Ok(mut modified) = entry.metadata().and_then(|m| m.modified())
        {
            // The folder of a file still open, as Codex keeps its own, holds an old time.
            // shortcut: a session gone on with after more than eight days is seen once closed, ask
            // every file if users miss some
            if modified.elapsed().unwrap_or_default() < Duration::from_secs(8 * 86_400) {
                modified = path
                    .metadata()
                    .and_then(|m| m.modified())
                    .unwrap_or(modified);
            }
            out.push((modified, path));
        }
    }
}

// ---- The status line of Claude Code ----

/// The limits that Claude Code writes on the input of a status line. Empty before the first answer
/// of a session, and for those who pay by use.
fn status_windows(status: &Json) -> Vec<Window> {
    let limits = status.get("rate_limits").unwrap_or(&Json::Null);
    let window = |(key, minutes): (&str, u32)| {
        let w = limits.get(key)?;
        Window::new(
            minutes.into(),
            w.number("used_percentage")?,
            w.number("resets_at"),
        )
    };
    [("five_hour", FIVE_HOURS), ("seven_day", WEEK)]
        .into_iter()
        .filter_map(window)
        .collect()
}

/// The limits in the answer to `/usage`, such as
/// `Current session: 20% used · resets Dec 29, 2:10am (Europe/Brussels)`, in the time of this PC.
fn usage_windows(text: &str, now: f64, offset: f64) -> Vec<Window> {
    let window = |line: &str| {
        let (minutes, rest) = [
            ("Current session: ", FIVE_HOURS),
            ("Current week (all models): ", WEEK),
        ]
        .into_iter()
        .find_map(|(start, minutes)| Some((minutes, line.strip_prefix(start)?)))?;
        let (used, rest) = rest.split_once("% used")?;
        let resets = rest
            .split_once("resets ")
            .and_then(|(_, date)| usage_date(date, now + offset));
        let resets = resets.map(|local| local - offset);
        Window::new(minutes.into(), used.parse().ok()?, resets)
    };
    text.lines().filter_map(window).collect()
}

/// `Jan 2, 2027, 10am (Europe/Brussels)`, where the year, then the day, can be left out.
// shortcut: an hour late or early for a window that ends after the clocks change, read the name of
// the zone if this matters
fn usage_date(text: &str, local: f64) -> Option<f64> {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let text = text.split(" (").next()?.trim();
    let (day, hour) = text.rsplit_once(", ").unwrap_or(("", text));
    let (hour, half) = hour.split_at_checked(hour.len().checked_sub(2)?)?;
    let late = match half {
        "am" => 0,
        "pm" => 12,
        _ => return None,
    };
    let (hour, minute) = hour.split_once(':').unwrap_or((hour, "0"));
    let (hour, minute) = (hour.parse::<u32>().ok()?, minute.parse::<u32>().ok()?);
    if !(1..=12).contains(&hour) || minute > 59 {
        return None;
    }
    let seconds = f64::from((hour % 12 + late) * 3600 + minute * 60);
    let today = (local / time::DAY).floor() as i64;
    if day.is_empty() {
        let at = today as f64 * time::DAY + seconds;
        return Some(if at < local { at + time::DAY } else { at });
    }
    let (day, year) = day.split_once(", ").unwrap_or((day, ""));
    let (month, day) = day.split_once(' ')?;
    let month = MONTHS.iter().position(|m| *m == month)? as i64 + 1;
    let day = day.parse().ok().filter(|d| (1..=31).contains(d))?;
    let at = |year| time::day_number(year, month, day) as f64 * time::DAY + seconds;
    if !year.is_empty() {
        return Some(at(year
            .parse()
            .ok()
            .filter(|y| (2000..3000).contains(y))?));
    }
    let year = time::date(today).0;
    Some(if at(year) < local - time::DAY {
        at(year + 1)
    } else {
        at(year)
    })
}

/// What is known after a session told its limits. Each session only knows its own last answer: one
/// left open must not bring old figures back.
// shortcut: with two accounts in turn, the one whose week ends last wins until then, tell them
// apart if Claude Code gives an id of the account
fn merge(old: Option<Limits>, new: Vec<Window>, now: f64) -> Limits {
    let mut limits = old.unwrap_or(Limits {
        seen: now,
        windows: vec![],
    });
    limits.windows.retain(|w| w.resets.is_some_and(|t| t > now));
    for w in new {
        let Some(old) = limits.windows.iter_mut().find(|o| o.minutes == w.minutes) else {
            limits.windows.push(w);
            limits.seen = now;
            continue;
        };
        let later = w.resets.unwrap_or(0.0) - old.resets.unwrap_or(0.0);
        if later > 600.0 || (later > -600.0 && w.used >= old.used) {
            *old = w;
            limits.seen = now;
        }
    }
    limits.windows.sort_by_key(|w| w.minutes);
    limits
}

fn write_limits(limits: &Limits) -> String {
    let window = |w: &Window| {
        object([
            ("minutes", Json::Number(w.minutes.into())),
            ("used", Json::Number(w.used)),
            ("resets", w.resets.map_or(Json::Null, Json::Number)),
        ])
    };
    let windows = limits.windows.iter().map(window).collect();
    object([
        ("seen", Json::Number(limits.seen)),
        ("windows", Json::Array(windows)),
    ])
    .to_string()
}

fn read_limits(bytes: &[u8]) -> Option<Limits> {
    let json = parse_json(bytes)?;
    let window =
        |w: &Json| Window::new(w.number("minutes")?, w.number("used")?, w.number("resets"));
    let windows = json.list("windows").iter().filter_map(window).take(4);
    let windows: Vec<Window> = windows.collect();
    let seen = json.number("seen")?;
    (!windows.is_empty()).then_some(Limits { seen, windows })
}

fn load_limits(path: &Path) -> Option<Limits> {
    let mut bytes = Vec::new();
    let file = std::fs::File::open(path).ok()?;
    file.take(4096).read_to_end(&mut bytes).ok()?;
    read_limits(&bytes)
}

/// Keeps the limits found in `status`, and gives the line that Claude Code shows.
fn status_line(status: &[u8], file: &Path, now: f64, fr: bool) -> String {
    let new = parse_json(status).map_or(vec![], |json| status_windows(&json));
    if new.is_empty() {
        return String::new();
    }
    let line = new
        .iter()
        .map(|w| format!("{} : {}", w.label(true, fr), w.percent()));
    let line = line.collect::<Vec<_>>().join(" · ");
    let old = load_limits(file);
    let limits = merge(old.clone(), new, now);
    // Claude Code asks after each message.
    let same = |o: &Limits| o.windows == limits.windows && (limits.seen - o.seen).abs() < 60.0;
    if !old.as_ref().is_some_and(same) {
        // The next message tries again.
        let _ = crate::store::replace_file(file, write_limits(&limits).as_bytes());
    }
    line
}

// ---- What the widget says ----

fn short(tokens: u64, fr: bool) -> String {
    let text = match tokens {
        0..1000 => tokens.to_string(),
        1000..999_500 => format!("{:.0} k", tokens as f64 / 1e3),
        _ => format!("{:.1} M", tokens as f64 / 1e6),
    };
    if fr { text.replace('.', ",") } else { text }
}

fn age(seconds: f64, fr: bool) -> String {
    let minutes = (seconds / 60.0) as u64;
    let long = match minutes {
        0..60 => format!("{minutes} min"),
        60..2880 => format!("{} h", minutes / 60),
        _ => format!("{} {}", minutes / 1440, t(fr, "j", "d")),
    };
    if fr {
        format!("il y a {long}")
    } else {
        format!("{long} ago")
    }
}

/// When a window starts again.
fn restart(at: f64, (now, offset): (f64, f64), weekday: &impl Fn(f64) -> String) -> String {
    let there = at + offset;
    let today = (now + offset).div_euclid(time::DAY) == there.div_euclid(time::DAY);
    let day = if today {
        String::new()
    } else {
        weekday(there) + " "
    };
    format!("↻ {day}{}", time::clock(there))
}

/// `weekday` names the day of a local time. `look` is a word of `LOOKS`.
pub fn card(
    plan: Plan,
    figures: &Figures,
    (size, word): (Size, &str),
    (now, offset): (f64, f64),
    fr: bool,
    weekday: impl Fn(f64) -> String,
) -> Card {
    let name = match plan {
        Plan::Claude => "Claude",
        Plan::Codex => "Codex",
    };
    if let Some(limits) = &figures.limits
        && let (_, Some(minutes), ..) = LOOKS[look(word)]
        && let Some(w) = limits.windows.iter().find(|w| w.minutes == minutes)
    {
        let w = w.at(now);
        let old = now - limits.seen;
        let stale = (old > STALE).then(|| age(old, fr));
        let about = if stale.is_some() { "~" } else { "" };
        return Card {
            title: name.into(),
            value: format!("{about}{}", w.percent()),
            unit: match minutes {
                WEEK if size == Size::Small => t(fr, "7 j", "7 d"),
                WEEK => t(fr, "Semaine", "Week"),
                _ => "5 h",
            },
            detail: stale
                .or_else(|| Some(restart(w.resets?, (now, offset), &weekday)))
                .unwrap_or_default(),
            ring: Some((w.used as f32 / 100.0, tone(w.used))),
            ..Default::default()
        };
    }
    // Without a figure, a ring says why rather than looking as if the choice did nothing.
    if LOOKS[look(word)].1.is_some() && figures.limits.is_none() {
        let why = match plan {
            Plan::Codex => t(fr, "Pas encore de pourcentage", "No percentage yet"),
            Plan::Claude => match figures.missing {
                Some(Missing::Program) => t(
                    fr,
                    "Il faut Claude Code installé sur ce PC",
                    "Needs Claude Code on this PC",
                ),
                Some(Missing::Login) => t(
                    fr,
                    "Dans un terminal, tape : claude auth login",
                    "In a terminal, type: claude auth login",
                ),
                _ => t(
                    fr,
                    "Claude Code ne répond pas",
                    "Claude Code does not answer",
                ),
            },
        };
        return Card {
            title: name.into(),
            detail: why.into(),
            ..Default::default()
        };
    }
    // A small one, which is also the one of the taskbar, says a single figure and whose it is.
    let small = size == Size::Small;
    let mut card = Card {
        title: if small { "" } else { name }.into(),
        ..Default::default()
    };
    let tokens = figures.tokens.map(|(recent, today)| {
        [
            ("5 h", short(recent, fr)),
            (t(fr, "Jour", "Today"), short(today, fr)),
        ]
    });
    if let Some(limits) = &figures.limits {
        let old = now - limits.seen;
        let stale = (old > STALE).then(|| age(old, fr));
        let mut windows: Vec<Window> = limits.windows.iter().map(|w| w.at(now)).collect();
        if small {
            // The one that stops the user first.
            let fullest = (0..windows.len()).max_by(|a, b| {
                let (a, b) = (&windows[*a], &windows[*b]);
                // Between equals, the first.
                a.used.total_cmp(&b.used).then(b.minutes.cmp(&a.minutes))
            });
            if let Some(i) = fullest {
                let w = windows.remove(i);
                let about = if stale.is_some() { "~" } else { "" };
                card.value = format!("{about}{}", w.percent());
                card.detail = format!("{name} {}", w.label(true, fr));
            }
            if let Some(stale) = &stale {
                card.detail += &format!(" · {stale}");
            }
        } else {
            card.detail = stale.unwrap_or_default();
        }
        card.rows = windows
            .iter()
            .map(|w| {
                let resets = w
                    .resets
                    .filter(|_| !small)
                    .map(|at| format!(" · {}", restart(at, (now, offset), &weekday)));
                Row {
                    label: w.label(small, fr),
                    value: w.percent() + &resets.unwrap_or_default(),
                    gauge: Some(w.used as f32 / 100.0),
                }
            })
            .collect();
        if size == Size::Large {
            card.rows
                .extend(tokens.into_iter().flatten().map(|(label, value)| Row {
                    label: format!("Tokens, {}", label.to_lowercase()),
                    value,
                    gauge: None,
                }));
        }
        return card;
    }
    let Some([recent, today]) = tokens else {
        card.detail = match plan {
            Plan::Claude => t(
                fr,
                "Rien trouvé : utilise Claude Code sur ce PC",
                "Nothing found: use Claude Code on this PC",
            ),
            Plan::Codex => t(
                fr,
                "Rien trouvé : utilise Codex sur ce PC",
                "Nothing found: use Codex on this PC",
            ),
        }
        .into();
        return card;
    };
    let row = |(label, value): (&str, String)| Row {
        label: label.into(),
        value,
        gauge: None,
    };
    if small {
        card.value = recent.1;
        card.detail = format!("{name} {}", recent.0);
        card.rows = vec![row(today)];
    } else {
        card.detail = t(fr, "tokens, hors cache", "tokens, without cache").into();
        card.rows = vec![row(recent), row(today)];
    }
    card
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::panel::Waker;
    use std::ffi::c_void;
    use std::io::Write;
    use std::process::Stdio;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::mpsc::channel;
    use std::time::Instant;
    use windows::Win32::Foundation::{HANDLE, INVALID_HANDLE_VALUE};
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Threading::*;
    use windows::core::HSTRING;

    struct Heard {
        waker: Waker,
        changed: AtomicBool,
    }

    /// Tells the first change under a folder, then nothing more: an agent at work writes many
    /// times a second.
    pub struct Watch {
        change: HANDLE,
        wait: HANDLE,
        heard: Box<Heard>,
    }

    // SAFETY: the handles are only used again when dropped, once, and `Heard` is itself shared.
    unsafe impl Send for Watch {}
    unsafe impl Sync for Watch {}

    impl Watch {
        fn new(folder: &Path, waker: Waker) -> Option<Watch> {
            let what = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let folder = HSTRING::from(folder);
            let change = unsafe { FindFirstChangeNotificationW(&folder, true, what) }.ok()?;
            let mut watch = Watch {
                change,
                wait: HANDLE::default(),
                heard: Box::new(Heard {
                    waker,
                    changed: AtomicBool::new(false),
                }),
            };
            let context = (&raw const *watch.heard).cast();
            // SAFETY: `drop` waits for the end of the call before it frees the context.
            unsafe {
                RegisterWaitForSingleObject(
                    &mut watch.wait,
                    change,
                    Some(on_change),
                    Some(context),
                    INFINITE,
                    WT_EXECUTEONLYONCE,
                )
            }
            .ok()?;
            Some(watch)
        }

        /// True once.
        pub fn changed(&self) -> bool {
            self.heard.changed.swap(false, Relaxed)
        }
    }

    impl Drop for Watch {
        fn drop(&mut self) {
            unsafe {
                if !self.wait.is_invalid() {
                    let _ = UnregisterWaitEx(self.wait, Some(INVALID_HANDLE_VALUE));
                }
                let _ = FindCloseChangeNotification(self.change);
            }
        }
    }

    unsafe extern "system" fn on_change(context: *mut c_void, _: u8) {
        // SAFETY: see `Watch::new`.
        let heard = unsafe { &*(context as *const Heard) };
        heard.changed.store(true, Relaxed);
        heard.waker.wake();
    }

    fn root(plan: Plan) -> Option<PathBuf> {
        let (own, usual, inside) = match plan {
            Plan::Claude => ("CLAUDE_CONFIG_DIR", ".claude", "projects"),
            Plan::Codex => ("CODEX_HOME", ".codex", "sessions"),
        };
        let own = std::env::var_os(own).filter(|f| !f.is_empty());
        let home = || Some(Path::new(&std::env::var_os("USERPROFILE")?).join(usual));
        Some(own.map(PathBuf::from).or_else(home)?.join(inside))
    }

    /// One for each plan, whatever the number of widgets: a session is only read once.
    static READERS: Mutex<[Option<Reader>; 2]> = Mutex::new([None, None]);

    /// When Claude Code was last asked, and what it lacked.
    static ASKED: Mutex<Option<(Instant, Option<Missing>)>> = Mutex::new(None);

    /// Asks Claude Code for its limits and keeps them, for all widgets. It takes a second and
    /// 240 MB each time, so not after each message.
    fn ask(now: f64, offset: f64) -> Option<Missing> {
        const PAUSE: Duration = Duration::from_secs(290);
        const RETRY: Duration = Duration::from_secs(20);
        let mut asked = ASKED.lock().unwrap();
        if let Some((at, missing)) = *asked
            && at.elapsed() < if missing.is_some() { RETRY } else { PAUSE }
        {
            return missing;
        }
        let missing = match usage() {
            Err(missing) => Some(missing),
            Ok(text) => {
                let windows = usage_windows(&text, now, offset);
                let limits = Limits { seen: now, windows };
                if limits.windows.is_empty() {
                    // Logged in, it says so, even when it could not get the figures.
                    let known = text.contains("subscription");
                    Some(if known {
                        Missing::Answer
                    } else {
                        Missing::Login
                    })
                } else {
                    let write = |f: PathBuf| {
                        crate::store::replace_file(&f, write_limits(&limits).as_bytes())
                    };
                    let _ = crate::store::path(FILE).map(write);
                    None
                }
            }
        };
        *asked = Some((Instant::now(), missing));
        missing
    }

    /// The answer of Claude Code to `/usage`, which it gives without asking its model.
    fn usage() -> Result<String, Missing> {
        let program = crate::agents::program("claude").ok_or(Missing::Program)?;
        let mut command = crate::agents::quiet(program);
        // Nothing of the user runs with it: no hook, no server, no session kept.
        command
            .args(["-p", "/usage", "--output-format", "json"])
            .args([
                "--no-session-persistence",
                "--strict-mcp-config",
                "--setting-sources",
                "",
            ]);
        // Claude Code reads the folder it starts in.
        if let Some(folder) = crate::store::path(FILE).as_deref().and_then(Path::parent) {
            let _ = std::fs::create_dir_all(folder);
            command.current_dir(folder);
        }
        let child = command.stdout(Stdio::piped()).spawn();
        let mut child = child.map_err(|_| Missing::Program)?;
        let (tx, rx) = channel();
        if let Some(out) = child.stdout.take() {
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                let _ = out.take(MAX_STATUS).read_to_end(&mut bytes);
                let _ = tx.send(bytes);
            });
        }
        let bytes = rx.recv_timeout(Duration::from_secs(30));
        // It said all it had to.
        let _ = child.kill();
        let _ = child.wait();
        let json = bytes.ok().and_then(|b| parse_json(&b));
        let text = json.and_then(|json| Some(json.str("result")?.to_string()));
        text.ok_or(Missing::Answer)
    }

    /// The figures now, and what tells when to ask again. May take a second the first time. With
    /// `asks`, Claude Code is asked for its limits.
    pub fn read(
        (plan, asks): (Plan, bool),
        now: f64,
        offset: f64,
        waker: Waker,
        wanted: &dyn Fn() -> bool,
    ) -> (Figures, Option<Watch>) {
        let Some(root) = root(plan) else {
            return Default::default();
        };
        let missing = (asks && plan == Plan::Claude).then(|| ask(now, offset));
        // Before the reading, or a change during it would be missed.
        let watch = Watch::new(&root, waker);
        let mut readers = READERS.lock().unwrap();
        let reader = readers[plan as usize].get_or_insert_default();
        let found = reader.read(plan, &root, now, wanted);
        let figures = Figures {
            limits: match plan {
                Plan::Claude => crate::store::path(FILE).and_then(|p| load_limits(&p)),
                Plan::Codex => reader.limits.clone(),
            },
            missing: missing.flatten(),
            tokens: found.then(|| reader.tokens(now, offset)),
        };
        (figures, watch)
    }

    /// `--claude-limits`, which Claude Code runs. Never fails: it would only show an empty line.
    pub fn command_line() -> Option<i32> {
        if std::env::args_os().nth(1)? != "--claude-limits" {
            return None;
        }
        let mut status = Vec::new();
        let _ = std::io::stdin().take(MAX_STATUS).read_to_end(&mut status);
        let now = UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_secs_f64());
        let fr = unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x0c;
        if let Some(file) = crate::store::path(FILE) {
            let line = status_line(&status, &file, now.floor(), fr);
            let _ = writeln!(std::io::stdout(), "{line}");
        }
        Some(0)
    }

    /// `--probe-plans`: reads as the widgets do, twice, and logs what kind of figures were found,
    /// not the figures, nor any name.
    pub fn probe() {
        let now = UNIX_EPOCH.elapsed().map_or(0.0, |t| t.as_secs_f64());
        for plan in [Plan::Claude, Plan::Codex] {
            for turn in ["first", "again"] {
                let begun = std::time::Instant::now();
                let (figures, watch) = read((plan, true), now, 0.0, Waker::here(), &|| true);
                let took = begun.elapsed().as_millis();
                let (files, bytes) = READERS.lock().unwrap()[plan as usize]
                    .as_ref()
                    .map_or((0, 0), |r| (r.files.len(), r.bytes));
                let limits = figures.limits.as_ref().map(|l| {
                    let windows: Vec<u32> = l.windows.iter().map(|w| w.minutes).collect();
                    format!("{windows:?} minutes, {:.0} s old", now - l.seen)
                });
                crate::log(&format!(
                    "plans, {plan:?}, {turn}: {took} ms, {files} files, {} KB in all, watched {}, tokens {}, limits {limits:?}",
                    bytes >> 10,
                    watch.is_some(),
                    figures.tokens.map_or("no file", |t| if t.1 > 0 {
                        "some"
                    } else {
                        "none today"
                    }),
                ));
            }
        }
    }

    /// Made up, for `--probe-widgets`.
    pub fn sample(now: f64) -> Figures {
        let window = |minutes, used, hours| Window {
            minutes,
            used,
            resets: Some(now + hours * HOUR),
        };
        Figures {
            limits: Some(Limits {
                seen: now - 2.0 * HOUR,
                windows: vec![window(FIVE_HOURS, 24.0, 1.5), window(WEEK, 61.0, 70.0)],
            }),
            tokens: Some((420_000, 1_250_000)),
            missing: None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    /// Noon UTC of the day the lines below are from.
    const NOON: f64 = 20_815.0 * time::DAY + 12.0 * HOUR;

    fn claude(id: &str, clock: &str, output: u32) -> String {
        format!(
            r#"{{"type":"assistant","timestamp":"2026-12-28T{clock}.797Z","message":{{"id":"{id}","content":"x","usage":{{"input_tokens":10,"cache_creation_input_tokens":100,"cache_read_input_tokens":5000,"output_tokens":{output}}}}}}}"#
        ) + "\n"
    }

    fn codex(clock: &str, last: u32, total: u32, limits: &str) -> String {
        format!(
            r#"{{"timestamp":"2026-12-28T{clock}.000Z","type":"event_msg","payload":{{"type":"token_count","info":{{"total_token_usage":{{"input_tokens":{total},"output_tokens":0,"total_tokens":{total}}},"last_token_usage":{{"input_tokens":{last},"cached_input_tokens":20,"output_tokens":5,"total_tokens":{last}}}}},"rate_limits":{limits}}}}}"#
        ) + "\n"
    }

    fn append(path: &Path, text: &str) {
        let file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path);
        file.unwrap().write_all(text.as_bytes()).unwrap();
    }

    fn folder(name: &str) -> PathBuf {
        let folder = std::env::temp_dir().join(format!("orbit-{name}-{}", std::process::id()));
        std::fs::create_dir_all(folder.join("a/b/subagents")).unwrap();
        folder
    }

    #[test]
    fn times_of_the_files() {
        assert_eq!(read_time("2026-12-28T12:00:00.5Z"), Some(NOON));
        for bad in [
            "",
            "2026-13-01T00:00:00Z",
            "2026-12-28",
            "é026-12-28T12:00:00Z",
        ] {
            assert_eq!(read_time(bad), None);
        }
    }

    #[test]
    fn claude_answers_count_once() {
        let root = folder("plans-claude");
        let (main, sub) = (root.join("a/s.jsonl"), root.join("a/b/subagents/t.jsonl"));
        let mut r = Reader::default();
        let read = |r: &mut Reader| {
            assert!(r.read(Plan::Claude, &root, NOON, &|| true));
            r.tokens(NOON, HOUR)
        };
        append(&main, &claude("m1", "11:00:00", 1));
        append(&main, "not json \"usage\"\n\n");
        append(&main, &claude("m1", "11:00:01", 40));
        // Before midnight on this PC, then before the last five hours, then in a copy.
        append(&main, &claude("m0", "06:00:00", 90));
        append(&sub, &claude("m2", "11:30:00", 90));
        append(&sub, &claude("m1", "11:00:00", 1));
        assert_eq!(read(&mut r), (150 + 200, 150 + 200 + 200));
        // A line that is still being written waits for its end.
        let line = claude("m3", "11:59:00", 0);
        append(&main, &line[..50]);
        assert_eq!(read(&mut r).0, 350);
        append(&main, &line[50..]);
        let before = r.bytes;
        assert_eq!(read(&mut r).0, 460);
        assert_eq!(r.bytes - before, line.len() as u64, "only what is new");
        // Written again, shorter.
        std::fs::write(&main, claude("m4", "11:59:30", 0)).unwrap();
        assert_eq!(read(&mut r).0, 570);
        // A line too long is left out, not the next one.
        append(&main, &("\"usage\"".repeat(MAX_LINE as usize / 7) + "\n"));
        append(&main, &claude("m5", "11:59:40", 0));
        assert_eq!(read(&mut r).0, 680);
        assert!(!Reader::default().read(Plan::Claude, &root.join("no"), NOON, &|| true));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn codex_tokens_and_limits() {
        let root = folder("plans-codex");
        let file = root.join("a/b/rollout-1.jsonl");
        let limits = |id: &str, used: f64| {
            format!(
                r#"{{"limit_id":{id},"primary":{{"used_percent":{used},"window_minutes":300,"resets_at":{}}},"secondary":{{"used_percent":7.0,"window_minutes":10080,"resets_at":null}}}}"#,
                NOON + HOUR
            )
        };
        append(&file, &codex("11:00:00", 100, 100, "null"));
        append(
            &file,
            &codex("11:00:01", 100, 100, &limits("\"codex\"", 12.5)),
        );
        append(
            &file,
            &codex("11:00:02", 100, 100, &limits("\"codex_other\"", 99.0)),
        );
        append(&file, &codex("11:01:00", 100, 200, "null"));
        // The copy of a session tells the same again.
        append(
            &root.join("a/rollout-2.jsonl"),
            &codex("10:30:00", 100, 100, &limits("null", 3.0)),
        );
        let mut r = Reader::default();
        assert!(r.read(Plan::Codex, &root, NOON, &|| true));
        assert_eq!(r.tokens(NOON, 0.0).0, 2 * 85);
        let seen = r.limits.clone().unwrap();
        assert_eq!((seen.seen, seen.windows.len()), (NOON - 3599.0, 2));
        assert_eq!(seen.windows[0].used, 12.5);

        // Newer versions also write each answer with its id: only these count.
        let record = r#"{"timestamp":"2026-12-28T11:40:00Z","type":"token_usage_record","payload":{"response_id":"r1","usage":{"input_tokens":30,"cached_input_tokens":10,"output_tokens":1}}}"#;
        let new = root.join("a/rollout-3.jsonl");
        append(&new, &format!("{record}\n{record}\n"));
        append(&new, &codex("11:40:01", 30, 30, "null"));
        r.read(Plan::Codex, &root, NOON, &|| true);
        assert_eq!(r.tokens(NOON, 0.0).0, 2 * 85 + 21);
        std::fs::remove_dir_all(root).unwrap();
    }

    fn status(five: f64, resets: f64) -> Vec<u8> {
        format!(r#"{{"cwd":"x","rate_limits":{{"five_hour":{{"used_percentage":{five},"resets_at":{resets}}}}}}}"#)
            .into_bytes()
    }

    #[test]
    fn the_status_line_keeps_the_newest_limits() {
        let root = folder("plans-status");
        let file = root.join(FILE);
        let used = || load_limits(&file).map(|l| (l.windows[0].used, l.seen));
        for nothing in [&b"{}"[..], b"", br#"{"rate_limits":{"five_hour":null}}"#] {
            assert_eq!(status_line(nothing, &file, NOON, true), "");
            assert_eq!(used(), None);
        }
        let end = NOON + HOUR;
        assert_eq!(
            status_line(&status(23.6, end), &file, NOON, true),
            "5 h : 24 %"
        );
        assert_eq!(used(), Some((23.6, NOON)));
        // Another session, that has not worked since.
        status_line(&status(10.0, end), &file, NOON + 100.0, true);
        status_line(&status(90.0, end - 5.0 * HOUR), &file, NOON + 100.0, true);
        assert_eq!(used(), Some((23.6, NOON)));
        status_line(&status(30.0, end + 1.0), &file, NOON + 200.0, true);
        assert_eq!(used(), Some((30.0, NOON + 200.0)));
        // The next window starts from zero.
        status_line(&status(1.0, end + 5.0 * HOUR), &file, end + 9.0, true);
        assert_eq!(used(), Some((1.0, end + 9.0)));
        std::fs::remove_dir_all(root).unwrap();
        assert_eq!(
            read_limits(br#"{"seen":1,"windows":[{"minutes":1e99,"used":1}]}"#),
            None
        );
    }

    #[test]
    fn what_the_widget_says() {
        let window = |minutes, used, resets| Window {
            minutes,
            used,
            resets: Some(resets),
        };
        let mut f = Figures::default();
        let show = |f: &Figures, size, now| {
            card(Plan::Claude, f, (size, ""), (now, 0.0), true, |_| {
                "jeu.".into()
            })
        };
        assert!(show(&f, Size::Small, NOON).detail.contains("Claude Code"));
        f.tokens = Some((1_250_000, 999));
        let c = show(&f, Size::Small, NOON);
        assert_eq!((&*c.value, &*c.detail), ("1,2 M", "Claude 5 h"));
        f.limits = Some(Limits {
            seen: NOON,
            windows: vec![
                window(FIVE_HOURS, 24.0, NOON + HOUR),
                window(WEEK, 61.0, NOON + 70.0 * HOUR),
            ],
        });
        let c = show(&f, Size::Medium, NOON);
        let rows: Vec<_> = c.rows.iter().map(|r| (&*r.label, &*r.value)).collect();
        assert_eq!(
            rows,
            [
                ("5 h", "24 % · ↻ 13:00"),
                ("Semaine", "61 % · ↻ jeu. 10:00")
            ]
        );
        assert_eq!(c.detail, "");
        // The fullest one alone in a small room, with its age once old.
        let c = show(&f, Size::Small, NOON + 3.0 * HOUR);
        assert_eq!(
            (&*c.value, &*c.detail),
            ("~61 %", "Claude 7 j · il y a 3 h")
        );
        assert_eq!(&*c.rows[0].value, "0 %", "started again since");
        // As a ring, one window alone.
        let ring = |f: &Figures, word, now| {
            card(
                Plan::Claude,
                f,
                (Size::Small, word),
                (now, 0.0),
                true,
                |_| "jeu.".into(),
            )
        };
        let c = ring(&f, "ring-week", NOON);
        assert_eq!((&*c.value, c.unit), ("61 %", "7 j"));
        assert_eq!(c.detail, "↻ jeu. 10:00");
        assert_eq!(c.ring, Some((0.61, 0xff9e0a)));
        let c = ring(&f, "ring-5h", NOON + 3.0 * HOUR);
        assert_eq!((&*c.value, &*c.detail), ("~0 %", "il y a 3 h"));
        f.limits.as_mut().unwrap().windows.pop();
        assert_eq!(ring(&f, "ring-week", NOON).ring, None, "not known");
        f.limits = None;
        f.missing = Some(Missing::Login);
        let c = ring(&f, "ring-5h", NOON);
        assert!(c.value.is_empty() && c.detail.contains("claude auth login"));
    }

    #[test]
    fn what_the_usage_command_says() {
        // 28 December 2026, 12:00 UTC, one hour less than there.
        let read = |text: &str| usage_windows(text, NOON, HOUR);
        let text = "You are using your subscription\n\n\
            Current session: 20% used · resets Dec 28, 2:10pm (Europe/Brussels)\n\
            Current week (all models): 16.5% used · resets Jan 2, 2027, 10am (Europe/Brussels)\n\
            Current week (Other): 3% used · resets Jan 2, 2027, 10am (Europe/Brussels)\n\n\
            What's contributing to your usage?\n  47%  See what fills your context";
        let window = |minutes, used, resets| Window {
            minutes,
            used,
            resets,
        };
        let midnight = NOON - 12.0 * HOUR;
        let week = Some(midnight + 5.0 * time::DAY + 9.0 * HOUR);
        assert_eq!(
            read(text),
            [
                window(FIVE_HOURS, 20.0, Some(NOON + 70.0 * 60.0)),
                window(WEEK, 16.5, week)
            ]
        );
        // Without a year, the next one. Midnight is 12am.
        let at = |date: &str| read(&format!("Current session: 1% used · resets {date}"))[0].resets;
        assert_eq!(at("Jan 2, 10am (X)"), week);
        assert_eq!(at("Dec 29, 12am (X)"), Some(NOON + 11.0 * HOUR));
        assert_eq!(at("12:30am"), Some(NOON + 11.5 * HOUR));
        // The figure stays without its date.
        for odd in ["soon", "Foo 2, 10am", "Dec 28, 25pm", "Dec 99, 1pm", ""] {
            assert_eq!(at(odd), None, "{odd}");
        }
        assert_eq!(read("Current session: many used\nTotal cost: 0"), []);
    }

    #[test]
    fn colors_of_the_ring() {
        let tones = [0.0, 59.9, 60.0, 84.9, 85.0, 100.0].map(tone);
        let (blue, orange, red) = (0x66a6ff, 0xff9e0a, 0xff453a);
        assert_eq!(tones, [blue, blue, orange, orange, red, red]);
        assert_eq!((look("ring-week"), look("other")), (2, 0));
    }
}
