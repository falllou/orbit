//! The band over a game: frames per second, load of the PC and length of each frame.

use crate::json::{Json, object, parse_json};
use crate::perf::{Load, Stats};
use crate::store;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Item {
    Fps,
    Cpu,
    Gpu,
    Ram,
    Heat,
    Network,
    Graph,
}

impl Item {
    /// In the order of the band, with their name in the settings.
    pub const ALL: [(Item, &str); 7] = [
        (Item::Fps, "fps"),
        (Item::Cpu, "cpu"),
        (Item::Gpu, "gpu"),
        (Item::Ram, "ram"),
        (Item::Heat, "heat"),
        (Item::Network, "network"),
        (Item::Graph, "graph"),
    ];

    /// For a menu.
    pub fn label(self, french: bool) -> &'static str {
        match (self, french) {
            (Item::Fps, true) => "Images par seconde",
            (Item::Fps, false) => "Frames per second",
            (Item::Cpu, true) => "Processeur",
            (Item::Cpu, false) => "Processor",
            (Item::Gpu, true) => "Carte graphique",
            (Item::Gpu, false) => "Graphics card",
            (Item::Ram, true) => "Mémoire",
            (Item::Ram, false) => "Memory",
            (Item::Heat, true) => "Températures",
            (Item::Heat, false) => "Temperatures",
            (Item::Network, true) => "Réseau",
            (Item::Network, false) => "Network",
            (Item::Graph, true) => "Graphique des temps d'image",
            (Item::Graph, false) => "Frame time graph",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Corner {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl Corner {
    pub const ALL: [(Corner, &str); 4] = [
        (Corner::TopLeft, "top-left"),
        (Corner::TopRight, "top-right"),
        (Corner::BottomLeft, "bottom-left"),
        (Corner::BottomRight, "bottom-right"),
    ];
}

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub on: bool,
    /// Otherwise over anything in full screen, such as a video.
    pub games_only: bool,
    pub items: Vec<Item>,
    pub corner: Corner,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            on: true,
            games_only: true,
            items: Item::ALL.map(|(i, _)| i).into(),
            corner: Corner::TopLeft,
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let read = store::path("band.json").and_then(|p| std::fs::read(p).ok());
        read.and_then(|b| parse_json(&b))
            .map_or_else(Settings::default, |j| Settings::from_json(&j))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = store::path("band.json").ok_or(std::io::ErrorKind::NotFound)?;
        store::replace_file(&path, self.to_json().to_string().as_bytes())
    }

    fn from_json(json: &Json) -> Settings {
        let default = Settings::default();
        let items = json.list("items");
        let has = |name: &str| items.contains(&name.into());
        let corner = Corner::ALL
            .iter()
            .find(|(_, name)| json.str("corner") == Some(name));
        Settings {
            on: json.bool("on").unwrap_or(default.on),
            games_only: json.bool("games_only").unwrap_or(default.games_only),
            items: match json.get("items") {
                Some(_) => Item::ALL
                    .iter()
                    .filter(|(_, name)| has(name))
                    .map(|(i, _)| *i)
                    .collect(),
                None => default.items,
            },
            corner: corner.map_or(default.corner, |(c, _)| *c),
        }
    }

    fn to_json(&self) -> Json {
        let items = Item::ALL.iter().filter(|(i, _)| self.items.contains(i));
        let corner = Corner::ALL.iter().find(|(c, _)| *c == self.corner);
        object([
            ("on", Json::Bool(self.on)),
            ("games_only", Json::Bool(self.games_only)),
            (
                "items",
                Json::Array(items.map(|(_, name)| (*name).into()).collect()),
            ),
            (
                "corner",
                corner.map_or(Json::Null, |(_, name)| (*name).into()),
            ),
        ])
    }
}

/// Can frames be counted?
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Access {
    /// Not tried yet: the band was not shown since the start.
    #[default]
    Unknown,
    Granted,
    /// The user is neither administrator nor in the group: see `perf::allow_frames`.
    Denied,
    Failed,
}

pub struct Texts {
    pub title: &'static str,
    pub games_only: &'static str,
    /// Of `Corner::ALL`.
    pub corners: [&'static str; 4],
    /// The command that calls `perf::allow_frames`.
    pub allow: &'static str,
    /// To confirm before it.
    pub allow_why: &'static str,
    pub allowed: &'static str,
    pub not_allowed: &'static str,
    /// Under the band.
    denied: &'static str,
    failed: &'static str,
}

pub fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            title: "Bande de performances",
            games_only: "Dans les jeux seulement",
            corners: [
                "En haut à gauche",
                "En haut à droite",
                "En bas à gauche",
                "En bas à droite",
            ],
            allow: "Autoriser la mesure des images…",
            allow_why: "Windows réserve cette mesure aux administrateurs et au groupe \
                        « Utilisateurs du journal de performances ». ORBIT peut t'ajouter à ce \
                        groupe : Windows te demandera de confirmer. Il faudra ensuite fermer \
                        puis rouvrir ta session.",
            allowed: "C'est fait. Ferme puis rouvre ta session Windows.",
            not_allowed: "Rien n'a été changé.",
            denied: "Images par seconde : Réglages > Jeux > « Autoriser la mesure des images », \
                     puis rouvre ta session Windows",
            failed: "Images par seconde : mesure impossible pour le moment",
        }
    } else {
        &Texts {
            title: "Performance band",
            games_only: "In games only",
            corners: ["Top left", "Top right", "Bottom left", "Bottom right"],
            allow: "Allow frame counting…",
            allow_why: "Windows only lets administrators and the “Performance Log Users” group \
                        count frames. ORBIT can add you to this group: Windows will ask you to \
                        confirm. You will then have to sign out and back in.",
            allowed: "Done. Sign out of Windows and back in.",
            not_allowed: "Nothing was changed.",
            denied: "Frames per second: Settings > Games > “Allow frame counting”, then sign in \
                     to Windows again",
            failed: "Frames per second: cannot be counted for now",
        }
    }
}

/// A value of the band under its label. The graph has no text.
#[derive(Debug, PartialEq)]
struct Cell {
    label: &'static str,
    value: String,
    width: f32,
}

const GRAPH: f32 = 120.0;

fn cells(items: &[Item], load: &Load, stats: Option<Stats>, french: bool) -> Vec<Cell> {
    let pick = |fr, en| if french { fr } else { en };
    let cell = |label, value: Option<String>, width| Cell {
        label,
        value: value.unwrap_or_else(|| "–".into()),
        width,
    };
    let percent = |v: Option<f32>| v.map(|v| format!("{v:.0}{}%", pick("\u{a0}", "")));
    let degrees = |v: Option<f32>| v.map(|v| format!("{v:.0}{}°C", pick("\u{a0}", "")));
    let mut cells = Vec::new();
    for (item, _) in Item::ALL.iter().filter(|(i, _)| items.contains(i)) {
        match item {
            Item::Fps => {
                let rate = |v: fn(Stats) -> f32| stats.map(|s| format!("{:.0}", v(s)));
                cells.push(cell(pick("IPS", "FPS"), rate(|s| s.fps), 40.0));
                cells.push(cell(pick("MOY.", "AVG"), rate(|s| s.average), 40.0));
                cells.push(cell(pick("1 % BAS", "1% LOW"), rate(|s| s.low), 48.0));
            }
            Item::Cpu => cells.push(cell("CPU", percent(load.cpu), 48.0)),
            Item::Gpu => cells.push(cell("GPU", percent(load.gpu), 48.0)),
            Item::Ram => cells.push(cell("RAM", percent(load.ram), 48.0)),
            Item::Heat => {
                cells.push(cell(pick("T° GPU", "GPU T°"), degrees(load.gpu_heat), 48.0));
                // Few desktop PCs have it.
                if load.zone_heat.is_some() {
                    cells.push(cell("ACPI", degrees(load.zone_heat), 48.0));
                }
            }
            Item::Network => {
                let down = load.down.map(|v| speed(v, french));
                cells.push(cell(pick("REÇU", "DOWN"), down, 72.0));
                let up = load.up.map(|v| speed(v, french));
                cells.push(cell(pick("ENVOYÉ", "UP"), up, 72.0));
            }
            Item::Graph => cells.push(Cell {
                label: "",
                value: String::new(),
                width: GRAPH,
            }),
        }
    }
    cells
}

/// Bytes per second, for people.
pub fn speed(bytes: f64, french: bool) -> String {
    let (value, unit) = match bytes {
        b if b >= 999.5e6 => (b / 1e9, if french { "Go/s" } else { "GB/s" }),
        b if b >= 999.5e3 => (b / 1e6, if french { "Mo/s" } else { "MB/s" }),
        b => (b / 1e3, if french { "ko/s" } else { "kB/s" }),
    };
    let digits = if value < 9.95 { 1 } else { 0 };
    let text = format!("{value:.digits$} {unit}");
    if french { text.replace('.', ",") } else { text }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{self, Canvas, Input, Options, Panel, Text, Waker, color};
    use crate::perf::{self, Sampler, Trace, Wanted};
    use crate::widgets::usage;
    use std::sync::{Arc, Mutex, mpsc};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, HSTRING, Owned, PWSTR, Result, w};

    const TICK: Duration = Duration::from_secs(1);
    /// Windows takes a moment to say that a game has the screen, and to note a new game.
    const LOOK_AGAIN: Duration = Duration::from_secs(3);
    const HEIGHT: f32 = 40.0;
    const HINT: f32 = 20.0;
    /// How long the hint about rights stays, over the first game only.
    const HINT_TIME: Duration = Duration::from_secs(10);
    const MARGIN: f32 = 12.0;
    const FRAMES: usize = 120;
    const MAX_FAILURES: u32 = 3;

    #[derive(Default)]
    struct Shared {
        access: Access,
        stop: bool,
    }

    /// Follows the active window, and shows the band over a full screen one.
    pub struct Band {
        shared: Arc<Mutex<Shared>>,
        waker: Option<Waker>,
        thread: Option<JoinHandle<()>>,
    }

    impl Band {
        /// Changed settings need a new band. `notify` runs on its thread when `access` changes,
        /// and must not wait for the window thread: dropping the band waits for it.
        pub fn start(
            settings: Settings,
            french: bool,
            notify: impl Fn() + Send + 'static,
        ) -> std::io::Result<Band> {
            Band::launch(settings, french, notify, false)
        }

        /// `anywhere` also shows it over a window that is not in full screen.
        fn launch(
            settings: Settings,
            french: bool,
            notify: impl Fn() + Send + 'static,
            anywhere: bool,
        ) -> std::io::Result<Band> {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let theirs = shared.clone();
            let (tx, rx) = mpsc::channel();
            let thread = std::thread::Builder::new().spawn(move || {
                let _ = tx.send(Waker::here());
                if let Err(e) = run(&settings, french, &theirs, notify, anywhere) {
                    crate::log(&format!("band stopped: {e}"));
                }
            })?;
            Ok(Band {
                shared,
                waker: rx.recv().ok(),
                thread: Some(thread),
            })
        }

        pub fn access(&self) -> Access {
            self.shared.lock().unwrap().access
        }
    }

    /// Must happen before the app ends: Windows would keep listening to frames without it.
    impl Drop for Band {
        fn drop(&mut self) {
            self.shared.lock().unwrap().stop = true;
            if let Some(waker) = self.waker {
                waker.wake();
            }
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    struct Hook(HWINEVENTHOOK);

    impl Hook {
        /// Reports to this thread. Nothing enters the other process.
        fn new(event: u32, pid: u32) -> Hook {
            let mode = WINEVENT_OUTOFCONTEXT;
            Hook(unsafe { SetWinEventHook(event, event, None, Some(on_change), pid, 0, mode) })
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }

    extern "system" fn on_change(
        _: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        object: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        // Every caret and list item that moves is reported too.
        let moved = object == OBJID_WINDOW.0 && window == unsafe { GetForegroundWindow() };
        if event == EVENT_SYSTEM_FOREGROUND || moved {
            Waker::here().wake();
        }
    }

    /// Listens to the frames of this process, if the settings show them and Windows agrees.
    fn listen(settings: &Settings, pid: u32) -> (Option<Trace>, Access) {
        let shows = |i| settings.items.contains(&i);
        if !shows(Item::Fps) && !shows(Item::Graph) {
            return (None, Access::Unknown);
        }
        match Trace::start(pid) {
            Ok(trace) => (Some(trace), Access::Granted),
            Err(e) if e.code() == E_ACCESSDENIED => (None, Access::Denied),
            Err(e) => {
                crate::log(&format!("frames: {e}"));
                (None, Access::Failed)
            }
        }
    }

    /// What exists only while the band is on the screen.
    struct Shown {
        window: HWND,
        pid: u32,
        panel: Panel,
        trace: Option<Trace>,
        sampler: Sampler,
        access: Access,
    }

    impl Shown {
        fn new(settings: &Settings, window: HWND, pid: u32) -> Result<Shown> {
            let has = |i| settings.items.contains(&i);
            let (trace, access) = listen(settings, pid);
            let mut sampler = Sampler::new(Wanted {
                gpu: has(Item::Gpu),
                heat: has(Item::Heat),
                network: has(Item::Network),
                cores: false,
            })?;
            // Rates need a first reading to compare with.
            sampler.read();
            Ok(Shown {
                window,
                pid,
                panel: Panel::new(Options {
                    click_through: true,
                    ..Default::default()
                })?,
                trace,
                sampler,
                access,
            })
        }

        fn update(
            &mut self,
            settings: &Settings,
            french: bool,
            screen: &RECT,
            hint: bool,
            log: bool,
        ) -> Result<()> {
            let load = self.sampler.read();
            let (stats, graph) = match &self.trace {
                Some(trace) => trace.read(FRAMES),
                None => (None, Vec::new()),
            };
            if log {
                crate::log(&format!("probe band: {stats:?} {load:?}"));
            }
            let hint = match self.access {
                _ if !hint => None,
                Access::Denied => Some(texts(french).denied),
                Access::Failed => Some(texts(french).failed),
                _ => None,
            };
            let cells = cells(&settings.items, &load, stats, french);
            let width = cells.iter().map(|c| c.width).sum::<f32>() + 16.0;
            let (w, h) = match hint {
                Some(_) => (width.max(600.0), HEIGHT + HINT),
                None => (width, HEIGHT),
            };
            let right = matches!(settings.corner, Corner::TopRight | Corner::BottomRight);
            let bottom = matches!(settings.corner, Corner::BottomLeft | Corner::BottomRight);
            // The first time puts the panel on the screen of the game, which sets its scale.
            for _ in 0..2 {
                let px = |v: f32| (v * self.panel.scale()).round() as i32;
                let x = match right {
                    true => screen.right - px(MARGIN + w),
                    false => screen.left + px(MARGIN),
                };
                let y = match bottom {
                    true => screen.bottom - px(MARGIN + h),
                    false => screen.top + px(MARGIN),
                };
                self.panel.place(x, y, w, h)?;
            }
            // A game that is itself above the others would hide it.
            let flags = SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE;
            let _ =
                unsafe { SetWindowPos(self.panel.window, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
            self.panel.draw(|c| draw(c, &cells, &graph, hint))
        }
    }

    fn draw(c: &Canvas, cells: &[Cell], graph: &[f32], hint: Option<&str>) {
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w: c.w,
            h: c.h,
        };
        c.fill(all, 12.0, color(0x000000, 0.72));
        let grey = color(0xffffff, 0.62);
        let mut x = 8.0;
        for cell in cells {
            let row = |y, h| Rect {
                x: x + 2.0,
                y,
                w: cell.width - 4.0,
                h,
            };
            if cell.label.is_empty() {
                draw_graph(c, row(6.0, HEIGHT - 12.0), graph);
            } else {
                let label = Text {
                    size: 9.0,
                    color: grey,
                    ..Default::default()
                };
                c.text(cell.label, row(5.0, 12.0), &label);
                let value = Text {
                    bold: true,
                    ..Default::default()
                };
                c.text(&cell.value, row(17.0, 18.0), &value);
            }
            x += cell.width;
        }
        if let Some(hint) = hint {
            let row = Rect {
                x: 10.0,
                y: HEIGHT - 3.0,
                w: c.w - 20.0,
                h: HINT,
            };
            let style = Text {
                size: 10.0,
                ..Default::default()
            };
            c.text(hint, row, &style);
        }
    }

    /// The higher the line, the longer the frame.
    fn draw_graph(c: &Canvas, r: Rect, graph: &[f32]) {
        // At least 30 frames per second at the top, so that a steady game gives a flat line.
        let top = graph.iter().copied().fold(1000.0 / 30.0, f32::max);
        let step = r.w / (FRAMES - 1) as f32;
        let at = |i: usize| {
            let x = r.x + r.w - (graph.len() - 1 - i) as f32 * step;
            (x, r.y + r.h * (1.0 - graph[i] / top))
        };
        for i in 1..graph.len() {
            c.line(at(i - 1), at(i), 1.2, color(0x5ee08a, 1.0));
        }
    }

    fn run(
        settings: &Settings,
        french: bool,
        shared: &Mutex<Shared>,
        notify: impl Fn(),
        anywhere: bool,
    ) -> Result<()> {
        let tell = |access| {
            let before = std::mem::replace(&mut shared.lock().unwrap().access, access);
            if before != access {
                notify();
            }
        };
        // Known before the first game, so that the settings can already offer to allow it.
        tell(listen(settings, unsafe { GetCurrentProcessId() }).1);
        let _active = Hook::new(EVENT_SYSTEM_FOREGROUND, 0);
        let mut followed = (0, None);
        let mut shown: Option<Shown> = None;
        let mut next = Instant::now();
        let mut again = Some(Instant::now() + LOOK_AGAIN);
        let mut hint_end = None;
        let mut failures = 0;
        loop {
            if shared.lock().unwrap().stop {
                return Ok(());
            }
            let window = unsafe { GetForegroundWindow() };
            let mut pid = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut pid)) };
            if pid != followed.0 {
                // A window may become full screen without becoming active.
                let moves = (pid != 0).then(|| Hook::new(EVENT_OBJECT_LOCATIONCHANGE, pid));
                followed = (pid, moves);
                again = Some(Instant::now() + LOOK_AGAIN);
            }
            // Over the game, only the active window can end the band.
            let same = shown
                .as_ref()
                .is_some_and(|s| s.window == window && s.pid == pid);
            let screen = if anywhere {
                screen_of(window)
            } else {
                full_screen(window, pid).filter(|_| same || !settings.games_only || is_game(pid))
            };
            if again.is_some_and(|t| t <= Instant::now()) {
                again = None;
            }
            let Some(screen) = screen.filter(|_| pid != 0 && !settings.items.is_empty()) else {
                // Frees everything and stops listening to frames.
                shown = None;
                let left = again.map(|t| t.saturating_duration_since(Instant::now()));
                match panel::wait(left) {
                    None => return Ok(()),
                    Some(events) if events.is_empty() => {}
                    // The event may come before the new window is active, or known as a game.
                    Some(_) => again = Some(Instant::now() + LOOK_AGAIN),
                }
                continue;
            };
            if !same {
                // The previous one ends first: there is only one session.
                drop(shown.take());
                let new = match Shown::new(settings, window, pid) {
                    Ok(new) => new,
                    Err(e) if failures >= MAX_FAILURES => return Err(e),
                    Err(_) => {
                        failures += 1;
                        if panel::wait(Some(TICK)).is_none() {
                            return Ok(());
                        }
                        continue;
                    }
                };
                tell(new.access);
                shown = Some(new);
                next = Instant::now() + TICK;
            } else if Instant::now() >= next
                && let Some(band) = &mut shown
            {
                next = Instant::now() + TICK;
                let hint = Instant::now() < *hint_end.get_or_insert(next + HINT_TIME);
                match band.update(settings, french, &screen, hint, anywhere) {
                    Ok(()) => failures = 0,
                    Err(e) if failures >= MAX_FAILURES => return Err(e),
                    // The graphics card may have been reset: starts again.
                    Err(_) => {
                        failures += 1;
                        shown = None;
                    }
                }
            }
            let left = next.saturating_duration_since(Instant::now());
            match panel::wait(Some(left)) {
                Some(events) if events.iter().any(|(_, e)| *e == Input::Close) => return Ok(()),
                Some(_) => {}
                None => return Ok(()),
            }
        }
    }

    fn screen_of(window: HWND) -> Option<RECT> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST) };
        let known = unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool();
        known.then_some(info.rcMonitor)
    }

    /// The screen this window covers, if it does.
    fn full_screen(window: HWND, pid: u32) -> Option<RECT> {
        let mut r = RECT::default();
        let mut class = [0; 16];
        let (style, len) = unsafe {
            GetWindowRect(window, &mut r).ok()?;
            let len = GetClassNameW(window, &mut class) as usize;
            (GetWindowLongW(window, GWL_STYLE) as u32, len)
        };
        let class = String::from_utf16_lossy(&class[..len]);
        let desktop = class == "Progman" || class == "WorkerW";
        // With a hidden taskbar, a maximized window covers the screen too, but keeps its title.
        // Some games keep the title out of the screen, and are not maximized.
        let titled = style & WS_CAPTION.0 == WS_CAPTION.0 && unsafe { IsZoomed(window) }.as_bool();
        if desktop || titled || pid == unsafe { GetCurrentProcessId() } {
            return None;
        }
        let s = screen_of(window)?;
        let covers = r.left <= s.left && r.top <= s.top && r.right >= s.right;
        (covers && r.bottom >= s.bottom).then_some(s)
    }

    // shortcut: a game that Windows does not know, out of the folders of stores, needs "anything in
    // full screen"; add a list of the user if it happens
    fn is_game(pid: u32) -> bool {
        if unsafe { SHQueryUserNotificationState() } == Ok(QUNS_RUNNING_D3D_FULL_SCREEN) {
            return true;
        }
        process_path(pid).is_ok_and(|path| usage::is_game(&path) || known_game(&path))
    }

    fn process_path(pid: u32) -> Result<String> {
        let mut path = [0; 1024];
        let mut len = path.len() as u32;
        unsafe {
            let access = PROCESS_QUERY_LIMITED_INFORMATION;
            let process = Owned::new(OpenProcess(access, false, pid)?);
            let out = PWSTR(path.as_mut_ptr());
            QueryFullProcessImageNameW(*process, PROCESS_NAME_WIN32, out, &mut len)?;
        }
        Ok(String::from_utf16_lossy(&path[..len as usize]))
    }

    /// Windows keeps the programs it takes for games, to turn its game mode on.
    // Observed behaviour of Windows 10 and 11, not a documented API.
    fn known_game(path: &str) -> bool {
        let mut key = HKEY::default();
        let list = w!(r"System\GameConfigStore\Children");
        let opened = unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, list, None, KEY_READ, &mut key) };
        if opened.is_err() {
            return false;
        }
        let key = unsafe { Owned::new(key) };
        for i in 0.. {
            let mut name = [0; 256];
            let mut len = name.len() as u32;
            let out = Some(PWSTR(name.as_mut_ptr()));
            let found = unsafe { RegEnumKeyExW(*key, i, out, &mut len, None, None, None, None) };
            if found.is_err() {
                break;
            }
            let mut value = [0u16; 1024];
            let mut size = size_of_val(&value) as u32;
            let read = unsafe {
                RegGetValueW(
                    *key,
                    &HSTRING::from_wide(&name[..len as usize]),
                    w!("MatchedExeFullPath"),
                    RRF_RT_REG_SZ,
                    None,
                    Some(value.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            // The size counts the zero at the end.
            let value = &value[..(size as usize / 2).saturating_sub(1).min(1023)];
            let value = String::from_utf16_lossy(value);
            if read.is_ok() && value.to_lowercase() == path.to_lowercase() {
                return true;
            }
        }
        false
    }

    /// `--probe-band`: for 20 seconds, shows the band over the active window, even if it is not in
    /// full screen, and writes in the log if frames could be counted. Changes no setting.
    pub fn probe() -> Result<()> {
        perf::clean();
        let french = unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x0c;
        let band = Band::launch(Settings::default(), french, || {}, true).map_err(Error::from)?;
        std::thread::sleep(Duration::from_secs(20));
        crate::log(&format!("probe band: access to frames {:?}", band.access()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_a_restart_and_bad_files() {
        let settings = Settings {
            on: true,
            games_only: false,
            items: vec![Item::Fps, Item::Graph],
            corner: Corner::BottomRight,
        };
        let text = settings.to_json().to_string();
        let read = |t: &str| Settings::from_json(&parse_json(t.as_bytes()).unwrap());
        assert_eq!(read(&text), settings);
        assert_eq!(read("[]"), Settings::default());
        let odd = read(r#"{"on":3,"items":["cpu","cpu",7,"x"],"corner":"middle"}"#);
        assert_eq!(odd.items, [Item::Cpu]);
        assert_eq!((odd.on, odd.corner), (true, Corner::TopLeft));
        // Turned off by the user, it stays off.
        assert!(!read(r#"{"on":false}"#).on);
    }

    #[test]
    fn values_of_the_band() {
        let load = Load {
            cpu: Some(41.6),
            zone_heat: Some(50.0),
            ..Default::default()
        };
        let stats = Stats {
            fps: 143.7,
            average: 140.0,
            low: 97.2,
        };
        let values = |items: &[Item], stats, french| -> Vec<String> {
            let cells = cells(items, &load, stats, french).into_iter();
            cells.map(|c| format!("{} {}", c.label, c.value)).collect()
        };
        let items = [Item::Cpu, Item::Fps, Item::Heat];
        let expected = [
            "FPS 144",
            "AVG 140",
            "1% LOW 97",
            "CPU 42%",
            "GPU T° –",
            "ACPI 50°C",
        ];
        assert_eq!(values(&items, Some(stats), false), expected);
        assert_eq!(values(&[Item::Fps], None, true)[0], "IPS –");
        assert!(values(&[], None, true).is_empty());
    }

    #[test]
    fn speeds() {
        assert_eq!(speed(0.0, true), "0,0 ko/s");
        assert_eq!(speed(12_345.0, false), "12 kB/s");
        assert_eq!(speed(999_600.0, false), "1.0 MB/s");
        assert_eq!(speed(12.6e6, true), "13 Mo/s");
        assert_eq!(speed(1.25e9, false), "1.2 GB/s");
    }
}
