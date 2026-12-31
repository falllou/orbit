//! Twitch or YouTube chat, only read, in a panel the user can move.
//!
//! Off by default: nothing reaches the network before `Chat::start`, then a channel typed by the
//! user. Nothing is ever sent but what joins the channel. Twitch needs no account, YouTube wants
//! an API key of the user (see `youtube`).

mod youtube;

use crate::scripts::clean;
use std::collections::VecDeque;

/// Kept, and drawn as far as they fit.
const MAX_MESSAGES: usize = 60;
const MAX_TEXT: usize = 300;
const MAX_NAME: usize = 25;

/// What to follow from what the user typed: a Twitch channel, or the short address of a stream on
/// YouTube, which `youtube::video_id` reads again.
fn source(typed: &str) -> Option<String> {
    let video = youtube::video_id(typed).map(|id| format!("youtu.be/{id}"));
    video.or_else(|| channel_name(typed))
}

/// The name of a channel from what the user typed, which may be its address.
fn channel_name(typed: &str) -> Option<String> {
    let typed = typed.trim().to_lowercase();
    let name = typed
        .trim_start_matches("https://")
        .trim_start_matches("www.");
    let name = name
        .trim_start_matches("twitch.tv/")
        .trim_start_matches(['#', '@']);
    let name = name.trim_end_matches('/');
    let plain = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    // The name goes in a command: nothing else may pass.
    let good = !name.is_empty() && name.len() <= MAX_NAME && name.bytes().all(plain);
    good.then(|| name.into())
}

#[derive(Clone, Debug, PartialEq)]
struct Message {
    id: String,
    login: String,
    name: String,
    /// Bright enough for a dark background.
    color: u32,
    text: String,
}

#[derive(Debug, PartialEq)]
enum Line {
    /// To be answered with the same text.
    Ping(String),
    /// Signed in, the channel is not joined yet.
    Welcome,
    Joined,
    Message(Message),
    /// Moderators removed one message, those of a user, or all of them.
    Delete(String),
    ClearUser(String),
    ClearAll,
    Notice(String),
    /// The server is about to close.
    Reconnect,
    Other,
}

/// Reads one line of the server: `@tags :source COMMAND params :last param`.
fn read_line(line: &str) -> Line {
    let (tags, rest) = match line.strip_prefix('@') {
        Some(line) => line.split_once(' ').unwrap_or((line, "")),
        None => ("", line),
    };
    let rest = rest.trim_start_matches(' ');
    let (source, rest) = match rest.strip_prefix(':') {
        Some(rest) => rest.split_once(' ').unwrap_or((rest, "")),
        None => ("", rest),
    };
    // The last parameter may hold spaces and colons.
    let (words, last) = match rest.split_once(" :") {
        Some((words, last)) => (words, Some(last)),
        None => (rest, None),
    };
    let mut words = words.split_whitespace();
    let command = words.next().unwrap_or_default();
    let last = last.or_else(|| words.last());
    let tag = |name: &str| {
        let mut tags = tags.split(';').filter_map(|t| t.split_once('='));
        tags.find(|(key, _)| *key == name).map(|(_, value)| value)
    };
    match (command, last) {
        ("PING", last) => Line::Ping(last.unwrap_or_default().into()),
        ("001", _) => Line::Welcome,
        ("ROOMSTATE", _) => Line::Joined,
        ("RECONNECT", _) => Line::Reconnect,
        ("NOTICE", Some(text)) => Line::Notice(clean(text, MAX_TEXT)),
        ("CLEARMSG", _) => Line::Delete(tag("target-msg-id").unwrap_or_default().into()),
        // Without a user, the last parameter is the channel.
        ("CLEARCHAT", Some(last)) if last.starts_with('#') => Line::ClearAll,
        ("CLEARCHAT", Some(login)) => Line::ClearUser(login.into()),
        ("PRIVMSG", Some(text)) => {
            let login = source.split('!').next().unwrap_or_default();
            // "/me does this" arrives between two marks.
            let text = text.strip_prefix("\u{1}ACTION ").unwrap_or(text);
            let text = clean(text, MAX_TEXT);
            if login.is_empty() || text.is_empty() {
                return Line::Other;
            }
            let shown = clean(&unescape(tag("display-name").unwrap_or_default()), MAX_NAME);
            let color = tag("color").and_then(|c| c.strip_prefix('#'));
            // `from_str_radix` would take a sign.
            let color = color.filter(|c| c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit()));
            Line::Message(Message {
                id: tag("id").unwrap_or_default().into(),
                login: login.into(),
                name: if shown.is_empty() {
                    clean(login, MAX_NAME)
                } else {
                    shown
                },
                color: color
                    .and_then(|c| u32::from_str_radix(c, 16).ok())
                    .map_or_else(|| own_color(login), readable),
                text,
            })
        }
        _ => Line::Other,
    }
}

/// The value of a tag, as IRCv3 writes it.
fn unescape(value: &str) -> String {
    let mut out = String::new();
    let mut chars = value.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('s') => out.push(' '),
                Some(':') => out.push(';'),
                Some('r' | 'n') | None => {}
                Some(c) => out.push(c),
            },
            c => out.push(c),
        }
    }
    out
}

/// Mixed with white until it can be read on black.
fn readable(rgb: u32) -> u32 {
    let parts = [rgb >> 16 & 0xff, rgb >> 8 & 0xff, rgb & 0xff];
    let light = (parts[0] * 299 + parts[1] * 587 + parts[2] * 114) / 1000;
    let white = 140u32.saturating_sub(light) * 255 / (255 - light.min(254));
    let mix = parts.map(|p| p + (255 - p) * white / 255);
    mix[0] << 16 | mix[1] << 8 | mix[2]
}

/// For someone who chose no color: always the same one.
fn own_color(login: &str) -> u32 {
    const COLORS: [u32; 6] = [0xff7f7f, 0x7fc8ff, 0x8fe388, 0xffc66b, 0xd9a0ff, 0x6fe0d0];
    let sum = login
        .bytes()
        .fold(0usize, |s, b| s * 31 % 9973 + b as usize);
    COLORS[sum % COLORS.len()]
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum State {
    #[default]
    Connecting,
    /// The channel says nothing until it exists.
    Joining,
    Live,
    /// Tried again later.
    Offline,
    /// YouTube will not answer better until the user does something.
    Stopped(youtube::Problem),
}

/// What the reading thread fills and the panel draws.
#[derive(Default)]
struct Log {
    state: State,
    messages: VecDeque<Message>,
    /// Last word of the server.
    notice: String,
    /// Changed since it was drawn. The panel is woken once for many messages.
    dirty: bool,
}

impl Log {
    /// Returns false when nothing visible changed.
    fn apply(&mut self, line: Line) -> bool {
        let before = self.messages.len();
        match line {
            Line::Welcome => self.state = State::Joining,
            Line::Joined => {
                self.state = State::Live;
                self.notice.clear();
            }
            Line::Message(m) => {
                self.state = State::Live;
                self.messages.push_back(m);
                if self.messages.len() > MAX_MESSAGES {
                    self.messages.pop_front();
                }
            }
            Line::Delete(id) => {
                self.messages.retain(|m| m.id != id || id.is_empty());
                return self.messages.len() != before;
            }
            Line::ClearUser(login) => {
                self.messages.retain(|m| m.login != login);
                return self.messages.len() != before;
            }
            Line::ClearAll => self.messages.clear(),
            Line::Notice(text) => self.notice = text,
            Line::Ping(_) | Line::Reconnect | Line::Other => return false,
        }
        true
    }
}

#[cfg(windows)]
pub use win::{Chat, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::json::{Json, object, parse_json};
    use crate::logic::Rect;
    use crate::panel::{self, *};
    use std::ffi::c_void;
    use std::path::PathBuf;
    use std::ptr::{null, null_mut};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Condvar, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{E_ABORT, POINT, RECT, WIN32_ERROR};
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONULL, MonitorFromPoint};
    use windows::Win32::Networking::WinHttp::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, PCWSTR, Result, w};

    /// Between two drawings: a busy channel sends hundreds of messages per second.
    const BEAT: Duration = Duration::from_millis(250);
    /// The server speaks at least every five minutes or so.
    const SILENCE: u32 = 6 * 60_000;
    /// One WebSocket message holds a few lines. Past this, it is not Twitch.
    const MAX_FRAME: usize = 256 << 10;

    const SIZE: (f32, f32) = (300.0, 380.0);
    const HEADER: f32 = 34.0;
    const PAD: f32 = 12.0;
    /// Room for the link of a stream.
    const MAX_DRAFT: usize = 200;

    /// The panel and its thread. Dropping it closes the panel and the connection.
    pub struct Chat {
        waker: Option<Waker>,
        quit: Arc<AtomicBool>,
    }

    impl Chat {
        /// `file` keeps the channel and the place: `store::path("chat.json")`. With a channel in
        /// it, the chat connects at once. `key` is for YouTube, as `Config::sealed` gives it.
        /// `closed` runs when the user closes the panel.
        pub fn start(
            french: bool,
            key: Option<String>,
            file: Option<PathBuf>,
            closed: impl FnOnce() + Send + 'static,
        ) -> Chat {
            Self::start_on(french, key, file, None, closed)
        }

        fn start_on(
            french: bool,
            key: Option<String>,
            file: Option<PathBuf>,
            channel_name: Option<String>,
            closed: impl FnOnce() + Send + 'static,
        ) -> Chat {
            let (tx, rx) = channel();
            let quit = Arc::new(AtomicBool::new(false));
            let stopped = quit.clone();
            std::thread::spawn(move || {
                let waker = Waker::here();
                let _ = tx.send(waker);
                match run(french, key, file, channel_name, waker, &stopped) {
                    Ok(true) => closed(),
                    Ok(false) => {}
                    Err(e) => {
                        crate::log(&format!("chat stopped: {e}"));
                        closed();
                    }
                }
            });
            Chat {
                waker: rx.recv().ok(),
                quit,
            }
        }
    }

    impl Drop for Chat {
        fn drop(&mut self) {
            self.quit.store(true, Ordering::SeqCst);
            if let Some(waker) = self.waker {
                waker.wake();
            }
        }
    }

    struct Ui {
        french: bool,
        /// Still encrypted.
        key: Option<String>,
        file: Option<PathBuf>,
        panel: Panel,
        /// Corner of the panel, in pixels of the desktop.
        at: (i32, i32),
        channel: String,
        /// What is typed, while the channel is being chosen.
        draft: Option<String>,
        reader: Option<Reader>,
        /// From the corner to the pointer, and where the button went down.
        drag: Option<(POINT, POINT)>,
        moved: bool,
    }

    /// Returns true when the user closed the panel.
    fn run(
        french: bool,
        key: Option<String>,
        file: Option<PathBuf>,
        asked: Option<String>,
        waker: Waker,
        quit: &AtomicBool,
    ) -> Result<bool> {
        let saved = file.as_ref().and_then(|f| std::fs::read(f).ok());
        let saved = saved.and_then(|b| parse_json(&b)).unwrap_or(Json::Null);
        let place = |key| saved.number(key).map(|n| n as i32);
        let channel = asked.or_else(|| source(saved.str("channel")?));
        let mut ui = Ui {
            french,
            key,
            file,
            panel: Panel::new(Options::default())?,
            at: (
                place("x").unwrap_or(i32::MIN),
                place("y").unwrap_or(i32::MIN),
            ),
            channel: String::new(),
            draft: None,
            reader: None,
            drag: None,
            moved: false,
        };
        ui.keep_on_screen()?;
        match channel {
            Some(channel) => ui.join(channel, waker),
            None => ui.edit()?,
        }
        ui.draw()?;
        let mut drawn = Instant::now();
        let mut late = false;
        loop {
            let left = late.then(|| BEAT.saturating_sub(drawn.elapsed()));
            let Some(events) = panel::wait(left) else {
                return Ok(false);
            };
            if quit.load(Ordering::SeqCst) {
                return Ok(false);
            }
            let mut now = false;
            for (window, input) in events {
                if input == Input::Wake {
                    late = true;
                } else if window == ui.panel.window {
                    match ui.input(input, waker)? {
                        Next::Close => return Ok(true),
                        Next::Draw => now = true,
                        Next::Nothing => {}
                    }
                }
            }
            if now || (late && drawn.elapsed() >= BEAT) {
                ui.draw()?;
                drawn = Instant::now();
                late = false;
            }
        }
    }

    enum Next {
        Nothing,
        Draw,
        Close,
    }

    fn pointer() -> POINT {
        let mut at = POINT::default();
        let _ = unsafe { GetCursorPos(&mut at) };
        at
    }

    fn pressed(key: VIRTUAL_KEY) -> bool {
        unsafe { GetKeyState(key.0 as i32) < 0 }
    }

    fn close_button() -> Rect {
        Rect {
            x: SIZE.0 - HEADER,
            y: 0.0,
            w: HEADER,
            h: HEADER,
        }
    }

    impl Ui {
        fn join(&mut self, channel: String, waker: Waker) {
            // The previous connection ends when it is replaced.
            self.reader = Some(Reader::start(&channel, self.key.clone(), waker));
            self.channel = channel;
        }

        /// The panel takes the keyboard only while a name is typed.
        fn keyboard(&mut self, keyboard: bool) -> Result<()> {
            self.panel = Panel::new(Options {
                keyboard,
                ..Default::default()
            })?;
            self.drag = None;
            self.place()
        }

        fn edit(&mut self) -> Result<()> {
            self.draft = Some(self.channel.clone());
            self.keyboard(true)?;
            self.draw()?;
            // Windows may refuse: a click in the panel then gives it the keyboard.
            let _ = unsafe { SetForegroundWindow(self.panel.window) };
            Ok(())
        }

        fn input(&mut self, input: Input, waker: Waker) -> Result<Next> {
            match input {
                Input::Down(..) => {
                    let mut r = RECT::default();
                    unsafe { GetWindowRect(self.panel.window, &mut r)? };
                    let at = pointer();
                    let grip = POINT {
                        x: at.x - r.left,
                        y: at.y - r.top,
                    };
                    self.drag = Some((grip, at));
                    self.moved = false;
                }
                Input::Move(..) => {
                    let Some((grip, start)) = self.drag else {
                        return Ok(Next::Nothing);
                    };
                    if unsafe { GetKeyState(VK_LBUTTON.0 as i32) } >= 0 {
                        // The release went to another window.
                        self.drag = None;
                        return Ok(Next::Nothing);
                    }
                    let at = pointer();
                    // A click may shake a little.
                    self.moved |= (at.x - start.x).abs().max((at.y - start.y).abs()) > 4;
                    let to = (at.x - grip.x, at.y - grip.y);
                    if self.moved && to != self.at {
                        self.at = to;
                        self.place()?;
                    }
                }
                Input::Up(x, y) if self.drag.take().is_some() => {
                    if self.moved {
                        self.keep_on_screen()?;
                        self.save();
                        return Ok(Next::Draw);
                    }
                    if close_button().contains(x, y) {
                        return Ok(Next::Close);
                    }
                    if y < HEADER && self.draft.is_none() {
                        self.edit()?;
                    }
                }
                Input::Text(c) => {
                    if let Some(draft) = &mut self.draft
                        && draft.len() < MAX_DRAFT
                    {
                        draft.push(c);
                        return Ok(Next::Draw);
                    }
                }
                // Ctrl with Alt is how some keyboards type a character.
                Input::Key(VK_V) if pressed(VK_CONTROL) && !pressed(VK_MENU) => {
                    if let Some(draft) = &mut self.draft
                        && let Some(text) = crate::clipboard::read_text(self.panel.window)
                    {
                        let room = MAX_DRAFT.saturating_sub(draft.len());
                        let text = text.trim().chars().filter(|c| !c.is_control());
                        draft.extend(text.take(room));
                        return Ok(Next::Draw);
                    }
                }
                Input::Key(key) if self.draft.is_some() => return self.key(key, waker),
                Input::Screen => {
                    self.keep_on_screen()?;
                    return Ok(Next::Draw);
                }
                Input::Close => return Ok(Next::Close),
                _ => {}
            }
            Ok(Next::Nothing)
        }

        fn key(&mut self, key: VIRTUAL_KEY, waker: Waker) -> Result<Next> {
            let draft = self.draft.get_or_insert_default();
            match key {
                VK_BACK => {
                    draft.pop();
                }
                VK_RETURN => {
                    let Some(channel) = source(draft) else {
                        return Ok(Next::Nothing);
                    };
                    self.draft = None;
                    self.keyboard(false)?;
                    if channel != self.channel || self.reader.as_ref().is_none_or(Reader::stopped) {
                        self.join(channel, waker);
                        self.save();
                    }
                }
                VK_ESCAPE if self.channel.is_empty() => return Ok(Next::Close),
                VK_ESCAPE => {
                    self.draft = None;
                    self.keyboard(false)?;
                }
                _ => return Ok(Next::Nothing),
            }
            Ok(Next::Draw)
        }

        fn place(&mut self) -> Result<()> {
            self.panel.place(self.at.0, self.at.1, SIZE.0, SIZE.1)
        }

        /// Back to the corner of the main screen when the header cannot be reached.
        fn keep_on_screen(&mut self) -> Result<()> {
            let s = self.panel.scale();
            let (w, middle) = ((SIZE.0 * s) as i32, (HEADER * s / 2.0) as i32);
            let header = POINT {
                x: self.at.0.saturating_add(w / 2),
                y: self.at.1.saturating_add(middle),
            };
            if unsafe { MonitorFromPoint(header, MONITOR_DEFAULTTONULL) }.is_invalid() {
                let mut area = RECT::default();
                let to = Some((&raw mut area).cast());
                unsafe {
                    SystemParametersInfoW(SPI_GETWORKAREA, 0, to, Default::default())?;
                }
                self.at = (area.right - w - middle, area.top + 4 * middle);
            }
            self.place()
        }

        fn save(&self) {
            let content = object([
                ("channel", self.channel[..].into()),
                ("x", Json::Number(self.at.0.into())),
                ("y", Json::Number(self.at.1.into())),
            ]);
            if let Some(file) = &self.file
                && let Err(e) = crate::store::replace_file(file, content.to_string().as_bytes())
            {
                crate::log(&format!("chat not saved: {e}"));
            }
        }

        fn draw(&mut self) -> Result<()> {
            let say = |fr: &'static str, en: &'static str| if self.french { fr } else { en };
            let gray = color(0xa0a0a8, 1.0);
            let small = Text {
                size: 12.0,
                color: gray,
                wrap: true,
                ..Default::default()
            };
            let inner = SIZE.0 - 2.0 * PAD;
            let row = |y: f32, h: f32| Rect {
                x: PAD,
                y,
                w: inner,
                h,
            };
            let log = self.reader.as_ref().map(|r| r.log.clone());
            let mut log = log.as_ref().map(|l| l.lock().unwrap());
            if let Some(log) = &mut log {
                log.dirty = false;
            }
            self.panel.draw(|c| {
                let all = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: c.w,
                    h: c.h,
                };
                c.fill(all, 16.0, color(0x101014, 0.92));
                let title = Text {
                    bold: true,
                    ..Default::default()
                };
                let mut header = row(0.0, HEADER);
                header.w -= HEADER;
                let cross = Text {
                    align: Align::Center,
                    color: gray,
                    ..title
                };
                c.text("✕", close_button(), &cross);
                if let Some(draft) = &self.draft {
                    c.text(say("Chat Twitch ou YouTube", "Twitch or YouTube chat"), header, &title);
                    let field = row(HEADER + 6.0, 32.0);
                    c.fill(field, 8.0, color(0xffffff, 0.1));
                    let typed = Rect {
                        x: field.x + 10.0,
                        w: field.w - 20.0,
                        ..field
                    };
                    c.text(&format!("{draft}▏"), typed, &Text::default());
                    let help = say(
                        "Clique ici, tape le nom d'une chaîne Twitch ou colle le lien d'un direct YouTube, puis Entrée. Le chat est en lecture seule. YouTube demande une clé, à mettre dans Réglages, page Streaming.",
                        "Click here, type the name of a Twitch channel or paste the link of a YouTube stream, then Enter. The chat is read-only. YouTube needs a key, set in Settings, Streaming page.",
                    );
                    c.text(help, row(HEADER + 48.0, 100.0), &small);
                    return;
                }
                c.text(&self.channel, header, &title);
                let Some(log) = &log else { return };
                let state = match log.state {
                    State::Live => "",
                    State::Connecting => say("Connexion…", "Connecting…"),
                    State::Joining => say(
                        "En attente de la chaîne. Vérifie son nom si rien ne vient.",
                        "Waiting for the channel. Check its name if nothing comes.",
                    ),
                    State::Offline => youtube::Problem::Offline.text(self.french),
                    State::Stopped(problem) => problem.text(self.french),
                };
                let mut bottom = c.h - PAD;
                let status = if log.notice.is_empty() { state } else { &log.notice };
                let status = match status {
                    "" if log.messages.is_empty() => say("Aucun message pour l'instant.", "No message yet."),
                    status => status,
                };
                if !status.is_empty() {
                    let h = c.measure(status, inner, &small).1.min(60.0);
                    bottom -= h;
                    c.text(status, row(bottom, h), &small);
                    bottom -= 6.0;
                }
                let body = Text {
                    wrap: true,
                    ..Default::default()
                };
                for m in log.messages.iter().rev() {
                    // Stacked accents could make one message as tall as the panel.
                    let h = c.measure(&m.text, inner, &body).1.min(120.0);
                    let top = bottom - h - 16.0;
                    if top < HEADER {
                        break;
                    }
                    let name = Text {
                        size: 12.0,
                        bold: true,
                        color: color(m.color, 1.0),
                        ..Default::default()
                    };
                    c.text(&m.name, row(top, 16.0), &name);
                    c.text(&m.text, row(top + 16.0, h), &body);
                    bottom = top - 6.0;
                }
            })
        }
    }

    /// One connection, tried again until this is dropped.
    struct Reader {
        log: Arc<Mutex<Log>>,
        stop: Arc<Stop>,
    }

    #[derive(Default)]
    struct Stop {
        asked: Mutex<(bool, Option<Arc<Socket>>)>,
        wake: Condvar,
    }

    impl Reader {
        /// Nothing more will come from it.
        fn stopped(&self) -> bool {
            matches!(self.log.lock().unwrap().state, State::Stopped(_))
        }

        fn start(channel: &str, key: Option<String>, waker: Waker) -> Reader {
            let (log, stop) = (Arc::<Mutex<Log>>::default(), Arc::<Stop>::default());
            let (channel, theirs, stopped) = (channel.to_owned(), log.clone(), stop.clone());
            std::thread::spawn(move || {
                if let Some(id) = youtube::video_id(&channel) {
                    let problem = follow(&id, key.as_deref(), &theirs, &stopped, waker);
                    return tell(&theirs, waker, |log| {
                        log.state = State::Stopped(problem);
                        true
                    });
                }
                let mut pause = 2;
                while !stopped.asked.lock().unwrap().0 {
                    let begun = Instant::now();
                    // The network, the server: nothing to do but to try again.
                    let _ = listen(&channel, &theirs, &stopped, waker);
                    let mut asked = stopped.asked.lock().unwrap();
                    asked.1 = None;
                    if asked.0 {
                        return;
                    }
                    // A connection that held is not a failing one.
                    if begun.elapsed() > Duration::from_secs(120) {
                        pause = 2;
                    }
                    tell(&theirs, waker, |log| {
                        log.state = State::Offline;
                        true
                    });
                    let wait = Duration::from_secs(pause);
                    drop(stopped.wake.wait_timeout_while(asked, wait, |a| !a.0));
                    pause = (pause * 2).min(120);
                }
            });
            Reader { log, stop }
        }
    }

    impl Drop for Reader {
        fn drop(&mut self) {
            let mut asked = self.stop.asked.lock().unwrap();
            asked.0 = true;
            if let Some(socket) = asked.1.take() {
                // The server answers with its own close, which ends the pending reading.
                socket.shutdown();
            }
            self.stop.wake.notify_all();
        }
    }

    fn tell(log: &Mutex<Log>, waker: Waker, change: impl FnOnce(&mut Log) -> bool) {
        let mut log = log.lock().unwrap();
        if change(&mut log) && !std::mem::replace(&mut log.dirty, true) {
            waker.wake();
        }
    }

    /// Reads the chat of a stream on YouTube until something ends it, or nobody wants it.
    fn follow(
        id: &str,
        key: Option<&str>,
        log: &Mutex<Log>,
        stop: &Stop,
        waker: Waker,
    ) -> youtube::Problem {
        use youtube::Problem;
        let Some(key) = key else {
            return Problem::NoKey;
        };
        let Some(header) = crate::config::unseal(key).and_then(|k| youtube::header(&k)) else {
            return Problem::BadKey;
        };
        let wanted = || !stop.asked.lock().unwrap().0;
        let ask = |url: &str| match crate::net::request("GET", url, &header, &[], &wanted) {
            Ok(r) if r.status == 200 => parse_json(&r.body).ok_or(Problem::Offline),
            Ok(r) => Err(Problem::read(r.status, &r.body)),
            Err(_) => Err(Problem::Offline),
        };
        let (mut chat, mut token) = (None::<String>, None::<String>);
        let mut pause = youtube::BEAT;
        while wanted() {
            let page = match &chat {
                Some(chat) => ask(&youtube::messages_url(chat, token.as_deref()))
                    .map(|json| Some(youtube::read_page(&json))),
                None => ask(&youtube::video_url(id)).map(|json| {
                    chat = youtube::chat_id(&json).map(Into::into);
                    None
                }),
            };
            let wait = match page {
                Ok(None) if chat.is_none() => return Problem::NotLive,
                Ok(None) => continue,
                Ok(Some(page)) => {
                    tell(log, waker, |log| {
                        let back = log.state != State::Live;
                        log.state = State::Live;
                        let lines = page.lines.into_iter();
                        lines.fold(back, |changed, line| log.apply(line) | changed)
                    });
                    if page.ended {
                        return Problem::Ended;
                    }
                    token = page.next.or(token);
                    pause = youtube::BEAT;
                    page.wait
                }
                Err(Problem::Offline) => {
                    tell(log, waker, |log| {
                        std::mem::replace(&mut log.state, State::Offline) != State::Offline
                    });
                    let wait = pause;
                    pause = (pause * 2).min(youtube::MAX_WAIT);
                    wait
                }
                Err(problem) => return problem,
            };
            let asked = stop.asked.lock().unwrap();
            drop(stop.wake.wait_timeout_while(asked, wait, |a| !a.0));
        }
        Problem::Ended
    }

    /// Returns once the connection is over.
    fn listen(channel: &str, log: &Mutex<Log>, stop: &Stop, waker: Waker) -> Result<()> {
        let socket = Arc::new(Socket::open()?);
        {
            let mut asked = stop.asked.lock().unwrap();
            if asked.0 {
                return Ok(());
            }
            asked.1 = Some(socket.clone());
        }
        // A "justinfan" name reads without an account. Any number will do.
        let number = std::process::id() % 90_000 + 10_000;
        socket.send("CAP REQ :twitch.tv/tags twitch.tv/commands")?;
        socket.send(&format!("NICK justinfan{number}"))?;
        let mut frame = Vec::new();
        while socket.receive(&mut frame)? {
            if stop.asked.lock().unwrap().0 {
                return Ok(());
            }
            for line in String::from_utf8_lossy(&frame).split("\r\n") {
                match read_line(line) {
                    Line::Ping(text) => socket.send(&format!("PONG :{text}"))?,
                    Line::Reconnect => return Ok(()),
                    line => {
                        if line == Line::Welcome {
                            socket.send(&format!("JOIN #{channel}"))?;
                        }
                        tell(log, waker, |log| log.apply(line));
                    }
                }
            }
        }
        Ok(())
    }

    struct Handle(*mut c_void);

    impl Handle {
        fn new(raw: *mut c_void) -> Result<Handle> {
            if raw.is_null() {
                Err(Error::from_thread())
            } else {
                Ok(Handle(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    /// Fields are closed in this order.
    struct Socket {
        socket: Handle,
        _connection: Handle,
        _session: Handle,
    }

    // SAFETY: a WebSocket handle takes one reading and one sending at once, from any thread. Only
    // the reading thread reads; a `shutdown` during a `send` is refused by Windows.
    unsafe impl Send for Socket {}
    unsafe impl Sync for Socket {}

    impl Socket {
        fn open() -> Result<Socket> {
            // SAFETY: every handle outlives its uses.
            unsafe {
                let session = Handle::new(WinHttpOpen(
                    w!("orbit"),
                    WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                    PCWSTR::null(),
                    PCWSTR::null(),
                    0,
                ))?;
                WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 10_000)?;
                let host = w!("irc-ws.chat.twitch.tv");
                let connection = Handle::new(WinHttpConnect(session.0, host, 443, 0))?;
                let request = Handle::new(WinHttpOpenRequest(
                    connection.0,
                    w!("GET"),
                    w!("/"),
                    PCWSTR::null(),
                    PCWSTR::null(),
                    null(),
                    WINHTTP_FLAG_SECURE,
                ))?;
                WinHttpSetOption(Some(request.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None)?;
                WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
                WinHttpReceiveResponse(request.0, null_mut())?;
                // The answer came: from now on, silence is normal.
                let silence = SILENCE.to_ne_bytes();
                WinHttpSetOption(
                    Some(request.0),
                    WINHTTP_OPTION_RECEIVE_TIMEOUT,
                    Some(&silence),
                )?;
                // Fails if the server did not accept.
                let socket = Handle::new(WinHttpWebSocketCompleteUpgrade(request.0, None))?;
                let _ = WinHttpSetOption(
                    Some(socket.0),
                    WINHTTP_OPTION_RECEIVE_TIMEOUT,
                    Some(&silence),
                );
                Ok(Socket {
                    socket,
                    _connection: connection,
                    _session: session,
                })
            }
        }

        fn send(&self, line: &str) -> Result<()> {
            let kind = WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE;
            let line = format!("{line}\r\n");
            WIN32_ERROR(unsafe { WinHttpWebSocketSend(self.socket.0, kind, Some(line.as_bytes())) })
                .ok()
        }

        fn shutdown(&self) {
            let status = WINHTTP_WEB_SOCKET_SUCCESS_CLOSE_STATUS.0 as u16;
            unsafe { WinHttpWebSocketShutdown(self.socket.0, status, None, 0) };
        }

        /// Waits for the next message, and replaces `frame` with it. False once closed.
        fn receive(&self, frame: &mut Vec<u8>) -> Result<bool> {
            frame.clear();
            let mut chunk = [0u8; 8192];
            loop {
                let (mut read, mut kind) = (0, WINHTTP_WEB_SOCKET_BUFFER_TYPE::default());
                let (to, room) = (chunk.as_mut_ptr().cast(), chunk.len() as u32);
                // SAFETY: Windows writes at most `room` bytes in `chunk`.
                WIN32_ERROR(unsafe {
                    WinHttpWebSocketReceive(self.socket.0, to, room, &mut read, &mut kind)
                })
                .ok()?;
                if kind == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
                    return Ok(false);
                }
                frame.extend_from_slice(&chunk[..read as usize]);
                if frame.len() > MAX_FRAME {
                    return Err(E_ABORT.into());
                }
                if kind == WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE
                    || kind == WINHTTP_WEB_SOCKET_BINARY_MESSAGE_BUFFER_TYPE
                {
                    return Ok(true);
                }
            }
        }
    }

    /// `--probe-chat [channel or link]`: shows the panel for a minute, with the saved key for
    /// YouTube. Saves nothing, logs no message.
    pub fn probe() {
        let asked = std::env::args().skip_while(|a| a != "--probe-chat").nth(1);
        let asked = asked.and_then(|name| source(&name));
        let (tx, rx) = channel();
        let config = crate::config::Config::load(crate::store::path(""));
        let key = config.sealed(crate::config::CHAT_KEY);
        let chat = Chat::start_on(true, key, None, asked, move || {
            let _ = tx.send(());
        });
        let closed = rx.recv_timeout(Duration::from_secs(60)).is_ok();
        drop(chat);
        crate::log(&format!("probe chat: closed by the user: {closed}"));
        // Time for the connection to say goodbye.
        std::thread::sleep(Duration::from_secs(1));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn message(line: &str) -> Message {
        match read_line(line) {
            Line::Message(m) => m,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn channel_names() {
        for typed in [
            "Foo_1",
            " #foo_1 ",
            "https://www.twitch.tv/Foo_1/",
            "twitch.tv/foo_1",
        ] {
            assert_eq!(channel_name(typed).as_deref(), Some("foo_1"), "{typed}");
        }
        for wrong in [
            "",
            "#",
            "a b",
            "a,#b",
            "a\r\nQUIT",
            "é",
            "x/videos",
            &"a".repeat(26),
        ] {
            assert_eq!(channel_name(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn sources() {
        let link = source("https://www.youtube.com/watch?v=aB3-_xyz012").unwrap();
        assert_eq!(link, "youtu.be/aB3-_xyz012");
        assert_eq!(source(&link).as_ref(), Some(&link));
        assert_eq!(source("twitch.tv/Foo").as_deref(), Some("foo"));
        assert_eq!(source("youtube.com/@foo"), None);
    }

    #[test]
    fn messages() {
        let m = message(
            "@badge-info=;color=#0000FF;display-name=Zo\\sé;id=abc;user-id=1 :zoe!zoe@zoe.tmi.twitch.tv PRIVMSG #foo :hi :) https://a.b",
        );
        assert_eq!(
            (&m.id[..], &m.login[..], &m.name[..]),
            ("abc", "zoe", "Zo é")
        );
        assert_eq!(m.text, "hi :) https://a.b");
        assert_ne!(m.color, 0x0000ff);
        let m = message(":zoe!z@z PRIVMSG #foo :\u{1}ACTION waves\u{202e}\u{1}");
        assert_eq!((&m.name[..], &m.text[..]), ("zoe", "waves"));
        assert_eq!(m.color, own_color("zoe"));
        let long = message(&format!(":z PRIVMSG #foo :{}", "é".repeat(4000)));
        assert_eq!(long.text.chars().count(), MAX_TEXT);
        assert_eq!(
            message("@color=#zzzzzz :z PRIVMSG #a :b").color,
            own_color("z")
        );
        assert_eq!(
            message("@color=#+12345 :z PRIVMSG #a :b").color,
            own_color("z")
        );
    }

    #[test]
    fn other_lines() {
        assert_eq!(
            read_line("PING :tmi.twitch.tv"),
            Line::Ping("tmi.twitch.tv".into())
        );
        assert_eq!(
            read_line(":tmi.twitch.tv 001 justinfan1 :Welcome, GLHF!"),
            Line::Welcome
        );
        assert_eq!(
            read_line("@slow=0 :tmi.twitch.tv ROOMSTATE #foo"),
            Line::Joined
        );
        assert_eq!(read_line(":tmi.twitch.tv RECONNECT"), Line::Reconnect);
        assert_eq!(read_line(":tmi.twitch.tv CLEARCHAT #foo"), Line::ClearAll);
        assert_eq!(
            read_line(":tmi.twitch.tv CLEARCHAT #foo :zoe"),
            Line::ClearUser("zoe".into())
        );
        assert_eq!(
            read_line("@login=zoe;target-msg-id=abc :tmi.twitch.tv CLEARMSG #foo :hi"),
            Line::Delete("abc".into())
        );
        for odd in [
            "",
            "@",
            "@a",
            ":",
            ": ",
            "@a=b :c",
            " : ",
            "PRIVMSG",
            "PRIVMSG #a :",
            "é :é",
        ] {
            assert_eq!(read_line(odd), Line::Other, "{odd:?}");
        }
    }

    #[test]
    fn colors_are_readable() {
        for rgb in [0, 0x0000ff, 0x8a2be2, 0xffffff, 0x00ff00] {
            let c = readable(rgb);
            let light = ((c >> 16) * 299 + (c >> 8 & 0xff) * 587 + (c & 0xff) * 114) / 1000;
            assert!(c <= 0xffffff && light >= 135, "{rgb:x} {c:x} {light}");
        }
        assert_eq!(readable(0xffff00), 0xffff00);
    }

    #[test]
    fn the_log_is_bounded_and_moderated() {
        let mut log = Log::default();
        for i in 0..200 {
            assert!(log.apply(read_line(&format!("@id={i} :u{} PRIVMSG #a :b", i % 2))));
        }
        assert_eq!(log.messages.len(), MAX_MESSAGES);
        assert!(log.apply(Line::Delete("199".into())));
        assert!(!log.apply(Line::Delete("199".into())));
        assert!(!log.apply(Line::Delete(String::new())));
        assert!(log.apply(Line::ClearUser("u0".into())));
        assert_eq!(log.messages.len(), MAX_MESSAGES / 2 - 1);
        log.apply(Line::ClearAll);
        assert!(log.messages.is_empty());
        assert!(!log.apply(Line::Other));
    }
}
