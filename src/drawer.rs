//! A small browser that opens from the island, on sites the user pinned. Off by default. Saved in
//! %APPDATA%\ilot\drawer.json; cookies and sign-ins stay in %LOCALAPPDATA%\ilot\browser.
//!
//! WebView2 and its processes live only while the drawer is open, and sleep while it is hidden.
//! A page gets nothing from the island: no object, no messages, no developer tools, and no
//! permission without a yes in the part of the drawer that pages cannot draw on.

use crate::json::{Json, object, parse_json};
use crate::launcher::{Target, host};

const MAX_SITES: usize = 30;
/// In the units of `Canvas`.
const MIN: (f32, f32) = (360.0, 320.0);
const MAX: (f32, f32) = (4000.0, 4000.0);

#[derive(Clone, Debug, PartialEq)]
pub struct Site {
    /// Always https.
    pub link: String,
    pub name: String,
    /// Asks for the page made for phones.
    pub mobile: bool,
}

impl Site {
    /// Takes what the user typed or pasted, with or without `https://`. `None` for anything that
    /// is not https, and for what could pass for another site: an `@`, or a domain not in ASCII
    /// (browsers copy those in their `xn--` form, which is fine).
    pub fn new(text: &str, name: Option<&str>) -> Option<Site> {
        let text = text.trim();
        let full = if text.contains("://") {
            text.to_string()
        } else {
            format!("https://{text}")
        };
        let Target::Link(link) = Target::link(&full)? else {
            return None;
        };
        let rest = &link[8..];
        let site = host(rest);
        if !site.is_ascii() || !rest.starts_with(site) || !site.contains('.') {
            return None;
        }
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        let name = name.unwrap_or(site.trim_start_matches("www."));
        Some(Site {
            name: name.chars().take(100).collect(),
            link,
            mobile: false,
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Saved {
    on: bool,
    size: (f32, f32),
    sites: Vec<Site>,
}

/// What is damaged in the file is left out, the rest stays.
fn read(file: &[u8]) -> Saved {
    let json = parse_json(file).unwrap_or(Json::Null);
    let side = |key, usual: f32, min: f32, max: f32| {
        let side = json.number(key).map_or(usual, |n| n as f32);
        // Also takes care of what is not a number.
        side.max(min).min(max)
    };
    let site = |item: &Json| {
        let mut site = Site::new(item.str("link")?, item.str("name"))?;
        site.mobile = item.bool("mobile") == Some(true);
        Some(site)
    };
    Saved {
        on: json.bool("on") == Some(true),
        size: (
            side("w", 440.0, MIN.0, MAX.0),
            side("h", 680.0, MIN.1, MAX.1),
        ),
        sites: json
            .list("sites")
            .iter()
            .filter_map(site)
            .take(MAX_SITES)
            .collect(),
    }
}

fn write(saved: &Saved) -> String {
    let site = |s: &Site| {
        object([
            ("link", s.link.as_str().into()),
            ("name", s.name.as_str().into()),
            ("mobile", Json::Bool(s.mobile)),
        ])
    };
    object([
        ("on", Json::Bool(saved.on)),
        ("w", Json::Number(saved.size.0.into())),
        ("h", Json::Number(saved.size.1.into())),
        ("sites", Json::Array(saved.sites.iter().map(site).collect())),
    ])
    .to_string()
}

/// The domain an address really leads to, and whether it is encrypted. WebView2 gives domains in
/// ASCII: one with look-alike letters shows as `xn--…`, on purpose.
fn address(url: &str) -> (String, bool) {
    let (scheme, rest) = url.split_once(':').unwrap_or(("", url));
    match rest.strip_prefix("//") {
        Some(rest) if scheme == "https" || scheme == "http" => {
            (host(rest).escape_default().to_string(), scheme == "https")
        }
        _ => (scheme.escape_default().take(40).collect(), false),
    }
}

/// Cuts the start of a domain that is too long: its owner is told by its end.
fn keep_end(text: &str, fits: impl Fn(&str) -> bool) -> String {
    if fits(text) {
        return text.into();
    }
    text.char_indices()
        .skip(1)
        .map(|(i, _)| format!("…{}", &text[i..]))
        .find(|t| fits(t))
        .unwrap_or_default()
}

/// The next step of zoom, as in a browser.
fn zoom_step(now: f64, up: bool) -> f64 {
    const STEPS: [f64; 13] = [
        0.25, 0.33, 0.5, 0.67, 0.8, 0.9, 1.0, 1.1, 1.25, 1.5, 2.0, 3.0, 5.0,
    ];
    let next = if up {
        STEPS.iter().find(|s| **s > now + 0.01)
    } else {
        STEPS.iter().rfind(|s| **s < now - 0.01)
    };
    *next.unwrap_or(&now)
}

/// The name a phone gives, with the version of the installed engine.
// shortcut: says it only with the User-Agent header, override the client hints as well if a site
// still sends its page for computers
fn mobile_agent(desktop: &str) -> String {
    let version = desktop.split("Chrome/").nth(1).unwrap_or("");
    let digits = version.bytes().take_while(u8::is_ascii_digit).count();
    let version = if digits == 0 {
        "120"
    } else {
        &version[..digits]
    };
    format!(
        "Mozilla/5.0 (Linux; Android 10; K) AppleWebKit/537.36 (KHTML, like Gecko) \
         Chrome/{version}.0.0.0 Mobile Safari/537.36"
    )
}

/// What each kind of permission lets the page do. The others are refused without a question.
fn permission(kind: i32, french: bool) -> Option<&'static str> {
    let (fr, en) = match kind {
        1 => ("veut utiliser le micro", "wants to use the microphone"),
        2 => ("veut utiliser la caméra", "wants to use the camera"),
        3 => ("veut connaître ta position", "wants to know your location"),
        4 => (
            "veut afficher des notifications",
            "wants to show notifications",
        ),
        6 => ("veut lire le presse-papiers", "wants to read the clipboard"),
        _ => return None,
    };
    Some(if french { fr } else { en })
}

/// Left, top, width and height, in pixels.
type Place = (i32, i32, i32, i32);

/// Which edges a point is on, -1 for the left and 1 for the right or the bottom.
fn edges(x: f32, y: f32, w: f32, h: f32) -> (i32, i32) {
    let near = |d: f32, corner: bool| d < if corner { 16.0 } else { EDGE };
    let bottom = near(h - y, x < EDGE || x > w - EDGE);
    let low = h - y < EDGE;
    let side = if near(x, low) {
        -1
    } else if near(w - x, low) {
        1
    } else {
        0
    };
    (side, bottom as i32)
}

/// Moves the edges that are held by `by`, and never below `min`.
fn resize(
    (x, y, w, h): Place,
    (side, bottom): (i32, i32),
    by: (i32, i32),
    min: (i32, i32),
) -> Place {
    let new_w = (w + side * by.0).max(min.0);
    let new_h = (h + bottom * by.1).max(min.1);
    let x = if side < 0 { x + w - new_w } else { x };
    (x, y, new_w, new_h)
}

/// The whole window on the screen, whose top left counts most.
fn inside((x, y, w, h): Place, (sx, sy, sw, sh): Place) -> Place {
    let (w, h) = (w.min(sw), h.min(sh));
    (x.min(sx + sw - w).max(sx), y.min(sy + sh - h).max(sy), w, h)
}

/// What holds the edges, around the page.
const EDGE: f32 = 6.0;

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::icons;
    use crate::logic::Rect;
    use crate::menu::{self, Item};
    use crate::panel::{self, Align, Canvas, Input, Options, Panel, Text, Waker, color};
    use crate::webview::*;
    use crate::{launcher, store};
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::ffi::c_void;
    use std::path::{Path, PathBuf};
    use std::rc::Rc;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Ole::OleInitialize;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, Interface, PCWSTR, Result, w};

    const BAR: f32 = 44.0;
    const ASK: f32 = 92.0;
    /// For how long a new question takes no yes.
    const SAFE: Duration = Duration::from_millis(600);

    #[derive(Clone, Copy, Debug, Default, PartialEq)]
    pub enum State {
        #[default]
        Closed,
        Open,
        /// Its page sleeps, and is there again at once with `show`.
        Hidden,
    }

    enum Command {
        Open(Site, i32, i32),
        Show,
        Hide,
        Close,
        /// The folder the user chose, `None` after a change of mind.
        Extension(Option<PathBuf>),
    }

    #[derive(Default)]
    struct Live {
        running: bool,
        /// Known once the thread is ready.
        waker: Option<Waker>,
        commands: Vec<Command>,
        state: State,
    }

    struct Shared {
        saved: Mutex<Saved>,
        live: Mutex<Live>,
        notify: Box<dyn Fn() + Send + Sync>,
        french: bool,
        /// `None` for the probe, which saves nothing.
        file: Option<PathBuf>,
    }

    impl Shared {
        /// On error the change still holds until the app ends.
        fn change(&self, change: impl FnOnce(&mut Saved)) -> std::io::Result<()> {
            let text = {
                let mut saved = self.saved.lock().unwrap();
                change(&mut saved);
                write(&saved)
            };
            (self.notify)();
            match &self.file {
                Some(file) => store::replace_file(file, text.as_bytes()),
                None => Ok(()),
            }
        }

        fn change_or_log(&self, change: impl FnOnce(&mut Saved)) {
            if let Err(e) = self.change(change) {
                crate::log(&format!("drawer: not saved: {}", e.kind()));
            }
        }

        fn set_state(&self, state: State) {
            let before = std::mem::replace(&mut self.live.lock().unwrap().state, state);
            if before != state {
                (self.notify)();
            }
        }
    }

    pub struct Drawer(Arc<Shared>);

    impl Drawer {
        /// `notify` runs on any thread when the sites, the switch or the state change. It must
        /// not call the drawer back, only wake the island.
        pub fn load(french: bool, notify: impl Fn() + Send + Sync + 'static) -> Drawer {
            let file = store::path("drawer.json");
            let bytes = file.as_ref().and_then(|p| std::fs::read(p).ok());
            Drawer(Arc::new(Shared {
                saved: Mutex::new(read(&bytes.unwrap_or_default())),
                live: Mutex::default(),
                notify: Box::new(notify),
                french,
                file,
            }))
        }

        pub fn is_on(&self) -> bool {
            self.0.saved.lock().unwrap().on
        }

        /// Off by default. Turning it off closes the drawer, and keeps the sites.
        pub fn set_on(&self, on: bool) -> std::io::Result<()> {
            if !on {
                self.close();
            }
            self.0.change(|s| s.on = on)
        }

        pub fn sites(&self) -> Vec<Site> {
            self.0.saved.lock().unwrap().sites.clone()
        }

        /// False when there are too many sites already.
        pub fn add(&self, site: Site) -> std::io::Result<bool> {
            if self.0.saved.lock().unwrap().sites.len() >= MAX_SITES {
                return Ok(false);
            }
            self.0.change(|s| s.sites.push(site)).map(|_| true)
        }

        pub fn remove(&self, i: usize) -> std::io::Result<()> {
            self.0.change(|s| {
                if i < s.sites.len() {
                    s.sites.remove(i);
                }
            })
        }

        /// Shows site `i`. The corner is a pixel of the desktop, and only counts when the drawer
        /// is closed. Does nothing while the drawer is off.
        pub fn open(&self, i: usize, x: i32, y: i32) {
            let site = {
                let saved = self.0.saved.lock().unwrap();
                saved.sites.get(i).filter(|_| saved.on).cloned()
            };
            if let Some(site) = site {
                send(&self.0, Command::Open(site, x, y));
            }
        }

        /// Shows a hidden drawer as it was.
        pub fn show(&self) {
            send(&self.0, Command::Show);
        }

        /// Ends the page and the processes of WebView2.
        pub fn close(&self) {
            send(&self.0, Command::Close);
        }

        pub fn state(&self) -> State {
            self.0.live.lock().unwrap().state
        }
    }

    impl Drop for Drawer {
        fn drop(&mut self) {
            self.close();
        }
    }

    fn send(shared: &Arc<Shared>, command: Command) {
        let mut live = shared.live.lock().unwrap();
        if !live.running {
            // Everything else is about a drawer that is there.
            if !matches!(command, Command::Open(..)) {
                return;
            }
            live.running = true;
            let shared = shared.clone();
            std::thread::spawn(move || thread(&shared));
        }
        live.commands.push(command);
        if let Some(waker) = live.waker {
            waker.wake();
        }
    }

    fn thread(shared: &Arc<Shared>) {
        // Fails only if the thread already has COM, and this thread is ours. WebView2 wants a
        // single-threaded apartment, and OLE to drop files on a page.
        let _ = unsafe { OleInitialize(None) };
        let waker = Waker::here();
        shared.live.lock().unwrap().waker = Some(waker);
        loop {
            if let Err(e) = run(shared, waker) {
                crate::log(&format!("drawer: {e}"));
                shared.live.lock().unwrap().commands.clear();
            }
            shared.set_state(State::Closed);
            let mut live = shared.live.lock().unwrap();
            // The user may have opened a site again while the last page was closing.
            if !live.commands.iter().any(|c| matches!(c, Command::Open(..))) {
                *live = Live::default();
                return;
            }
        }
    }

    fn run(shared: &Arc<Shared>, waker: Waker) -> Result<()> {
        let folder = std::env::var_os("LOCALAPPDATA").ok_or(ERROR_PATH_NOT_FOUND.to_hresult())?;
        let folder = Path::new(&folder).join("ilot").join("browser");
        let mut ui = Ui::new(shared.clone(), waker, folder)?;
        while ui.step(None)? {}
        Ok(())
    }

    enum Event {
        Environment(Result<Environment>),
        Controller(Result<Controller>),
        /// The page goes elsewhere.
        Leaving,
        Address,
        Escape,
        Ask(Permission),
        /// An address, and whether the user clicked for it.
        Window(String, bool),
        /// The browser process is gone.
        Crashed,
        /// An extension was added or removed, or not.
        Changed(Result<()>),
        Extensions(Vec<(String, Extension)>),
        /// Only for the probe.
        Title,
    }

    /// Callbacks of WebView2 only leave a word here: they run in the middle of its own work.
    #[derive(Clone)]
    struct Events(Rc<RefCell<VecDeque<Event>>>, Waker);

    impl Events {
        fn push(&self, event: Event) {
            self.0.borrow_mut().push_back(event);
            self.1.wake();
        }
    }

    /// A request that waits for the user. Refused unless `allow` is called.
    struct Permission {
        args: PermissionArgs3,
        deferral: Deferral,
        kind: i32,
        from: String,
    }

    impl Permission {
        fn allow(&self) {
            let _ = unsafe { self.args.set_state(PERMISSION_ALLOW) };
        }
    }

    impl Drop for Permission {
        fn drop(&mut self) {
            let _ = unsafe { self.deferral.complete() };
        }
    }

    enum Action {
        /// Only something to read.
        Nothing,
        Permission(Permission),
        Window(String),
        Remove(Extension),
        Clear,
    }

    struct Question {
        /// The site that asks, empty when it is the drawer.
        from: String,
        text: String,
        yes: &'static str,
        action: Action,
    }

    /// WebView2 with a page.
    struct Page {
        controller: Controller,
        core: Core,
        settings: Settings2,
        profile: Profile7,
        /// The name the engine gives by itself.
        agent: String,
        process: Option<Process>,
    }

    impl Drop for Page {
        fn drop(&mut self) {
            let _ = unsafe { self.controller.close() };
        }
    }

    /// A process to wait for.
    struct Process(HANDLE);

    impl Process {
        fn open(id: u32) -> Option<Process> {
            let handle = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, id) };
            handle.ok().map(Process)
        }

        fn is_gone(&self) -> bool {
            unsafe { WaitForSingleObject(self.0, 0) == WAIT_OBJECT_0 }
        }
    }

    impl Drop for Process {
        fn drop(&mut self) {
            let _ = unsafe { CloseHandle(self.0) };
        }
    }

    /// Handles messages until `done`, for as long as `limit`. Clicks meanwhile are lost.
    fn wait_until(limit: Duration, mut done: impl FnMut() -> bool) -> bool {
        let end = Instant::now() + limit;
        loop {
            if done() {
                return true;
            }
            if Instant::now() > end || panel::wait(Some(Duration::from_millis(100))).is_none() {
                return false;
            }
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Button {
        Back,
        Reload,
        Menu,
        Hide,
        Close,
        No,
        Yes,
    }

    /// A move or a new size under way.
    struct Grab {
        /// `None` moves the whole window.
        edges: Option<(i32, i32)>,
        pointer: POINT,
        place: Place,
    }

    // The fields go in this order at the end: requests are answered, then the page closes, then
    // its window.
    struct Ui {
        questions: VecDeque<Question>,
        extensions: Vec<(String, Extension)>,
        page: Option<Page>,
        panel: Panel,
        shared: Arc<Shared>,
        events: Events,
        /// The files of WebView2.
        folder: PathBuf,
        site: Site,
        /// In pixels.
        corner: (i32, i32),
        /// In the units of `Canvas`.
        size: (f32, f32),
        placed: bool,
        /// Shown in place of the page.
        note: &'static str,
        url: String,
        /// WebView2 is on its way: the thread has to wait for it, to let go of it.
        starting: bool,
        closing: bool,
        visible: bool,
        pressed: Option<Button>,
        /// Since when the first question is there.
        asked: Option<Instant>,
        grab: Option<Grab>,
        /// For the probe: a folder to serve as `PROBE_HOST`, and the last title of its page.
        served: Option<PathBuf>,
        title: String,
    }

    impl Drop for Ui {
        fn drop(&mut self) {
            // Those that nobody read hold requests and objects too.
            self.events.0.take();
        }
    }

    impl Ui {
        fn new(shared: Arc<Shared>, waker: Waker, folder: PathBuf) -> Result<Ui> {
            let panel = Panel::new(Options {
                keyboard: true,
                solid: true,
                ..Default::default()
            })?;
            let size = shared.saved.lock().unwrap().size;
            Ok(Ui {
                questions: VecDeque::new(),
                extensions: Vec::new(),
                page: None,
                panel,
                shared,
                events: Events(Rc::default(), waker),
                folder,
                site: Site {
                    link: String::new(),
                    name: String::new(),
                    mobile: false,
                },
                corner: (0, 0),
                size,
                placed: false,
                note: "",
                url: String::new(),
                starting: false,
                closing: false,
                visible: false,
                pressed: None,
                asked: None,
                grab: None,
                served: None,
                title: String::new(),
            })
        }

        fn say(&self, fr: &'static str, en: &'static str) -> &'static str {
            if self.shared.french { fr } else { en }
        }

        /// Sleeps until something happens, and handles it. False once the drawer is closed.
        fn step(&mut self, limit: Option<Duration>) -> Result<bool> {
            // First what came before the thread slept, or during a menu, which swallows wakes.
            loop {
                let commands = std::mem::take(&mut self.shared.live.lock().unwrap().commands);
                let events = self.events.0.take();
                if commands.is_empty() && events.is_empty() {
                    break;
                }
                for command in commands {
                    self.command(command)?;
                }
                for event in events {
                    self.event(event)?;
                }
            }
            if self.closing && !self.starting {
                return Ok(false);
            }
            let limit = if self.closing {
                Some(Duration::from_secs(15))
            } else {
                limit
            };
            let Some(inputs) = panel::wait(limit) else {
                return Ok(false);
            };
            if self.closing && inputs.is_empty() {
                crate::log("drawer: WebView2 did not start in time");
                return Ok(false);
            }
            for (window, input) in inputs {
                if window == self.panel.window {
                    self.input(input)?;
                }
            }
            Ok(true)
        }

        fn command(&mut self, command: Command) -> Result<()> {
            match command {
                Command::Open(site, x, y) => {
                    self.closing = false;
                    self.site = site;
                    self.questions.clear();
                    if !self.placed {
                        self.placed = true;
                        self.corner = (x, y);
                    }
                    if self.page.is_some() {
                        self.set_agent();
                        self.navigate();
                    } else {
                        self.start();
                    }
                    self.show()?;
                }
                Command::Show if !self.closing => self.show()?,
                Command::Show => {}
                Command::Hide => self.hide(),
                Command::Close => self.close(),
                Command::Extension(folder) => {
                    if self.closing {
                        return Ok(());
                    }
                    if let (Some(folder), Some(page)) = (folder, &self.page) {
                        let events = self.events.clone();
                        let added = handler(ON_EXTENSION_ADDED, move |result, _| {
                            events.push(Event::Changed(code(result)));
                        });
                        let folder = HSTRING::from(folder.as_path());
                        let asked = unsafe {
                            page.profile
                                .add_extension(PCWSTR(folder.as_ptr()), added.as_raw())
                        };
                        if asked.is_err() {
                            self.events.push(Event::Changed(asked));
                        }
                    }
                    self.show()?;
                }
            }
            Ok(())
        }

        fn close(&mut self) {
            self.panel.hide();
            self.visible = false;
            self.closing = true;
            self.questions.clear();
            self.extensions.clear();
            self.page = None;
            self.shared.set_state(State::Closed);
        }

        fn show(&mut self) -> Result<()> {
            let scale = self.panel.scale();
            let px = |n: f32| (n * scale).round() as i32;
            let place = (
                self.corner.0,
                self.corner.1,
                px(self.size.0),
                px(self.size.1),
            );
            let (x, y, w, h) = inside(place, screen(self.corner));
            self.corner = (x, y);
            self.size = (w as f32 / scale, h as f32 / scale);
            self.visible = true;
            self.layout()?;
            self.shared.set_state(State::Open);
            let _ = unsafe { SetForegroundWindow(self.panel.window) };
            self.focus();
            Ok(())
        }

        fn hide(&mut self) {
            if self.closing {
                return;
            }
            self.panel.hide();
            self.visible = false;
            self.grab = None;
            if let Some(page) = &self.page {
                // Windows may refuse, such as while the page plays sound: it stays awake then.
                let slept = handler(ON_SUSPENDED, |_, _| {});
                let _ = unsafe {
                    page.controller
                        .set_visible(false.into())
                        .and_then(|_| page.core.cast::<Core3>())
                        .and_then(|core| core.try_suspend(slept.as_raw()))
                };
            }
            self.shared.set_state(State::Hidden);
        }

        /// Keys go to the page, except Escape.
        fn focus(&self) {
            if let Some(page) = &self.page {
                let _ = unsafe { page.controller.move_focus(0) };
            }
        }

        /// Loads WebView2, then the site.
        fn start(&mut self) {
            self.url = self.site.link.clone();
            if self.starting {
                return;
            }
            self.note = self.say("Ouverture…", "Opening…");
            let events = self.events.clone();
            let started = std::fs::create_dir_all(&self.folder)
                .map_err(Into::into)
                .and_then(|_| {
                    start(&self.folder, move |environment| {
                        events.push(Event::Environment(environment));
                    })
                });
            match started {
                Ok(()) => self.starting = true,
                Err(e) => self.failed(e),
            }
        }

        fn failed(&mut self, e: windows::core::Error) {
            self.starting = false;
            self.page = None;
            crate::log(&format!("drawer: WebView2: {}", e.code()));
            self.note = if e.code() == ERROR_FILE_NOT_FOUND.to_hresult() {
                self.say(
                    "Il manque « WebView2 Runtime », de Microsoft. Installe-le depuis \
                     developer.microsoft.com/microsoft-edge/webview2, puis clique sur ↻.",
                    "Microsoft's “WebView2 Runtime” is missing. Install it from \
                     developer.microsoft.com/microsoft-edge/webview2, then click ↻.",
                )
            } else {
                self.say(
                    "WebView2 n'a pas démarré. Mets Microsoft Edge à jour, puis clique sur ↻.",
                    "WebView2 did not start. Update Microsoft Edge, then click ↻.",
                )
            };
        }

        /// Shuts everything a page could use before it loads. Any failure means no page.
        fn prepare(&mut self, controller: Controller) -> Result<()> {
            unsafe {
                let core: Core = out(|o| controller.core(o))?;
                let settings: Settings2 =
                    out::<windows::core::IUnknown>(|o| core.settings(o))?.cast()?;
                let profile: Profile7 =
                    out::<windows::core::IUnknown>(|o| core.cast::<Core13>()?.profile(o))?
                        .cast()?;
                let mut token = 0;
                // Made first: from here on, an error closes the controller.
                let page = Page {
                    agent: text(|o| settings.agent(o)),
                    process: number(|o| core.process(o)).ok().and_then(Process::open),
                    controller,
                    core,
                    settings,
                    profile,
                };
                let (core, off) = (&page.core, false.into());
                page.settings.set_web_messages(off)?;
                page.settings.set_dev_tools(off)?;
                page.settings.set_host_objects(off)?;

                let events = self.events.clone();
                let asked = handler(ON_PERMISSION, move |_, args| {
                    if let Some(args) = PermissionArgs::from_raw_borrowed(&args)
                        && let Some(ask) = refuse(args)
                    {
                        events.push(Event::Ask(ask));
                    }
                });
                core.on_permission(asked.as_raw(), &mut token)?;

                let events = self.events.clone();
                let window = handler(ON_NEW_WINDOW, move |_, args| {
                    if let Some(args) = NewWindowArgs::from_raw_borrowed(&args) {
                        // Without this, WebView2 opens a window with nothing around it.
                        let _ = args.set_handled(true.into());
                        let by_user = number(|o| args.by_user(o)).is_ok_and(|b| b.as_bool());
                        events.push(Event::Window(text(|o| args.uri(o)), by_user));
                    }
                });
                core.on_new_window(window.as_raw(), &mut token)?;

                let events = self.events.clone();
                let leaving = handler(ON_NAVIGATION, move |_, _| events.push(Event::Leaving));
                core.on_navigation(leaving.as_raw(), &mut token)?;

                let events = self.events.clone();
                let address = handler(ON_SOURCE, move |_, _| events.push(Event::Address));
                core.on_source(address.as_raw(), &mut token)?;

                let events = self.events.clone();
                let failure = handler(ON_FAILURE, move |_, args| {
                    // Without the browser process nothing works; WebView2 mends the others, or
                    // says so in the page.
                    if let Some(args) = FailureArgs::from_raw_borrowed(&args)
                        && number(|o| args.kind(o)) == Ok(0)
                    {
                        events.push(Event::Crashed);
                    }
                });
                core.on_failure(failure.as_raw(), &mut token)?;

                let events = self.events.clone();
                let key = handler(ON_KEY, move |sender, args| {
                    if is_escape(sender, args) {
                        events.push(Event::Escape);
                    }
                });
                page.controller.on_key(key.as_raw(), &mut token)?;

                if let Some(folder) = &self.served {
                    let events = self.events.clone();
                    let title = handler(ON_TITLE, move |_, _| events.push(Event::Title));
                    core.on_title(title.as_raw(), &mut token)?;
                    let folder = HSTRING::from(folder.as_path());
                    let core: Core3 = core.cast()?;
                    core.map_folder(PROBE_HOST, PCWSTR(folder.as_ptr()), 0)?;
                }
                self.page = Some(page);
            }
            self.note = "";
            self.set_agent();
            self.navigate();
            self.list_extensions();
            self.layout()?;
            self.focus();
            Ok(())
        }

        fn set_agent(&self) {
            if let Some(page) = &self.page {
                let agent = if self.site.mobile {
                    mobile_agent(&page.agent)
                } else {
                    page.agent.clone()
                };
                let agent = HSTRING::from(agent);
                let _ = unsafe { page.settings.set_agent(PCWSTR(agent.as_ptr())) };
            }
        }

        fn navigate(&mut self) {
            if let Some(page) = &self.page {
                let link = HSTRING::from(&self.site.link);
                if let Err(e) = unsafe { page.core.navigate(PCWSTR(link.as_ptr())) } {
                    crate::log(&format!("drawer: navigate: {}", e.code()));
                }
            }
        }

        fn list_extensions(&self) {
            let Some(page) = &self.page else { return };
            let events = self.events.clone();
            let listed = done(ON_EXTENSIONS, move |list: Result<ExtensionList>| {
                let Ok(list) = list else { return };
                let count = number(|o| unsafe { list.count(o) }).unwrap_or(0).min(50);
                let extensions = (0..count).filter_map(|i| {
                    let extension: Extension = out(|o| unsafe { list.get(i, o) }).ok()?;
                    let name = text(|o| unsafe { extension.name(o) });
                    Some((name.chars().take(60).collect(), extension))
                });
                events.push(Event::Extensions(extensions.collect()));
            });
            let _ = unsafe { page.profile.extensions(listed.as_raw()) };
        }

        fn event(&mut self, event: Event) -> Result<()> {
            match event {
                Event::Environment(environment) => {
                    let events = self.events.clone();
                    let made = done(ON_CONTROLLER, move |controller| {
                        events.push(Event::Controller(controller));
                    });
                    let window = self.panel.window;
                    let asked = environment
                        .and_then(|e| unsafe { e.create_controller(window, made.as_raw()) });
                    if let Err(e) = asked {
                        self.failed(e);
                    }
                }
                Event::Controller(controller) => {
                    self.starting = false;
                    if self.closing {
                        if let Ok(controller) = controller {
                            let _ = unsafe { controller.close() };
                        }
                        return Ok(());
                    }
                    if let Err(e) = controller.and_then(|c| self.prepare(c)) {
                        self.failed(e);
                    }
                    if !self.visible {
                        self.hide();
                    }
                }
                Event::Leaving => {
                    // The page that asked is no longer there.
                    self.asked = None;
                    self.questions
                        .retain(|q| !matches!(q.action, Action::Permission(_) | Action::Window(_)));
                }
                Event::Address => {
                    if let Some(page) = &self.page {
                        self.url = text(|o| unsafe { page.core.source(o) });
                    }
                }
                Event::Escape => self.escape(),
                Event::Ask(ask) => {
                    // A page could ask without end.
                    if let Some(what) = permission(ask.kind, self.shared.french)
                        && self.questions.len() < 8
                    {
                        self.questions.push_back(Question {
                            from: address(&ask.from).0,
                            text: what.into(),
                            yes: self.say("Autoriser", "Allow"),
                            action: Action::Permission(ask),
                        });
                    }
                }
                Event::Window(url, by_user) => self.new_window(url, by_user),
                Event::Crashed => {
                    self.questions.clear();
                    self.extensions.clear();
                    self.page = None;
                    self.note = self.say(
                        "Le navigateur s'est arrêté. Clique sur ↻ pour rouvrir le site.",
                        "The browser stopped. Click ↻ to open the site again.",
                    );
                }
                Event::Changed(result) => {
                    if let Err(e) = result {
                        crate::log(&format!("drawer: extension: {}", e.code()));
                        let text = self.say(
                            "Extension refusée. Choisis un dossier qui contient manifest.json.",
                            "Extension refused. Choose a folder that contains manifest.json.",
                        );
                        self.tell(text);
                    }
                    self.list_extensions();
                }
                Event::Extensions(list) => self.extensions = list,
                Event::Title => {
                    if let Some(page) = &self.page {
                        self.title = text(|o| unsafe { page.core.title(o) });
                    }
                }
            }
            if self.visible {
                self.layout()?;
            }
            Ok(())
        }

        fn tell(&mut self, text: &str) {
            self.questions.push_back(Question {
                from: String::new(),
                text: text.into(),
                yes: "OK",
                action: Action::Nothing,
            });
        }

        fn new_window(&mut self, url: String, by_user: bool) {
            let web = url.starts_with("https://") || url.starts_with("http://");
            if by_user && web {
                crate::app::open(url.as_ref());
            } else if by_user && (url.starts_with("mailto:") || url.starts_with("tel:")) {
                // WebView2 asks the user before it starts another app.
                if let Some(page) = &self.page {
                    let link = HSTRING::from(url);
                    let _ = unsafe { page.core.navigate(PCWSTR(link.as_ptr())) };
                }
            } else if web
                && !self
                    .questions
                    .iter()
                    .any(|q| matches!(q.action, Action::Window(_)))
            {
                self.questions.push_back(Question {
                    from: address(&url).0,
                    text: self
                        .say(
                            "Ouvrir ce site dans ton navigateur ? La page le demande.",
                            "Open this site in your browser? The page asks for it.",
                        )
                        .into(),
                    yes: self.say("Ouvrir", "Open"),
                    action: Action::Window(url),
                });
            }
        }

        /// Escape says no to a question first.
        fn escape(&mut self) {
            self.asked = None;
            if self.questions.pop_front().is_none() {
                self.close();
            }
        }

        fn answer(&mut self, yes: bool) {
            self.asked = None;
            let Some(question) = self.questions.pop_front() else {
                return;
            };
            match question.action {
                _ if !yes => {}
                Action::Nothing => {}
                Action::Permission(ask) => ask.allow(),
                Action::Window(url) => crate::app::open(url.as_ref()),
                Action::Remove(extension) => {
                    let events = self.events.clone();
                    let removed = handler(ON_EXTENSION_REMOVED, move |result, _| {
                        events.push(Event::Changed(code(result)));
                    });
                    let asked = unsafe { extension.remove(removed.as_raw()) };
                    if asked.is_err() {
                        self.events.push(Event::Changed(asked));
                    }
                }
                Action::Clear => self.clear(),
            }
        }

        /// Erases the whole folder of WebView2: nothing is left out, extensions included.
        fn clear(&mut self) {
            self.questions.clear();
            self.extensions.clear();
            if let Some(mut page) = self.page.take() {
                let process = page.process.take();
                drop(page);
                wait_until(Duration::from_secs(10), || {
                    process.as_ref().is_none_or(Process::is_gone)
                });
            }
            // The last processes may hold files for a moment more.
            let erased = wait_until(Duration::from_secs(5), || {
                match std::fs::remove_dir_all(&self.folder) {
                    Ok(()) => true,
                    Err(e) => e.kind() == std::io::ErrorKind::NotFound,
                }
            });
            self.note = if erased {
                self.say(
                    "Tout est effacé. Clique sur ↻ pour rouvrir le site.",
                    "Everything is erased. Click ↻ to open the site again.",
                )
            } else {
                crate::log("drawer: some files could not be erased");
                self.say(
                    "Une partie n'a pas pu être effacée. Ferme le tiroir, puis réessaie.",
                    "Some of it could not be erased. Close the drawer, then try again.",
                )
            };
        }

        fn input(&mut self, input: Input) -> Result<()> {
            match input {
                Input::Down(x, y) => {
                    self.pressed = self.buttons().into_iter().find_map(|(b, r)| {
                        (x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h).then_some(b)
                    });
                    let held = edges(x, y, self.size.0, self.size.1);
                    if self.pressed.is_none() && (held != (0, 0) || y < BAR) {
                        let mut pointer = POINT::default();
                        unsafe { GetCursorPos(&mut pointer)? };
                        self.grab = Some(Grab {
                            edges: (held != (0, 0)).then_some(held),
                            pointer,
                            place: self.place(),
                        });
                    }
                }
                Input::Move(x, y) => return self.moved(x, y),
                Input::Up(x, y) => {
                    if self.grab.take().is_some_and(|g| g.edges.is_some()) {
                        let size = self.size;
                        self.shared.change_or_log(|s| s.size = size);
                    }
                    let over = self
                        .buttons()
                        .into_iter()
                        .find(|(_, r)| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h);
                    if let (Some(button), Some((b, _))) = (self.pressed.take(), over)
                        && button == b
                    {
                        self.press(button)?;
                    }
                    if self.visible {
                        self.focus();
                    }
                }
                Input::Key(VK_ESCAPE) => self.escape(),
                Input::Close => self.close(),
                Input::Screen => {
                    let mut r = RECT::default();
                    unsafe { GetWindowRect(self.panel.window, &mut r)? };
                    self.corner = (r.left, r.top);
                }
                _ => return Ok(()),
            }
            if self.visible {
                self.layout()?;
            }
            Ok(())
        }

        /// Follows the pointer with the window or its edges, and shows what an edge does.
        fn moved(&mut self, x: f32, y: f32) -> Result<()> {
            let held = match &self.grab {
                Some(grab) => grab.edges.unwrap_or_default(),
                None => edges(x, y, self.size.0, self.size.1),
            };
            let cursor = match held {
                (0, 0) => IDC_ARROW,
                (0, _) => IDC_SIZENS,
                (_, 0) => IDC_SIZEWE,
                (1, _) => IDC_SIZENWSE,
                _ => IDC_SIZENESW,
            };
            unsafe { SetCursor(LoadCursorW(None, cursor).ok()) };
            let Some(grab) = &self.grab else {
                return Ok(());
            };
            let mut now = POINT::default();
            unsafe { GetCursorPos(&mut now)? };
            let by = (now.x - grab.pointer.x, now.y - grab.pointer.y);
            if let Some(edges) = grab.edges {
                let scale = self.panel.scale();
                let min = ((MIN.0 * scale) as i32, (MIN.1 * scale) as i32);
                let (x, y, w, h) = resize(grab.place, edges, by, min);
                self.corner = (x, y);
                self.size = (w as f32 / scale, h as f32 / scale);
                self.layout()
            } else {
                self.corner = (grab.place.0 + by.0, grab.place.1 + by.1);
                let (w, h) = self.size;
                self.panel.place(self.corner.0, self.corner.1, w, h)?;
                if let Some(page) = &self.page {
                    let _ = unsafe { page.controller.moved() };
                }
                Ok(())
            }
        }

        fn place(&self) -> Place {
            let scale = self.panel.scale();
            let px = |n: f32| (n * scale).round() as i32;
            (
                self.corner.0,
                self.corner.1,
                px(self.size.0),
                px(self.size.1),
            )
        }

        fn press(&mut self, button: Button) -> Result<()> {
            match button {
                Button::Back => {
                    if let Some(page) = &self.page {
                        let _ = unsafe { page.core.back() };
                    }
                }
                Button::Reload => match &self.page {
                    Some(page) => {
                        let _ = unsafe { page.core.reload() };
                    }
                    None => self.start(),
                },
                Button::Menu => self.menu()?,
                Button::Hide => self.hide(),
                Button::Close => self.close(),
                Button::No => self.answer(false),
                // A page could ask right where, and when, the user is about to click.
                Button::Yes if self.asked.is_some_and(|t| t.elapsed() > SAFE) => self.answer(true),
                Button::Yes => {}
            }
            Ok(())
        }

        fn menu(&mut self) -> Result<()> {
            const EXTENSIONS: usize = 100;
            let zoom = self
                .page
                .as_ref()
                .and_then(|p| number(|o| unsafe { p.controller.zoom(o) }).ok())
                .unwrap_or(1.0);
            // What the page shows now, which may no longer be the site it began with.
            let here = Site::new(&self.url, None).filter(|_| self.page.is_some());
            let pinned = here.as_ref().and_then(|h| {
                let saved = self.shared.saved.lock().unwrap();
                saved.sites.iter().position(|s| s.link == h.link)
            });
            let live = self.page.is_some();
            let act = |id, icon, text: &str, on: bool| Item::act(id, text).icon(icon).off(!on);
            let (pin, pin_text) = if pinned.is_some() {
                let text = self.say("Retirer des sites épinglés", "Unpin this site");
                (icons::PIN_OFF, text)
            } else {
                (icons::PIN, self.say("Épingler ce site", "Pin this site"))
            };
            let extensions = self.extensions.iter().enumerate().map(|(i, (name, _))| {
                let remove = self.say("Retirer", "Remove");
                Item::act(EXTENSIONS + i, format!("{remove} {name}…")).icon(icons::TRASH_2)
            });
            let new = self.say("Ajouter depuis un dossier…", "Add from a folder…");
            let extensions = extensions.chain([act(7, icons::PLUS, new, live)]).collect();
            let browser = self.say("Ouvrir dans le navigateur", "Open in the browser");
            let phone = self.say("Version mobile du site", "Mobile version of the site");
            let whole = self.say("Taille normale", "Normal size");
            let whole = format!("{whole} ({} %)", (zoom * 100.0).round());
            let clear = self.say(
                "Effacer connexions, cookies et extensions…",
                "Erase sign-ins, cookies and extensions…",
            );
            let items = [
                act(1, icons::EXTERNAL_LINK, browser, here.is_some()),
                act(2, pin, pin_text, here.is_some()),
                act(3, icons::SMARTPHONE, phone, live).on(self.site.mobile),
                Item::line(),
                act(4, icons::PLUS, self.say("Zoom avant", "Zoom in"), live),
                act(5, icons::MINUS, self.say("Zoom arrière", "Zoom out"), live),
                act(6, icons::MAXIMIZE, &whole, live),
                Item::line(),
                Item::sub("Extensions", extensions).icon(icons::LAYOUT_GRID),
                act(8, icons::TRASH_2, clear, true),
            ];
            let choice = menu::popup(self.panel.window, &items, None);
            let set_zoom = |factor| {
                if let Some(page) = &self.page {
                    let _ = unsafe { page.controller.set_zoom(factor) };
                }
            };
            match choice {
                1 => {
                    if let Some(here) = here {
                        crate::app::open(here.link.as_ref());
                    }
                }
                2 => {
                    let mobile = self.site.mobile;
                    self.shared.change_or_log(|s| match (pinned, here) {
                        // The list may have changed while the menu was open.
                        (Some(_), Some(here)) => s.sites.retain(|s| s.link != here.link),
                        (None, Some(here)) if s.sites.len() < MAX_SITES => {
                            s.sites.push(Site { mobile, ..here });
                        }
                        _ => {}
                    });
                }
                3 => {
                    self.site.mobile = !self.site.mobile;
                    self.set_agent();
                    if let Some(page) = &self.page {
                        let _ = unsafe { page.core.reload() };
                    }
                    let site = self.site.clone();
                    self.shared.change_or_log(|s| {
                        for saved in s.sites.iter_mut().filter(|s| s.link == site.link) {
                            saved.mobile = site.mobile;
                        }
                    });
                }
                4 | 5 => set_zoom(zoom_step(zoom, choice == 4)),
                6 => set_zoom(1.0),
                7 => {
                    // The dialog would open under the drawer.
                    self.panel.hide();
                    self.visible = false;
                    let shared = self.shared.clone();
                    launcher::browse(true, shared.french, move |slot| {
                        let folder = slot.and_then(|s| match s.target {
                            Target::Path(p) => Some(p),
                            _ => None,
                        });
                        send(&shared, Command::Extension(folder));
                    });
                }
                8 => {
                    let text = self.say(
                        "Effacer toutes les connexions, les cookies, l'historique et les \
                         extensions du tiroir ?",
                        "Erase all sign-ins, cookies, history and extensions of the drawer?",
                    );
                    self.ask_first(text.into(), self.say("Effacer", "Erase"), Action::Clear);
                }
                _ => {
                    let i = choice.wrapping_sub(EXTENSIONS);
                    if let Some((name, extension)) = self.extensions.get(i).cloned() {
                        let text = self.say("Retirer cette extension ?", "Remove this extension?");
                        let text = format!("{text} {name}");
                        let yes = self.say("Retirer", "Remove");
                        self.ask_first(text, yes, Action::Remove(extension));
                    }
                }
            }
            Ok(())
        }

        /// What the user asked for comes before what pages ask.
        fn ask_first(&mut self, text: String, yes: &'static str, action: Action) {
            self.asked = None;
            self.questions.push_front(Question {
                from: String::new(),
                text,
                yes,
                action,
            });
        }

        fn buttons(&self) -> Vec<(Button, Rect)> {
            let w = self.size.0;
            let square = |x| Rect {
                x,
                y: 7.0,
                w: 30.0,
                h: 30.0,
            };
            let mut all = vec![
                (Button::Back, square(8.0)),
                (Button::Reload, square(40.0)),
                (Button::Menu, square(w - 102.0)),
                (Button::Hide, square(w - 70.0)),
                (Button::Close, square(w - 38.0)),
            ];
            if let Some(question) = self.questions.front() {
                let wide = |x| Rect {
                    x,
                    y: BAR + ASK - 40.0,
                    w: 100.0,
                    h: 30.0,
                };
                all.push((Button::Yes, wide(w - 112.0)));
                if !matches!(question.action, Action::Nothing) {
                    all.push((Button::No, wide(w - 220.0)));
                }
            }
            all
        }

        /// Places the window and the page in it, and draws the rest.
        fn layout(&mut self) -> Result<()> {
            let (w, h) = self.size;
            self.panel.place(self.corner.0, self.corner.1, w, h)?;
            let top = BAR + if self.questions.is_empty() { 0.0 } else { ASK };
            if let Some(page) = &self.page {
                let scale = self.panel.scale();
                let px = |n: f32| (n * scale).round() as i32;
                let bounds = RECT {
                    left: px(EDGE),
                    top: px(top),
                    right: px(w - EDGE),
                    bottom: px(h - EDGE),
                };
                // These fail once the browser process is gone: `Crashed` is then on its way.
                unsafe {
                    let _ = page.controller.set_bounds(bounds);
                    let _ = page.controller.moved();
                    let _ = page.controller.set_visible(true.into());
                }
            }
            if self.questions.is_empty() {
                self.asked = None;
            } else {
                self.asked.get_or_insert_with(Instant::now);
            }
            let buttons = self.buttons();
            let (french, question) = (self.shared.french, self.questions.front());
            let (url, note) = (&self.url, self.note);
            self.panel
                .draw(|c| paint(c, &buttons, url, note, question, top, french))
        }
    }

    /// Says no at once. What the user can still allow comes back, to ask.
    fn refuse(args: &PermissionArgs) -> Option<Permission> {
        unsafe {
            let _ = args.set_state(PERMISSION_DENY);
            let args: PermissionArgs3 = args.cast().ok()?;
            // Or a no would hold for ever, and a yes too: each visit asks again.
            args.set_saved(false.into()).ok()?;
            let kind = number(|o| args.kind(o)).ok()?;
            permission(kind, false)?;
            Some(Permission {
                kind,
                from: text(|o| args.uri(o)),
                deferral: out(|o| args.deferral(o)).ok()?,
                args,
            })
        }
    }

    /// Takes the key from the page, unless it is there to leave the full screen.
    fn is_escape(sender: *mut c_void, args: *mut c_void) -> bool {
        unsafe {
            let (Some(controller), Some(args)) = (
                Controller::from_raw_borrowed(&sender),
                KeyArgs::from_raw_borrowed(&args),
            ) else {
                return false;
            };
            let full = out::<Core>(|o| controller.core(o))
                .and_then(|core| number(|o| core.full_screen(o)))
                .is_ok_and(|on| on.as_bool());
            let down = number(|o| args.kind(o)) == Ok(0);
            let escape = number(|o| args.key(o)) == Ok(u32::from(VK_ESCAPE.0));
            down && escape && !full && args.set_handled(true.into()).is_ok()
        }
    }

    /// The part of a screen that windows can use, for the one nearest to this pixel.
    fn screen((x, y): (i32, i32)) -> Place {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let known = unsafe {
            let monitor = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            GetMonitorInfoW(monitor, &mut info).as_bool()
        };
        let r = info.rcWork;
        if known {
            (r.left, r.top, r.right - r.left, r.bottom - r.top)
        } else {
            (0, 0, 1024, 768)
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn paint(
        c: &Canvas,
        buttons: &[(Button, Rect)],
        url: &str,
        note: &str,
        question: Option<&Question>,
        top: f32,
        french: bool,
    ) {
        let area = |x, y, w, h| Rect { x, y, w, h };
        c.fill(area(0.0, 0.0, c.w, c.h), 0.0, color(0x101014, 1.0));
        let centered = Text {
            align: Align::Center,
            size: 16.0,
            ..Default::default()
        };
        for (button, r) in buttons {
            let label = match button {
                Button::Back => "←",
                Button::Reload => "↻",
                Button::Menu => "⋯",
                Button::Hide => "–",
                Button::Close => "×",
                Button::No if french => "Refuser",
                Button::No => "Refuse",
                Button::Yes => question.map_or("", |q| q.yes),
            };
            let mut style = centered;
            if matches!(button, Button::Yes | Button::No) {
                style.size = 13.0;
                c.fill(*r, 8.0, color(0xffffff, 0.12));
            }
            c.text(label, *r, &style);
        }

        let (domain, safe) = address(url);
        let field = area(78.0, 8.0, c.w - 78.0 - 110.0, 28.0);
        c.fill(field, 14.0, color(0xffffff, 0.08));
        let warn = match (safe, french) {
            (true, _) => "",
            (_, true) => "Non sécurisé",
            _ => "Not secure",
        };
        let mut left = field.x + 12.0;
        let mut room = field.w - 24.0;
        if !warn.is_empty() && !domain.is_empty() {
            let orange = Text {
                size: 12.0,
                color: color(0xffa040, 1.0),
                ..Default::default()
            };
            let (w, _) = c.measure(warn, room, &orange);
            c.text(warn, area(left, field.y, w + 1.0, field.h), &orange);
            left += w + 8.0;
            room -= w + 8.0;
        }
        let plain = Text::default();
        let fits = |t: &str| c.measure(t, f32::MAX, &plain).0 <= room;
        let shown = keep_end(&domain, fits);
        c.text(&shown, area(left, field.y, room + 1.0, field.h), &plain);

        if let Some(q) = question {
            let bold = Text {
                bold: true,
                ..Default::default()
            };
            let mut y = BAR + 4.0;
            let w = c.w - 32.0;
            if !q.from.is_empty() {
                let who = keep_end(&q.from, |t| c.measure(t, f32::MAX, &bold).0 <= w);
                c.text(&who, area(16.0, y, w + 1.0, 18.0), &bold);
                y += 18.0;
            }
            let wrap = Text {
                wrap: true,
                ..Default::default()
            };
            c.text(&q.text, area(16.0, y, w, BAR + ASK - 42.0 - y), &wrap);
        }
        let style = Text {
            align: Align::Center,
            color: color(0xffffff, 0.75),
            wrap: true,
            ..Default::default()
        };
        // Under the page once there is one.
        c.text(
            note,
            area(24.0, top + 40.0, c.w - 48.0, (c.h - top - 80.0).max(0.0)),
            &style,
        );
        // The corner to pull.
        let gray = color(0xffffff, 0.35);
        c.line((c.w - 12.0, c.h - 2.5), (c.w - 6.0, c.h - 2.5), 1.0, gray);
    }

    const PROBE_HOST: PCWSTR = w!("orbit-probe.example");

    /// Asks for everything, and answers in its title: pages have no other way to speak.
    const PROBE_PAGE: &str = r#"<!doctype html><meta charset=utf-8><title>wait</title>
<p>ORBIT : essai du tiroir</p><script>
const no = e => e.name || 'code ' + e.code;
const soon = p => Promise.race([p, new Promise(r => setTimeout(r, 6000, 'no answer'))]);
const media = o => navigator.mediaDevices.getUserMedia(o)
  .then(s => { s.getTracks().forEach(t => t.stop()); return 'GRANTED' }, no);
(async () => {
  const said = [
    'camera ' + await soon(media({video: true})),
    'microphone ' + await soon(media({audio: true})),
    'location ' + await soon(new Promise(r =>
      navigator.geolocation.getCurrentPosition(() => r('GRANTED'), e => r(no(e))))),
    'notifications ' + await soon(Notification.requestPermission()),
    'clipboard ' + await soon(navigator.clipboard.readText().then(() => 'GRANTED', no)),
  ];
  let object = 'none';
  try {
    object = String(await soon(window.chrome.webview.hostObjects.orbit.name));
  } catch (e) { object = no(e) }
  said.push('host object ' + object);
  document.title = 'done: ' + said.join(', ');
})().catch(e => document.title = 'done: ' + no(e));
</script>"#;

    /// The browser process and all it started.
    fn family(browser: u32) -> Vec<Process> {
        let mut ids = vec![browser];
        unsafe {
            let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return Vec::new();
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(all, &mut entry);
            // A child is after its parent in the list, unless Windows used a number again.
            while more.is_ok() {
                if ids.contains(&entry.th32ParentProcessID) {
                    ids.push(entry.th32ProcessID);
                }
                more = Process32NextW(all, &mut entry);
            }
            let _ = CloseHandle(all);
        }
        ids.into_iter().filter_map(Process::open).collect()
    }

    /// `--probe-drawer`: opens a page of its own that asks for every permission, says no as a
    /// user would, closes, and checks that the processes are gone. Uses a temporary profile, and
    /// no network. Nothing is saved.
    pub fn probe() -> Result<()> {
        let _ = unsafe { OleInitialize(None) };
        let temp = std::env::temp_dir().join(format!("orbit-drawer-{}", std::process::id()));
        let page = temp.join("page");
        std::fs::create_dir_all(&page)?;
        std::fs::write(page.join("index.html"), PROBE_PAGE)?;
        let result = probe_in(&temp, page);
        let erased = wait_until(Duration::from_secs(5), || {
            std::fs::remove_dir_all(&temp).is_ok()
        });
        crate::log(&format!("drawer: temporary files erased: {erased}"));
        result
    }

    fn probe_in(temp: &Path, page: PathBuf) -> Result<()> {
        let shared = Arc::new(Shared {
            saved: Mutex::new(read(b"")),
            live: Mutex::default(),
            notify: Box::new(|| {}),
            french: true,
            file: None,
        });
        let start = Instant::now();
        let mut ui = Ui::new(shared.clone(), Waker::here(), temp.join("profile"))?;
        ui.served = Some(page);
        let link = "https://orbit-probe.example/index.html";
        let site = Site::new(link, None).ok_or(E_INVALIDARG)?;
        ui.command(Command::Open(site, 200, 200))?;
        let mut asked = Vec::new();
        let mut opened = None;
        while start.elapsed() < Duration::from_secs(45) && !ui.title.starts_with("done") {
            if !ui.step(Some(Duration::from_millis(500)))? {
                break;
            }
            if ui.page.is_some() && opened.is_none() {
                opened = Some(start.elapsed().as_millis());
            }
            if let Some(Action::Permission(ask)) = ui.questions.front().map(|q| &q.action) {
                asked.push(ask.kind);
                // Long enough to see the question.
                std::thread::sleep(Duration::from_millis(700));
                ui.answer(false);
            }
            if ui.page.is_none() && !ui.starting {
                break;
            }
        }
        let Some(live) = &ui.page else {
            crate::log(&format!("drawer: no page: {}", ui.note));
            // Long enough to read it.
            let end = Instant::now() + Duration::from_secs(3);
            while Instant::now() < end && ui.step(Some(Duration::from_millis(200)))? {}
            return Ok(());
        };
        crate::log(&format!("drawer: ready in {opened:?} ms, asked {asked:?}"));
        crate::log(&format!(
            "drawer: address {:?}, {}",
            address(&ui.url),
            ui.title
        ));
        let id = number(|o| unsafe { live.core.process(o) })?;
        let processes = family(id);

        ui.command(Command::Hide)?;
        crate::log(&format!("drawer: {:?}", shared.live.lock().unwrap().state));
        ui.command(Command::Show)?;
        let start = Instant::now();
        ui.command(Command::Close)?;
        let gone = wait_until(Duration::from_secs(10), || {
            processes.iter().all(Process::is_gone)
        });
        let left = processes.iter().filter(|p| !p.is_gone()).count();
        crate::log(&format!(
            "drawer: {} processes, all gone {gone} in {} ms, {left} left",
            processes.len(),
            start.elapsed().as_millis()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_https_sites_that_say_who_they_are() {
        let link = |t| Site::new(t, None).map(|s| (s.link, s.name));
        assert_eq!(
            link(" www.a.fr/x "),
            Some(("https://www.a.fr/x".into(), "a.fr".into()))
        );
        assert!(link("https://xn--80ak6aa92e.com/").is_some());
        for text in [
            "",
            "http://a.fr",
            "file:///c:/x",
            "javascript:alert(1)",
            "edge://settings",
            "https://bank.fr@evil.fr/",
            "bank.fr@evil.fr",
            "https://аррle.com",
            "localhost",
            "a b.fr",
        ] {
            assert_eq!(link(text), None, "{text}");
        }
    }

    #[test]
    fn the_file_reads_back_and_damage_is_left_out() {
        let mut saved = read(b"nonsense");
        assert!(!saved.on, "off by default");
        assert_eq!(saved.size, (440.0, 680.0));
        saved.on = true;
        saved.sites = vec![Site {
            mobile: true,
            ..Site::new("a.fr", Some("A \"é\"")).unwrap()
        }];
        assert_eq!(read(write(&saved).as_bytes()), saved);

        let bad =
            read(br#"{"on":1,"w":-5,"h":1e99,"sites":[{"link":"http://a.fr"},3,{"link":"b.fr"}]}"#);
        assert!(!bad.on);
        assert_eq!(bad.size, (MIN.0, MAX.1));
        assert_eq!(bad.sites.len(), 1);
    }

    #[test]
    fn the_address_is_the_real_domain() {
        for (url, shown) in [
            ("https://a.fr/https://bank.fr", ("a.fr", true)),
            ("https://bank.fr@evil.fr/", ("evil.fr", true)),
            (
                "https://bank.fr:x@evil.fr:81?@bank.fr",
                ("evil.fr:81", true),
            ),
            ("http://a.fr#@b.fr", ("a.fr", false)),
            ("https://xn--80ak6aa92e.com/", ("xn--80ak6aa92e.com", true)),
            ("https://é\u{202e}.fr/", ("\\u{e9}\\u{202e}.fr", true)),
            ("data:text/html,https://bank.fr", ("data", false)),
            ("about:blank", ("about", false)),
            ("", ("", false)),
        ] {
            assert_eq!(address(url), (shown.0.into(), shown.1), "{url}");
        }
    }

    #[test]
    fn a_long_domain_keeps_its_end() {
        let fits = |t: &str| t.chars().count() <= 8;
        assert_eq!(keep_end("a.fr", fits), "a.fr");
        assert_eq!(keep_end("bank.fr.login.evil.fr", fits), "…evil.fr");
        assert_eq!(keep_end("a.fr", |_| false), "");
    }

    #[test]
    fn zoom_goes_by_steps_and_stops() {
        assert_eq!(zoom_step(1.0, true), 1.1);
        assert_eq!(zoom_step(1.05, false), 1.0);
        assert_eq!(zoom_step(5.0, true), 5.0);
        assert_eq!(zoom_step(0.25, false), 0.25);
    }

    #[test]
    fn the_phone_has_the_version_of_the_engine() {
        let desktop = "Mozilla/5.0 (Windows NT 10.0) Chrome/143.0.0.0 Safari/537.36 Edg/143.0";
        assert!(mobile_agent(desktop).contains("Chrome/143.0.0.0 Mobile"));
        assert!(mobile_agent("").contains("Chrome/120.0.0.0 Mobile"));
    }

    #[test]
    fn only_some_permissions_can_be_asked() {
        let asked: Vec<_> = (-1..20)
            .filter(|k| permission(*k, true).is_some())
            .collect();
        assert_eq!(asked, [1, 2, 3, 4, 6]);
    }

    #[test]
    fn edges_and_sizes() {
        assert_eq!(edges(200.0, 100.0, 400.0, 600.0), (0, 0));
        assert_eq!(edges(2.0, 100.0, 400.0, 600.0), (-1, 0));
        assert_eq!(edges(398.0, 590.0, 400.0, 600.0), (1, 1));
        assert_eq!(edges(390.0, 598.0, 400.0, 600.0), (1, 1));
        assert_eq!(edges(200.0, 598.0, 400.0, 600.0), (0, 1));
        let place = (100, 50, 400, 600);
        assert_eq!(
            resize(place, (1, 1), (10, -20), (300, 300)),
            (100, 50, 410, 580)
        );
        // The right edge stays where it is.
        assert_eq!(
            resize(place, (-1, 0), (500, 9), (300, 300)),
            (200, 50, 300, 600)
        );
        assert_eq!(
            inside((1800, -50, 440, 2000), (0, 0, 1920, 1040)),
            (1480, 0, 440, 1040)
        );
    }
}
