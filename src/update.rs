//! Tells when a newer version is on GitHub, and installs it on a click.
//!
//! Nothing reaches the network before the user agrees, which a small panel asks once. Then the
//! latest release is read once a day. The file it holds is checked against the fingerprint GitHub
//! made of it, and opened: `install.rs` closes the app, takes its place and starts it again.
//! A release has a tag such as `v0.6.0`, and only one `.exe`, of any name.

use crate::json::parse_json;

/// Where the releases are: "owner/name".
pub const REPO: &str = "falllou/orbit";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const MAX_PROGRAM: usize = 64 << 20;

#[derive(Clone, Debug, PartialEq)]
pub struct Release {
    /// Without the "v".
    pub version: String,
    url: String,
    size: usize,
    sha256: [u8; 32],
}

/// "v0.6.0" or "0.6.0", nothing else.
fn numbers(version: &str) -> Option<[u32; 3]> {
    let mut parts = version.strip_prefix('v').unwrap_or(version).split('.');
    let mut next = || {
        let part = parts.next()?;
        let digits = part.bytes().all(|b| b.is_ascii_digit());
        digits.then(|| part.parse().ok())?
    };
    let all = [next()?, next()?, next()?];
    parts.next().is_none().then_some(all)
}

fn newer(version: &str, than: &str) -> bool {
    numbers(version) > numbers(than)
}

/// The answer of GitHub about its latest release. `None` when it cannot be installed.
fn read_release(body: &[u8]) -> Option<Release> {
    let json = parse_json(body)?;
    let [major, minor, patch] = numbers(json.str("tag_name")?)?;
    let mut programs = json.list("assets").iter().filter(|a| {
        let name = a.str("name").unwrap_or_default().to_ascii_lowercase();
        name.ends_with(".exe")
    });
    let program = programs.next().filter(|_| programs.next().is_none())?;
    let hex = program.str("digest")?.strip_prefix("sha256:")?;
    if hex.len() != 64 || !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut sha256 = [0; 32];
    for (i, byte) in sha256.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&hex[2 * i..2 * i + 2], 16).ok()?;
    }
    let size = program.number("size")? as usize;
    // Not the name of the repository: GitHub gives the new one after a change.
    let url = program.str("browser_download_url")?;
    (url.starts_with("https://github.com/") && (1..=MAX_PROGRAM).contains(&size)).then(|| Release {
        version: format!("{major}.{minor}.{patch}"),
        url: url.into(),
        size,
        sha256,
    })
}

fn is_whole(release: &Release, program: &[u8]) -> bool {
    let hash = ring::digest::digest(&ring::digest::SHA256, program);
    program.len() == release.size && hash.as_ref() == release.sha256
}

/// What the user chose, kept in a file of two lines.
#[derive(Clone, Debug, Default, PartialEq)]
struct Choice {
    /// `None` until the question is answered.
    on: Option<bool>,
    /// The version put off: only the settings still offer it.
    put_off: String,
}

impl Choice {
    fn encode(&self) -> String {
        let on = match self.on {
            None => "",
            Some(true) => "on",
            Some(false) => "off",
        };
        format!("{on}\n{}", self.put_off)
    }

    fn decode(text: &str) -> Choice {
        let mut lines = text.lines();
        let on = match lines.next() {
            Some("on") => Some(true),
            Some("off") => Some(false),
            _ => None,
        };
        let put_off = lines.next().unwrap_or_default().into();
        Choice { on, put_off }
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{self, *};
    use crate::settings::{Kind, Page, Row, Section};
    use crate::{net, store};
    use std::path::PathBuf;
    use std::process::Command;
    use std::sync::mpsc::channel;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Shell::{
        QUNS_ACCEPTS_NOTIFICATIONS, QUNS_QUIET_TIME, SHQueryUserNotificationState,
    };
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, Result};

    pub const ON: &str = "update.on";
    /// Looks for a version, or installs the one found.
    pub const GO: &str = "update.go";
    const FILE: &str = "updates.txt";

    /// Not while the session starts.
    const FIRST: Duration = Duration::from_secs(60);
    const EVERY: Duration = Duration::from_secs(24 * 3600);
    const RETRY: Duration = Duration::from_secs(3600);
    /// Until a game, a film or a presentation may have ended.
    const LATER: Duration = Duration::from_secs(600);

    #[derive(Clone, Debug, Default, PartialEq)]
    enum State {
        #[default]
        Unknown,
        Checking,
        Latest,
        Unreachable,
        Found(Release),
        Getting(Release),
        Failed(Release),
    }

    #[derive(Default)]
    struct Shared {
        choice: Choice,
        state: State,
        /// The user clicked `GO`.
        go: bool,
        stop: bool,
    }

    impl Shared {
        fn save(&self) {
            let Some(path) = store::path(FILE) else {
                return;
            };
            if let Err(e) = store::replace_file(&path, self.choice.encode().as_bytes()) {
                crate::log(&format!("updates: choice not saved: {e}"));
            }
        }
    }

    pub struct Updates {
        shared: Arc<Mutex<Shared>>,
        waker: Waker,
        french: bool,
    }

    impl Updates {
        /// `notify` runs on a thread of the module after each change.
        pub fn start(french: bool, notify: impl Fn() + Send + Sync + 'static) -> Result<Updates> {
            let path = store::path(FILE);
            let text = path.and_then(|p| std::fs::read_to_string(p).ok());
            let shared = Arc::new(Mutex::new(Shared {
                choice: Choice::decode(&text.unwrap_or_default()),
                ..Default::default()
            }));
            let theirs = shared.clone();
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let waker = Waker::here();
                let _ = tx.send(waker);
                run(&theirs, waker, french, Arc::new(notify));
            });
            Ok(Updates {
                shared,
                waker: rx.recv().map_err(|_| Error::from(E_FAIL))?,
                french,
            })
        }

        pub fn set(&self, on: bool) {
            let mut shared = self.shared.lock().unwrap();
            shared.choice.on = Some(on);
            shared.save();
            self.waker.wake();
        }

        pub fn go(&self) {
            self.shared.lock().unwrap().go = true;
            self.waker.wake();
        }

        pub fn section(&self) -> Section {
            let shared = self.shared.lock().unwrap();
            describe(self.french, shared.choice.on == Some(true), &shared.state)
        }
    }

    impl Drop for Updates {
        fn drop(&mut self) {
            // The session can end while the lock is poisoned: nothing to save then.
            if let Ok(mut shared) = self.shared.lock() {
                shared.stop = true;
            }
            self.waker.wake();
        }
    }

    fn describe(french: bool, on: bool, state: &State) -> Section {
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let with = |fr, en, r: &Release| say(fr, en).replace("{}", &r.version);
        let status = match state {
            State::Unknown => String::new(),
            State::Checking => say("Recherche…", "Looking…").into(),
            State::Latest => {
                say("Tu as la dernière version.", "You have the latest version.").into()
            }
            State::Unreachable => say(
                "GitHub n'a pas donné de version. Réessaie plus tard.",
                "GitHub gave no version. Try again later.",
            )
            .into(),
            State::Found(r) => with("La {} est disponible.", "{} is available.", r),
            State::Getting(r) => with("Téléchargement de la {}…", "Downloading {}…", r),
            State::Failed(r) => with(
                "La {} n'a pas pu être installée.",
                "{} could not be installed.",
                r,
            ),
        };
        let label = match state {
            State::Found(_) | State::Getting(_) => say("Mettre à jour", "Update"),
            State::Failed(_) => say("Réessayer", "Try again"),
            _ => say("Chercher", "Look"),
        };
        let button = Kind::Button {
            label: label.into(),
            confirm: false,
        };
        let busy = matches!(state, State::Checking | State::Getting(_));
        let rows = vec![
            Row::new(
                ON,
                say("Prévenir des nouvelles versions", "Tell about new versions"),
                Kind::Switch(on),
            )
            .help(say(
                "ORBIT demande à GitHub une fois par jour. Rien ne s'installe sans ton accord.",
                "ORBIT asks GitHub once a day. Nothing is installed unless you agree.",
            )),
            Row::new(GO, say("Nouvelle version", "New version"), button)
                .help(&status)
                .when(!busy),
        ];
        Section::new(Page::About, say("Mises à jour", "Updates"), rows)
    }

    /// Where the new version waits to be opened.
    fn download_path() -> PathBuf {
        std::env::temp_dir().join("orbit-update.exe")
    }

    fn check(wanted: &dyn Fn() -> bool) -> State {
        let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
        match net::get(&url, wanted) {
            Ok(r) if r.status == 200 => match read_release(&r.body) {
                Some(found) if newer(&found.version, VERSION) => State::Found(found),
                Some(_) => State::Latest,
                None => {
                    crate::log("updates: the latest release cannot be installed");
                    State::Unreachable
                }
            },
            Ok(r) => {
                crate::log(&format!("updates: GitHub answered {}", r.status));
                State::Unreachable
            }
            Err(e) => {
                crate::log(&format!("updates: {e}"));
                State::Unreachable
            }
        }
    }

    /// Opens the new version, which asks this one to close.
    fn install(release: &Release, wanted: &dyn Fn() -> bool) -> std::result::Result<(), String> {
        let answer =
            net::download(&release.url, release.size, wanted).map_err(|e| e.to_string())?;
        if answer.status != 200 {
            return Err(format!("GitHub answered {}", answer.status));
        }
        if !is_whole(release, &answer.body) {
            return Err("not the file that was published".into());
        }
        let path = download_path();
        store::replace_file(&path, &answer.body)
            .and_then(|()| Command::new(&path).spawn())
            .map_err(|e| e.to_string())?;
        Ok(())
    }

    /// Gives up once its argument returns false.
    type Job = Box<dyn FnOnce(&dyn Fn() -> bool) -> State + Send>;

    /// What the panel shows.
    #[derive(Clone, Debug, PartialEq)]
    enum View {
        /// Whether to look for new versions.
        Ask,
        Offer(Release),
        Getting(Release),
        Failed(Release),
    }

    fn run(
        shared: &Arc<Mutex<Shared>>,
        waker: Waker,
        french: bool,
        notify: Arc<dyn Fn() + Send + Sync>,
    ) {
        let work = |job: Job| {
            let (shared, notify) = (shared.clone(), notify.clone());
            std::thread::spawn(move || {
                let wanted = || !shared.lock().unwrap().stop;
                let state = job(&wanted);
                shared.lock().unwrap().state = state;
                waker.wake();
                notify();
            });
        };
        let get = |release: Release| {
            shared.lock().unwrap().state = State::Getting(release.clone());
            notify();
            work(Box::new(move |wanted| match install(&release, wanted) {
                // Still here in a moment only if the new version could not take the place.
                Ok(()) => State::Found(release),
                Err(e) => {
                    crate::log(&format!("updates: {e}"));
                    State::Failed(release)
                }
            }));
        };
        let look = || {
            shared.lock().unwrap().state = State::Checking;
            notify();
            work(Box::new(check));
        };

        // Made only when there is something to show.
        let mut card: Option<Card> = None;
        // When to look, or to ask.
        let mut next = Some(Instant::now() + FIRST);
        // The check going on was not asked by a click: what it finds shows by itself.
        let mut by_itself = false;
        let mut was_on = shared.lock().unwrap().choice.on;
        loop {
            let left = next.map(|n| n.saturating_duration_since(Instant::now()));
            let Some(events) = panel::wait(left) else {
                return;
            };
            let (choice, state, go) = {
                let mut s = shared.lock().unwrap();
                if s.stop {
                    return;
                }
                (s.choice.clone(), s.state.clone(), std::mem::take(&mut s.go))
            };
            let busy = matches!(state, State::Checking | State::Getting(_));
            let mut view = card.as_ref().map(|c| c.view.clone());

            if choice.on != was_on {
                was_on = choice.on;
                next = (choice.on == Some(true)).then(Instant::now);
                view = view.filter(|v| *v != View::Ask);
            }
            if go && !busy {
                by_itself = false;
                match state.clone() {
                    State::Found(r) | State::Failed(r) => {
                        view = Some(View::Getting(r.clone()));
                        get(r);
                    }
                    _ => look(),
                }
            } else if !busy {
                // A check or a download may just have ended.
                match (&state, &view) {
                    (State::Found(r), None) if by_itself && r.version != choice.put_off => {
                        view = Some(View::Offer(r.clone()));
                    }
                    (State::Unreachable, _) if by_itself => {
                        next = next.map(|_| Instant::now() + RETRY);
                    }
                    (State::Failed(r), Some(View::Getting(_))) => {
                        view = Some(View::Failed(r.clone()));
                    }
                    (State::Found(_), Some(View::Getting(_))) => view = None,
                    _ => {}
                }
                by_itself = false;
            }
            if next.is_some_and(|n| n <= Instant::now()) {
                // The one that installed this version has ended by now.
                if !busy && !go {
                    let _ = std::fs::remove_file(download_path());
                }
                let free = matches!(
                    unsafe { SHQueryUserNotificationState() },
                    Ok(QUNS_ACCEPTS_NOTIFICATIONS | QUNS_QUIET_TIME)
                );
                if !free || busy || go || view.is_some() {
                    next = Some(Instant::now() + LATER);
                } else if choice.on.is_none() {
                    view = Some(View::Ask);
                    next = None;
                } else {
                    by_itself = true;
                    next = Some(Instant::now() + EVERY);
                    look();
                }
            }

            let clicked = card.as_mut().and_then(|c| c.hear(&events));
            // Not on what the panel no longer shows.
            if let Some(main) = clicked.filter(|_| card.as_ref().map(|c| &c.view) == view.as_ref())
            {
                match view.take() {
                    Some(View::Ask) => {
                        let mut s = shared.lock().unwrap();
                        s.choice.on = Some(main);
                        s.save();
                        drop(s);
                        waker.wake();
                        notify();
                    }
                    Some(View::Offer(r) | View::Failed(r)) if main => {
                        view = Some(View::Getting(r.clone()));
                        get(r);
                    }
                    Some(View::Offer(r) | View::Failed(r)) => {
                        let mut s = shared.lock().unwrap();
                        s.choice.put_off = r.version;
                        s.save();
                    }
                    other => view = other,
                }
            }

            let Some(view) = view else {
                card = None;
                continue;
            };
            let shown = match &mut card {
                Some(c) => c.set(view),
                None => Card::new(view, french).map(|c| card = Some(c)),
            };
            if let Err(e) = shown {
                // The graphics driver may have restarted. The settings still offer the version.
                crate::log(&format!("updates: not shown: {e}"));
                card = None;
            }
        }
    }

    const WIDTH: f32 = 372.0;
    const HEIGHT: f32 = 122.0;
    const MARGIN: f32 = 16.0;
    /// A panel that appears under the pointer must not take a click meant for what was there.
    const SETTLE: Duration = Duration::from_millis(500);
    /// To put off, to agree.
    const BUTTONS: [Rect; 2] = [
        Rect {
            x: 122.0,
            y: 78.0,
            w: 96.0,
            h: 30.0,
        },
        Rect {
            x: 226.0,
            y: 78.0,
            w: 130.0,
            h: 30.0,
        },
    ];

    struct Card {
        panel: Panel,
        view: View,
        since: Instant,
        hover: Option<usize>,
        pressed: Option<usize>,
        french: bool,
    }

    impl Card {
        fn new(view: View, french: bool) -> Result<Card> {
            let mut card = Card {
                panel: Panel::new(Options::default())?,
                view,
                since: Instant::now(),
                hover: None,
                pressed: None,
                french,
            };
            card.place()?;
            card.draw()?;
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE;
            let window = card.panel.window;
            unsafe { SetWindowPos(window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags)? };
            Ok(card)
        }

        fn set(&mut self, view: View) -> Result<()> {
            if self.view != view {
                self.view = view;
                self.since = Instant::now();
                self.pressed = None;
            }
            self.draw()
        }

        /// The button clicked: whether it is the one that agrees.
        fn hear(&mut self, events: &[(windows::Win32::Foundation::HWND, Input)]) -> Option<bool> {
            let hit = |x, y| BUTTONS.iter().position(|b| b.contains(x, y));
            let mut clicked = None;
            for (_, input) in events {
                match *input {
                    Input::Move(x, y) => self.hover = hit(x, y),
                    Input::Leave => self.hover = None,
                    Input::Down(x, y) => self.pressed = hit(x, y),
                    Input::Up(x, y) => {
                        let pressed = self.pressed.take();
                        if pressed.is_some()
                            && pressed == hit(x, y)
                            && self.since.elapsed() > SETTLE
                        {
                            clicked = pressed.map(|b| b == 1);
                        }
                    }
                    Input::Screen => {
                        if let Err(e) = self.place() {
                            crate::log(&format!("updates: not moved: {e}"));
                        }
                    }
                    _ => {}
                }
            }
            clicked
        }

        /// In the corner of the screen in use.
        fn place(&mut self) -> Result<()> {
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
            self.panel.place(work.left, work.top, WIDTH, HEIGHT)?;
            let s = self.panel.scale();
            let x = work.right - ((WIDTH + MARGIN) * s) as i32;
            // Above the taskbar: reminders have the other corner.
            let y = work.bottom - ((HEIGHT + MARGIN) * s) as i32;
            self.panel.place(x, y, WIDTH, HEIGHT)
        }

        fn draw(&mut self) -> Result<()> {
            let say = |fr: &'static str, en: &'static str| if self.french { fr } else { en };
            let with = |fr, en, r: &Release| {
                say(fr, en)
                    .replace("{new}", &r.version)
                    .replace("{old}", VERSION)
            };
            let (title, text, buttons) = match &self.view {
                View::Ask => (
                    say(
                        "ORBIT demanderait à GitHub une fois par jour",
                        "ORBIT would ask GitHub once a day",
                    ),
                    say(
                        "Être prévenu quand une nouvelle version d'ORBIT sort ?",
                        "Be told when a new version of ORBIT is out?",
                    )
                    .into(),
                    Some([say("Non", "No"), say("Oui", "Yes")]),
                ),
                View::Offer(r) => (
                    say("Nouvelle version", "New version"),
                    with(
                        "ORBIT {new} est disponible. Tu as la {old}.",
                        "ORBIT {new} is available. You have {old}.",
                        r,
                    ),
                    Some([say("Plus tard", "Later"), say("Mettre à jour", "Update")]),
                ),
                View::Getting(r) => (
                    say("Téléchargement…", "Downloading…"),
                    with(
                        "ORBIT va se fermer, puis revenir tout seul en {new}.",
                        "ORBIT will close, then come back by itself as {new}.",
                        r,
                    ),
                    None,
                ),
                View::Failed(r) => (
                    say("Nouvelle version", "New version"),
                    with(
                        "La {new} n'a pas pu être installée. ORBIT reste en {old}.",
                        "{new} could not be installed. ORBIT stays at {old}.",
                        r,
                    ),
                    Some([say("Plus tard", "Later"), say("Réessayer", "Try again")]),
                ),
            };
            let hover = self.hover;
            self.panel.draw(|c| {
                let area = |x, y, w, h| Rect { x, y, w, h };
                let all = area(0.0, 0.0, c.w, c.h);
                let small = Text {
                    size: 12.0,
                    color: color(0xffffff, 0.6),
                    ..Default::default()
                };
                c.fill(all, 20.0, color(0x101014, 0.96));
                c.outline(all, 20.0, 1.0, color(0xffffff, 0.12));
                c.text(title, area(16.0, 12.0, WIDTH - 32.0, 18.0), &small);
                let big = Text {
                    size: 15.0,
                    bold: true,
                    wrap: true,
                    ..Default::default()
                };
                c.text(&text, area(16.0, 32.0, WIDTH - 32.0, 42.0), &big);
                let labels = buttons.into_iter().flatten();
                for (i, (r, label)) in BUTTONS.into_iter().zip(labels).enumerate() {
                    let main = i == 1;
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
            })
        }
    }

    /// `orbit.exe --probe-update`: what GitHub answers, and each panel in a picture of %TEMP%.
    pub fn probe() -> Result<()> {
        let found = check(&|| true);
        crate::log(&format!("updates: {VERSION} is here, GitHub: {found:?}"));
        let release = Release {
            version: "9.8.7".into(),
            url: String::new(),
            size: 0,
            sha256: [0; 32],
        };
        let views = [
            View::Ask,
            View::Offer(release.clone()),
            View::Getting(release.clone()),
            View::Failed(release),
        ];
        let mut card = Card::new(View::Ask, crate::when::french())?;
        for (i, view) in views.into_iter().enumerate() {
            card.set(view)?;
            let path = std::env::temp_dir().join(format!("orbit-update-{i}.bmp"));
            card.panel.save(&path)?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const HASH: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn answer(tag: &str, name: &str, digest: &str, url: &str) -> Vec<u8> {
        format!(
            r#"{{"tag_name":"{tag}","assets":[
                {{"name":"notes.txt","size":1,"digest":null,"browser_download_url":"x"}},
                {{"name":"{name}","size":3,"digest":"{digest}","browser_download_url":"{url}"}}]}}"#
        )
        .into_bytes()
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(newer("0.5.10", "0.5.9"));
        assert!(newer("v1.0.0", "0.99.99"));
        assert!(!newer("0.5.5", "0.5.5"));
        assert!(!newer("0.5.4", "0.5.5"));
        for bad in ["", "v", "1.2", "1.2.3.4", "1.2.3-beta", "+1.2.3", "1..3"] {
            assert_eq!(numbers(bad), None, "{bad}");
        }
        assert!(numbers(VERSION).is_some());
    }

    #[test]
    fn a_release_gives_its_program() {
        let url = "https://github.com/a/b/releases/download/v0.6.0/Any.EXE";
        let digest = format!("sha256:{HASH}");
        let r = read_release(&answer("v0.6.0", "Any.EXE", &digest, url)).unwrap();
        assert_eq!((&*r.version, &*r.url), ("0.6.0", url));
        assert!(is_whole(&r, b"abc"));
        assert!(!is_whole(&r, b"abd"));
        assert!(!is_whole(&r, b"abcd"));

        let refused = [
            answer("nightly", "a.exe", &digest, url),
            answer("v0.6.0", "a.zip", &digest, url),
            answer("v0.6.0", "a.exe", "", url),
            answer("v0.6.0", "a.exe", "sha256:12", url),
            answer("v0.6.0", "a.exe", &format!("sha256:é{}", &HASH[2..]), url),
            answer("v0.6.0", "a.exe", &digest, "http://github.com/a.exe"),
            answer(
                "v0.6.0",
                "a.exe",
                &digest,
                "https://github.com.evil.org/a.exe",
            ),
            b"{}".to_vec(),
            b"<html>".to_vec(),
        ];
        for body in refused {
            assert_eq!(read_release(&body), None);
        }
        // Which of two would it be?
        let two = String::from_utf8(answer("v0.6.0", "a.exe", &digest, url)).unwrap();
        let two = two.replace("notes.txt", "b.exe");
        assert_eq!(read_release(two.as_bytes()), None);
    }

    #[test]
    fn the_choice_reads_back() {
        for on in [None, Some(true), Some(false)] {
            let choice = Choice {
                on,
                put_off: "0.6.0".into(),
            };
            assert_eq!(Choice::decode(&choice.encode()), choice);
        }
        assert_eq!(Choice::decode(""), Choice::default());
    }
}
