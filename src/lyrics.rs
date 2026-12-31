//! Lyrics of the current track from LRCLIB, fetched on their own thread.
//!
//! Off by default: nothing runs and nothing reaches the network before `Lyrics::start`, to be
//! called once the user turns lyrics on. Dropping the `Lyrics` turns them off again.

use crate::json::{Json, parse_json};
use crate::net::encode;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// The server asks for a short delay between requests. It also skips tracks passed over quickly.
const PAUSE: Duration = Duration::from_millis(250);
/// LRCLIB takes two recordings for the same one within this many seconds.
const SAME_LENGTH: f64 = 2.0;
const CACHED_TRACKS: usize = 20;
/// Bytes of text one song may hold, far above any real one.
const MAX_TEXT: usize = 1 << 20;

#[derive(Clone, Debug, Default)]
pub struct Query {
    pub title: String,
    pub artist: String,
    /// Empty when unknown.
    pub album: String,
    /// Seconds, 0 when unknown.
    pub duration: f64,
}

impl Query {
    fn same_track(&self, other: &Query) -> bool {
        self.title == other.title
            && self.artist == other.artist
            && self.album == other.album
            && (self.duration - other.duration).abs() <= SAME_LENGTH
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// Seconds from the start of the track: where a click on the line moves playback.
    pub start: f64,
    /// Empty for a break.
    pub text: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum State {
    /// No track.
    #[default]
    Idle,
    Loading,
    Synced(Arc<Vec<Line>>),
    /// Lyrics without timing: they can be read, not followed or clicked.
    Plain(Arc<Vec<String>>),
    Instrumental,
    NotFound,
    /// Network or server problem.
    Failed,
}

/// Index of the line being sung, `None` before the first one. `lines` are sorted by start.
pub fn current_line(lines: &[Line], position: f64) -> Option<usize> {
    // A seek to the start of a line may land a hair before it, once rounded.
    let position = position + 0.01;
    lines
        .partition_point(|l| l.start <= position)
        .checked_sub(1)
}

enum Reply {
    Body(Vec<u8>),
    NotFound,
    /// The server wants no request for this long.
    Busy(Duration),
    Failed,
}

#[derive(Default)]
struct Shared {
    query: Option<Query>,
    /// Changes with each track: a reply to an older one is dropped, even if that track is back.
    generation: u64,
    state: State,
}

pub struct Lyrics {
    shared: Arc<Mutex<Shared>>,
    tx: Sender<()>,
}

impl Lyrics {
    /// `notify` runs on the lyrics thread after each result.
    #[cfg(windows)]
    pub fn start(notify: impl Fn() + Send + 'static) -> Lyrics {
        Self::start_with(notify, http::get)
    }

    /// `get` fetches a path, and may give up once its second argument returns false.
    fn start_with(
        notify: impl Fn() + Send + 'static,
        get: impl Fn(&str, &dyn Fn() -> bool) -> Reply + Send + 'static,
    ) -> Lyrics {
        let (tx, rx) = channel();
        let shared = Arc::new(Mutex::new(Shared::default()));
        let theirs = shared.clone();
        std::thread::spawn(move || run(&theirs, rx, notify, get));
        Lyrics { shared, tx }
    }

    /// Follows this track, `None` when nothing plays. Cheap to call again for the same track.
    // shortcut: a failed track is tried again only after another one, add a retry if users ask
    pub fn show(&self, query: Option<Query>) {
        let mut shared = self.shared.lock().unwrap();
        match (&shared.query, &query) {
            (None, None) => return,
            (Some(old), Some(new)) if old.same_track(new) => return,
            _ => {}
        }
        shared.state = match query {
            Some(_) => State::Loading,
            None => State::Idle,
        };
        shared.query = query;
        shared.generation += 1;
        let _ = self.tx.send(());
    }

    pub fn state(&self) -> State {
        self.shared.lock().unwrap().state.clone()
    }
}

impl Drop for Lyrics {
    fn drop(&mut self) {
        // Makes a request in flight give up; the thread then ends with the channel.
        self.show(None);
    }
}

fn run(
    shared: &Mutex<Shared>,
    rx: Receiver<()>,
    notify: impl Fn(),
    get: impl Fn(&str, &dyn Fn() -> bool) -> Reply,
) {
    let mut cache: Vec<(Query, State)> = Vec::new();
    let mut busy_until = Instant::now();
    while rx.recv().is_ok() {
        let (query, generation) = {
            let shared = shared.lock().unwrap();
            match &shared.query {
                Some(q) if shared.state == State::Loading => (q.clone(), shared.generation),
                _ => continue,
            }
        };
        let wanted = || shared.lock().unwrap().generation == generation;

        let known = cache.iter().find(|(q, _)| q.same_track(&query));
        let state = match known {
            Some((_, state)) => state.clone(),
            None => {
                let state = find(&query, |path| {
                    std::thread::sleep(PAUSE);
                    if !wanted() || Instant::now() < busy_until {
                        return Reply::Failed;
                    }
                    let reply = get(path, &wanted);
                    if let Reply::Busy(delay) = reply {
                        busy_until = Instant::now() + delay;
                    }
                    reply
                });
                if state != State::Failed {
                    if cache.len() == CACHED_TRACKS {
                        cache.remove(0);
                    }
                    cache.push((query.clone(), state.clone()));
                }
                state
            }
        };
        {
            let mut shared = shared.lock().unwrap();
            if shared.generation != generation {
                continue;
            }
            shared.state = state;
        }
        notify();
    }
}

fn find(query: &Query, mut get: impl FnMut(&str) -> Reply) -> State {
    if query.title.trim().is_empty() || query.artist.trim().is_empty() {
        return State::NotFound;
    }
    let track = format!(
        "artist_name={}&track_name={}",
        encode(&query.artist),
        encode(&query.title)
    );
    let mut path = format!("/api/get?{track}");
    if !query.album.is_empty() {
        path += &format!("&album_name={}", encode(&query.album));
    }
    // The server refuses the whole request outside this range.
    if (1.0..=3600.0).contains(&query.duration) {
        path += &format!("&duration={:.0}", query.duration);
    }
    match get(&path) {
        Reply::Body(body) => match parse_json(&body) {
            Some(record) => {
                if let Some(state) = read_record(&record) {
                    return state;
                }
            }
            None => return State::Failed,
        },
        Reply::NotFound => {}
        Reply::Busy(_) | Reply::Failed => return State::Failed,
    }
    match get(&format!("/api/search?{track}")) {
        Reply::Body(body) => match parse_json(&body) {
            Some(Json::Array(records)) => pick(&records, query),
            _ => State::Failed,
        },
        Reply::NotFound => State::NotFound,
        Reply::Busy(_) | Reply::Failed => State::Failed,
    }
}

/// Best search result: the search matches keywords, so it also returns other songs and versions.
fn pick(records: &[Json], query: &Query) -> State {
    let mut best = State::NotFound;
    for record in records {
        let same = if query.duration > 0.0 {
            matches!(record.get("duration"), Some(Json::Number(d))
                if (d - query.duration).abs() <= SAME_LENGTH)
        } else {
            matches!(record.get("trackName"), Some(Json::String(t))
                if t.to_lowercase() == query.title.to_lowercase())
        };
        match read_record(record) {
            Some(state @ State::Synced(_)) if same => return state,
            Some(state) if same && best == State::NotFound => best = state,
            _ => {}
        }
    }
    best
}

/// `None` when the record holds no lyrics and does not say the track is instrumental.
fn read_record(record: &Json) -> Option<State> {
    if let Some(Json::String(lrc)) = record.get("syncedLyrics") {
        let lines = parse_lrc(lrc);
        if !lines.is_empty() {
            return Some(State::Synced(Arc::new(lines)));
        }
    }
    if let Some(Json::String(text)) = record.get("plainLyrics")
        && !text.trim().is_empty()
    {
        let lines = text.trim().lines().map(|l| l.trim().to_string());
        return Some(State::Plain(Arc::new(lines.collect())));
    }
    matches!(record.get("instrumental"), Some(Json::Bool(true))).then_some(State::Instrumental)
}

fn parse_lrc(lrc: &str) -> Vec<Line> {
    let mut lines = Vec::new();
    let mut offset = 0.0;
    let mut size = 0;
    for line in lrc.trim_start_matches('\u{feff}').lines() {
        let mut text = line.trim();
        let mut starts = Vec::new();
        while let Some((tag, rest)) = text.strip_prefix('[').and_then(|t| t.split_once(']')) {
            if let Some(start) = parse_time(tag) {
                starts.push(start);
                text = rest.trim_start();
                continue;
            }
            if let Some((key, value)) = tag.split_once(':')
                && key.trim().eq_ignore_ascii_case("offset")
                && let Ok(ms) = value.trim().parse::<i32>()
            {
                offset = ms as f64 / 1000.0;
            }
            break;
        }
        // Each tag copies the text: a small hostile file could otherwise exhaust the memory.
        size += starts.len() * text.len();
        if size > MAX_TEXT {
            return Vec::new();
        }
        // Without a time, the line is metadata or cannot be placed.
        lines.extend(starts.into_iter().map(|start| Line {
            start,
            text: text.to_string(),
        }));
    }
    for line in &mut lines {
        // A positive offset makes the lyrics come sooner.
        line.start = (line.start - offset).max(0.0);
    }
    lines.sort_by(|a, b| a.start.total_cmp(&b.start));
    lines
}

/// Seconds of a mm:ss, mm:ss.xx or mm:ss.xxx tag.
fn parse_time(tag: &str) -> Option<f64> {
    let (minutes, seconds) = tag.trim().split_once(':')?;
    // Number parsing alone would accept signs, exponents and "nan".
    if !minutes.bytes().all(|b| b.is_ascii_digit())
        || !seconds.bytes().all(|b| b.is_ascii_digit() || b == b'.')
    {
        return None;
    }
    let (minutes, seconds) = (minutes.parse::<u32>().ok()?, seconds.parse::<f64>().ok()?);
    (seconds < 60.0).then_some(minutes as f64 * 60.0 + seconds)
}

#[cfg(windows)]
mod http {
    use super::Reply;
    use std::time::Duration;

    pub fn get(path: &str, wanted: &dyn Fn() -> bool) -> Reply {
        let url = format!("https://lrclib.net{path}");
        match crate::net::get(&url, wanted) {
            Ok(r) if r.status == 200 => Reply::Body(r.body),
            Ok(r) if r.status == 404 => Reply::NotFound,
            Ok(r) if r.status == 429 || r.status == 503 => {
                Reply::Busy(Duration::from_secs(r.retry_after.unwrap_or(60).into()))
            }
            Ok(r) => {
                crate::log(&format!("lyrics server answered {}", r.status));
                Reply::Failed
            }
            Err(e) => {
                crate::log(&format!("lyrics request failed: {e}"));
                Reply::Failed
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(lrc: &str) -> Vec<(f64, String)> {
        let lines = parse_lrc(lrc).into_iter();
        // Rounded to the millisecond, the finest an LRC file can say.
        lines
            .map(|l| ((l.start * 1000.0).round() / 1000.0, l.text))
            .collect()
    }

    fn query(title: &str, duration: f64) -> Query {
        Query {
            title: title.into(),
            artist: "Zoé".into(),
            duration,
            ..Default::default()
        }
    }

    fn body(json: &str) -> Reply {
        Reply::Body(json.as_bytes().to_vec())
    }

    #[test]
    fn lrc_times_tags_and_breaks() {
        let lrc = "\u{feff}[ar: Someone]\r\n[length:03:20]\r\n\r\n[01:02.345]later\r\n\
                   [00:05.10][00:30.10] chorus \r\n[00:12.00]\r\nno time\r\n[00:07]short\r\n\
                   [00:08.5][Bridge] hey\r\n[00:61.00]bad\r\n[-1:02.00]bad\r\n[00:nan]bad\r\n[00:0";
        let expected = [
            (5.1, "chorus"),
            (7.0, "short"),
            (8.5, "[Bridge] hey"),
            (12.0, ""),
            (30.1, "chorus"),
            (62.345, "later"),
        ];
        assert_eq!(lines(lrc), expected.map(|(t, s)| (t, s.to_string())));
        assert!(lines("").is_empty());
    }

    #[test]
    fn lrc_offset() {
        let at = |lrc| lines(lrc).iter().map(|l| l.0).collect::<Vec<_>>();
        assert_eq!(at("[offset:+500]\n[00:00.20]a\n[00:02.00]b"), [0.0, 1.5]);
        assert_eq!(at("[00:02.00]b\n[Offset: -500]"), [2.5]);
        assert_eq!(at("[offset:soon]\n[00:02.00]b"), [2.0]);
    }

    #[test]
    fn current_line_follows_the_position() {
        let lines = parse_lrc("[00:01.00]a\n[00:02.00]b\n[00:02.00]c\n[00:09.00]d");
        assert_eq!(current_line(&lines, 0.5), None);
        assert_eq!(current_line(&lines, 1.0), Some(0));
        assert_eq!(current_line(&lines, 1.99999), Some(2));
        assert_eq!(current_line(&lines, 8.9), Some(2));
        assert_eq!(current_line(&lines, 500.0), Some(3));
        assert_eq!(current_line(&[], 5.0), None);
    }

    #[test]
    fn json_values() {
        let json = parse_json(
            br#" {"a": [1, -2.5e1, true, false, null, [], {}], "s": "\"\\\/\b\f\n\r\t\u00e9\ud83c\udfb5" } "#,
        )
        .unwrap();
        let a = vec![
            Json::Number(1.0),
            Json::Number(-25.0),
            Json::Bool(true),
            Json::Bool(false),
            Json::Null,
            Json::Array(vec![]),
            Json::Object(vec![]),
        ];
        assert_eq!(json.get("a"), Some(&Json::Array(a)));
        let s = "\"\\/\u{8}\u{c}\n\r\té🎵".to_string();
        assert_eq!(json.get("s"), Some(&Json::String(s)));
        assert_eq!(json.get("missing"), None);
    }

    #[test]
    fn json_half_pairs_become_a_replacement() {
        for (json, text) in [
            (r#""\ud83cx""#, "\u{fffd}x"),
            (r#""\udfb5""#, "\u{fffd}"),
            (r#""\ud83c\u0041""#, "\u{fffd}A"),
            (r#""\ud83c\ud83c\udfb5""#, "\u{fffd}🎵"),
        ] {
            let parsed = parse_json(json.as_bytes());
            assert_eq!(parsed, Some(Json::String(text.into())), "{json}");
        }
    }

    #[test]
    fn json_malformed_is_refused() {
        for json in [
            "",
            " ",
            "{",
            "[1,",
            "[1 2]",
            "[1,]",
            "{\"a\"}",
            "{\"a\":}",
            "{a:1}",
            "{\"a\":1,}",
            "\"open",
            "\"\\",
            "\"\\x\"",
            "\"\\u12\"",
            "\"\\u+123\"",
            "\"\\u12é\"",
            "\"\\ud83c\\u",
            "\"a\nb\"",
            "nul",
            "nan",
            "inf",
            "1.2.3",
            "-",
            "1 2",
            "é",
            "<html>",
        ] {
            assert_eq!(parse_json(json.as_bytes()), None, "{json}");
        }
        assert_eq!(parse_json(b"\"\xff\""), None);
        assert_eq!(parse_json("[".repeat(1 << 20).as_bytes()), None);
    }

    #[test]
    fn urls_are_encoded() {
        assert_eq!(
            encode("Été à 100% & +/=?#"),
            "%C3%89t%C3%A9%20%C3%A0%20100%25%20%26%20%2B%2F%3D%3F%23"
        );
        assert_eq!(encode("a-Z_0.9~"), "a-Z_0.9~");
        assert_eq!(encode("東"), "%E6%9D%B1");
    }

    #[test]
    fn exact_match_needs_one_request() {
        let q = Query {
            album: "L'été".into(),
            ..query("Là", 200.4)
        };
        let mut paths = Vec::new();
        let state = find(&q, |path| {
            paths.push(path.to_string());
            body(r#"{"instrumental":false,"plainLyrics":"a","syncedLyrics":"[00:01.00] a"}"#)
        });
        let line = Line {
            start: 1.0,
            text: "a".into(),
        };
        assert_eq!(state, State::Synced(Arc::new(vec![line])));
        assert_eq!(
            paths,
            [
                "/api/get?artist_name=Zo%C3%A9&track_name=L%C3%A0&album_name=L%27%C3%A9t%C3%A9&duration=200"
            ]
        );
    }

    #[test]
    fn each_kind_of_record_has_its_state() {
        let state = |json: &str| {
            find(&query("x", 9999.0), |path| {
                assert!(!path.contains("duration"));
                if path.starts_with("/api/get") {
                    body(json)
                } else {
                    body("[]")
                }
            })
        };
        let plain = State::Plain(Arc::new(vec!["a".into(), "".into(), "b".into()]));
        assert_eq!(
            state(r#"{"syncedLyrics":null,"plainLyrics":"a\n\nb\n"}"#),
            plain
        );
        assert_eq!(
            state(r#"{"syncedLyrics":"untimed","plainLyrics":"a\n\nb"}"#),
            plain
        );
        assert_eq!(
            state(r#"{"instrumental":true,"plainLyrics":null}"#),
            State::Instrumental
        );
        assert_eq!(state(r#"{"instrumental":false}"#), State::NotFound);
        assert_eq!(state("oops"), State::Failed);
        assert_eq!(
            find(&query(" ", 1.0), |_| panic!("no request")),
            State::NotFound
        );
    }

    #[test]
    fn search_takes_the_same_recording_and_prefers_timing() {
        let results = r#"[
            {"trackName":"X live","duration":300,"syncedLyrics":"[00:01.00]live"},
            {"trackName":"X","duration":201,"plainLyrics":"plain"},
            {"trackName":"x","duration":199,"syncedLyrics":"[00:01.00]right"}]"#;
        let search = |duration| {
            find(&query("X", duration), |path| {
                if path.starts_with("/api/get") {
                    Reply::NotFound
                } else {
                    body(results)
                }
            })
        };
        for duration in [200.0, 0.0] {
            match search(duration) {
                State::Synced(lines) => assert_eq!(lines[0].text, "right"),
                other => panic!("{other:?}"),
            }
        }
        assert!(matches!(search(203.0), State::Plain(_)));
        assert_eq!(search(100.0), State::NotFound);
        assert_eq!(find(&query("X", 0.0), |_| Reply::Failed), State::Failed);
    }

    #[test]
    fn a_new_track_drops_the_older_reply_and_known_tracks_are_cached() {
        let (asked_tx, asked) = channel();
        let (go, gate) = channel();
        let (done_tx, done) = channel();
        let lyrics = Lyrics::start_with(
            move || done_tx.send(()).unwrap(),
            move |path, wanted| {
                asked_tx.send(path.to_string()).unwrap();
                gate.recv().unwrap();
                let name = if path.contains("=old") { "old" } else { "new" };
                assert_eq!(wanted(), name == "new");
                body(&format!(r#"{{"plainLyrics":"{name}"}}"#))
            },
        );
        let wait = Duration::from_secs(5);
        let text = |s: &str| State::Plain(Arc::new(vec![s.into()]));
        assert_eq!(lyrics.state(), State::Idle);

        lyrics.show(Some(query("old", 100.0)));
        assert!(asked.recv_timeout(wait).unwrap().contains("=old"));
        lyrics.show(Some(query("new", 100.0)));
        assert_eq!(lyrics.state(), State::Loading);
        go.send(()).unwrap();
        assert!(asked.recv_timeout(wait).unwrap().contains("=new"));
        assert_eq!(lyrics.state(), State::Loading);
        go.send(()).unwrap();
        done.recv_timeout(wait).unwrap();
        assert_eq!(lyrics.state(), text("new"));

        lyrics.show(Some(query("new", 101.0)));
        assert_eq!(lyrics.state(), text("new"));
        lyrics.show(None);
        assert_eq!(lyrics.state(), State::Idle);
        lyrics.show(Some(query("old", 100.0)));
        done.recv_timeout(wait).unwrap();
        assert_eq!(lyrics.state(), text("old"));
        assert!(asked.try_recv().is_err());
    }

    #[test]
    fn a_track_that_comes_back_is_asked_again() {
        let (asked_tx, asked) = channel();
        let (go, gate) = channel();
        let (done_tx, done) = channel();
        let lyrics = Lyrics::start_with(
            move || done_tx.send(()).unwrap(),
            move |_, wanted| {
                asked_tx.send(()).unwrap();
                gate.recv().unwrap();
                if !wanted() {
                    return Reply::Failed;
                }
                body(r#"{"instrumental":true}"#)
            },
        );
        lyrics.show(Some(query("a", 100.0)));
        asked.recv_timeout(Duration::from_secs(5)).unwrap();
        lyrics.show(Some(query("b", 100.0)));
        lyrics.show(Some(query("a", 100.0)));
        go.send(()).unwrap();
        go.send(()).unwrap();
        done.recv_timeout(Duration::from_secs(5)).unwrap();
        assert_eq!(lyrics.state(), State::Instrumental);
    }

    #[test]
    fn a_busy_server_is_left_alone() {
        let (asked_tx, asked) = channel();
        let (done_tx, done) = channel();
        let lyrics = Lyrics::start_with(
            move || done_tx.send(()).unwrap(),
            move |_, _| {
                asked_tx.send(()).unwrap();
                Reply::Busy(Duration::from_secs(60))
            },
        );
        for title in ["a", "b"] {
            lyrics.show(Some(query(title, 100.0)));
            done.recv_timeout(Duration::from_secs(5)).unwrap();
            assert_eq!(lyrics.state(), State::Failed);
        }
        assert_eq!(asked.try_iter().count(), 1);
    }

    #[test]
    fn hostile_lrc_never_panics_nor_gives_unusable_times() {
        let huge = "9".repeat(400);
        for lrc in [
            format!("[{huge}:00.00]a"),
            format!("[00:{huge}]a"),
            format!("[00:01.{huge}]a"),
            format!("[offset:{huge}]\n[00:01.00]a"),
            format!("[offset:-{huge}]\n[00:01.00]a"),
            "[offset:nan]\n[00:01.00]a".into(),
            "[offset:inf]\n[00:01.00]a".into(),
            "[nan:nan]a\n[inf:inf]b\n[-1:-1]c\n[+1:+1]d\n[1e3:1e3]e".into(),
            "[\n]\n[[\n[]\n[:]\n[é:é]é\n[00:01.é]é\n[00:01".into(),
            "[".repeat(100_000),
            "[00:01.00]".repeat(10_000),
        ] {
            let lines = parse_lrc(&lrc);
            assert!(lines.iter().all(|l| l.start.is_finite() && l.start >= 0.0));
            assert!(lines.is_sorted_by(|a, b| a.start <= b.start));
        }
    }

    #[test]
    fn a_long_text_repeated_by_many_tags_is_refused() {
        // 1.1 MB of server text would become 10 GB.
        let bomb = "[00:01.00]".repeat(10_000) + &"x".repeat(1_000_000);
        assert!(parse_lrc(&bomb).is_empty());
    }

    #[test]
    fn lrc_survives_bom_crlf_and_offset_after_lines() {
        assert_eq!(
            lines("\u{feff}[00:01.00]a\r\n[00:02.00]b\r\n"),
            [(1.0, "a".into()), (2.0, "b".into())]
        );
        // A positive offset shows lyrics sooner, a negative one later; before zero is clamped.
        assert_eq!(lines("[00:01.00]a\n[offset:+2000]"), [(0.0, "a".into())]);
        assert_eq!(lines("[offset:-500]\n[00:01.00]a"), [(1.5, "a".into())]);
    }

    #[test]
    fn any_truncation_or_corruption_of_json_is_survived() {
        let json = r#"[{"id":1,"trackName":"é \ud83d\ude00 \ud83d","duration":1.5e2,"instrumental":false,"syncedLyrics":"[00:01.00]a","plainLyrics":null}]"#;
        assert!(parse_json(json.as_bytes()).is_some());
        for end in 0..json.len() {
            assert!(parse_json(&json.as_bytes()[..end]).is_none(), "{end}");
        }
        for at in 0..json.len() {
            for byte in [0, b'"', b'\\', b'{', b'[', b'9', 0x80, 0xff] {
                let mut bad = json.as_bytes().to_vec();
                bad[at] = byte;
                parse_json(&bad);
            }
        }
        for open in ["[", "{\"a\":", "[{\"a\":"] {
            assert!(parse_json(open.repeat(500_000).as_bytes()).is_none());
        }
        parse_json(format!("[{}, 1e999999, -1e999999]", "9".repeat(5000)).as_bytes());
    }

    #[test]
    fn a_title_cannot_add_parameters_to_the_request() {
        let mut paths = Vec::new();
        find(&query("Été & Cie?#=+%/\r\n\0", 100.0), |path| {
            paths.push(path.to_string());
            Reply::NotFound
        });
        assert!(!paths.is_empty());
        for path in paths {
            assert!(path.contains("%C3%89t%C3%A9"), "{path}");
            assert!(path.contains("%26") && path.contains("%0D%0A%00"), "{path}");
            assert!(
                path.bytes().all(|b| b.is_ascii_graphic() && b != b'#'),
                "{path}"
            );
        }
    }

    #[test]
    fn unusable_durations_are_survived() {
        for duration in [f64::NAN, f64::INFINITY, -1.0, 0.0, 1e300] {
            let state = find(&query("a", duration), |path| {
                assert!(!path.contains("NaN") && !path.contains("inf"), "{path}");
                body(r#"{"duration":1e999,"instrumental":true}"#)
            });
            assert!(matches!(
                state,
                State::Instrumental | State::NotFound | State::Failed
            ));
        }
    }

    #[test]
    fn current_line_accepts_any_position() {
        let lines = parse_lrc("[00:01.00]a\n[00:02.00]b");
        assert_eq!(current_line(&lines, f64::NEG_INFINITY), None);
        assert_eq!(current_line(&lines, f64::INFINITY), Some(1));
        current_line(&lines, f64::NAN);
        assert_eq!(current_line(&[], 1.0), None);
    }
}
