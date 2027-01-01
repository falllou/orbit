//! The thread of the widgets: their windows, the pointer, the menu, and when to work.

use super::clock::{COLORS, Look, Style};
use super::edit::Editor;
use super::layout::{Screen, free_spot, hidden, inside, overlap, screen_of, shown_at, snap};
use super::live::{Click, Env, Field, Widget};
use super::pc::Power;
use super::skin::Tint;
use super::usage::Usage;
use super::worker::{Answer, Worker};
use super::*;
use crate::ambience;
use crate::icons;
use crate::logic::Rect;
use crate::media::Track;
use crate::menu::{self, Item};
use crate::music::Ear;
use crate::panel::{self, Input, Layer, Options, Panel, Waker};
use crate::plans::{self, LOOKS};
use crate::sound::Sound;
use crate::taskbar::compact;
use std::cell::Cell;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::System::Com::*;
use windows::Win32::System::Variant::VARIANT;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::Dialogs::{CC_FULLOPEN, CC_RGBINIT, CHOOSECOLORW, ChooseColorW};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Input::KeyboardAndMouse::{VK_BACK, VK_DELETE, VK_ESCAPE, VK_RETURN};
use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
use windows::Win32::UI::Shell::{
    FOS_FORCEFILESYSTEM, FOS_PICKFOLDERS, FileOpenDialog, IFileOpenDialog, IFolderView,
    IShellBrowser, IShellWindows, SID_STopLevelBrowser, SIGDN_FILESYSPATH, SVGIO_ALLVIEW,
    SWC_DESKTOP, SWFO_NEEDDISPATCH, ShellExecuteW, ShellWindows,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, Interface, Result, w};

const FILE: &str = "widgets.json";
const USAGE_FILE: &str = "widgets-usage.json";
/// Time counted that a power cut may lose.
const USAGE_SAVE: Duration = Duration::from_secs(300);
/// The largest file `write_all` can make.
const MAX_FILE: u64 = 32 << 20;
/// Windows move in animations: the look at what they cover waits for the end.
const SETTLE: Duration = Duration::from_millis(300);

enum Command {
    Add(Kind),
    Track(Option<Track>),
    Still(bool),
    Agenda,
    Volume,
    Ambience,
    Stop,
}

/// The widgets are shown until this is dropped.
pub struct Widgets {
    tx: Sender<Command>,
    waker: Waker,
}

impl Widgets {
    /// Were widgets left on the desktop by the previous run? If not, no need to start.
    pub fn any_saved() -> bool {
        read_file().is_some_and(|all| !all.is_empty())
    }

    pub fn start() -> Result<Widgets> {
        let saved = read_file().unwrap_or_default();
        Self::start_with(saved, true)
    }

    fn start_with(saved: Vec<Saved>, keep: bool) -> Result<Widgets> {
        let (tx, rx) = channel();
        let (ready, started) = channel();
        std::thread::spawn(move || {
            let _ = ready.send(Waker::here());
            if let Err(e) = Desk::new(keep).and_then(|mut desk| {
                desk.show(saved);
                desk.run(&rx)
            }) {
                crate::log(&format!("widgets stopped: {e}"));
            }
        });
        let waker = started
            .recv()
            .map_err(|_| windows::core::Error::from(E_FAIL))?;
        Ok(Widgets { tx, waker })
    }

    pub fn add(&self, kind: Kind) {
        self.tell(Command::Add(kind));
    }

    /// What the island plays now, for the cover. To be called at each change of track or cover.
    pub fn set_track(&self, track: Option<Track>) {
        self.tell(Command::Track(track));
    }

    pub fn agenda_changed(&self) {
        self.tell(Command::Agenda);
    }

    pub fn volume_changed(&self) {
        self.tell(Command::Volume);
    }

    /// See `crate::ambience`.
    pub fn ambience_changed(&self) {
        self.tell(Command::Ambience);
    }

    /// No animation: pictures stop moving.
    pub fn set_still(&self, still: bool) {
        self.tell(Command::Still(still));
    }

    fn tell(&self, command: Command) {
        let _ = self.tx.send(command);
        self.waker.wake();
    }
}

impl Drop for Widgets {
    fn drop(&mut self) {
        self.tell(Command::Stop);
    }
}

fn file() -> Option<PathBuf> {
    crate::store::path(FILE)
}

fn read_file() -> Option<Vec<Saved>> {
    let path = file()?;
    if std::fs::metadata(&path).ok()?.len() > MAX_FILE {
        return None;
    }
    let bytes = std::fs::read(&path).ok()?;
    let all = read_all(&bytes);
    if all.is_none() {
        // The next change would write over what the user may still want to recover.
        let _ = std::fs::rename(&path, path.with_extension("damaged.json"));
        crate::log("widgets: the file was damaged, put aside");
    }
    all
}

thread_local! {
    static WAKER: Cell<Option<Waker>> = const { Cell::new(None) };
    /// Windows were opened, closed or moved.
    static MOVED: Cell<bool> = const { Cell::new(false) };
    /// Another window became the active one.
    static SWITCHED: Cell<bool> = const { Cell::new(false) };
}

extern "system" fn on_window(
    _: HWINEVENTHOOK,
    event: u32,
    _: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    let switched = event == EVENT_SYSTEM_FOREGROUND && !SWITCHED.replace(true);
    // Moves come by hundreds: one wake up is enough.
    if (!MOVED.replace(true) || switched)
        && let Some(waker) = WAKER.get()
    {
        waker.wake();
    }
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn new(first: u32, last: u32, process: u32, thread: u32) -> Hook {
        let flags = WINEVENT_OUTOFCONTEXT;
        Hook(unsafe { SetWinEventHook(first, last, None, Some(on_window), process, thread, flags) })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

struct Tile {
    widget: Widget,
    panel: Panel,
    /// In pixels of the desktop.
    at: Rect,
    /// What the window shows now.
    drawn: Option<View>,
    /// When the content may change by itself.
    next: Instant,
    /// Under other windows: nothing is worked out for it.
    hidden: bool,
}

/// The button is down on a widget.
struct Press {
    window: HWND,
    pointer: POINT,
    from: Rect,
    moved: bool,
    /// Something in the widget is turned or slid: it does not move itself.
    held: bool,
}

struct Desk {
    tiles: Vec<Tile>,
    screens: Vec<Screen>,
    env: Env,
    press: Option<Press>,
    /// The widget being typed in, by its window.
    editor: Option<(Editor, HWND, Field)>,
    /// Never shown: hears that Explorer started again, while no widget is left to hear it.
    _listener: Panel,
    hooks: Option<[Hook; 2]>,
    /// Moves of the active window, while a widget is covered.
    follow: Option<Hook>,
    look_at: Option<Instant>,
    power: Option<Power>,
    /// Measured only while `Env::levels` is there.
    sound: Option<Sound>,
    /// Time in apps is counted, and was last saved then.
    counting: Option<Instant>,
    /// False for the probe, which leaves the file of the user alone.
    keep: bool,
    /// Counted for the probe.
    draws: u32,
}

impl Desk {
    fn new(keep: bool) -> Result<Desk> {
        // Unless it fails for another reason, COM was only started before.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        WAKER.set(Some(Waker::here()));
        // The low ten bits hold the language; 0x0c is French.
        let fr = unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x0c;
        Ok(Desk {
            tiles: Vec::new(),
            screens: screens(),
            env: Env {
                fr,
                now: 0.0,
                offset: 0.0,
                track: None,
                usage: Usage::default(),
                still: false,
                levels: None,
                worker: Worker::new(Waker::here()),
            },
            press: None,
            editor: None,
            _listener: Panel::new(Options::default())?,
            hooks: None,
            follow: None,
            look_at: None,
            power: None,
            sound: None,
            counting: None,
            keep,
            draws: 0,
        })
    }

    fn show(&mut self, saved: Vec<Saved>) {
        for one in saved {
            self.open(one);
        }
        self.arrange();
    }

    fn open(&mut self, saved: Saved) {
        match new_panel(saved.kind) {
            Ok(panel) => self.tiles.push(Tile {
                widget: Widget::new(saved),
                panel,
                at: Rect {
                    x: 0.0,
                    y: 0.0,
                    w: 0.0,
                    h: 0.0,
                },
                drawn: None,
                next: Instant::now(),
                hidden: false,
            }),
            Err(e) => crate::log(&format!("widget not opened: {e}")),
        }
    }

    fn run(&mut self, rx: &Receiver<Command>) -> Result<()> {
        loop {
            self.watch();
            let now = Instant::now();
            if self.look_at.is_some_and(|t| t <= now) {
                self.look_at = None;
                self.look();
            }
            self.env.refresh_time();
            let mut learned = false;
            for (number, reply) in self.env.worker.replies() {
                let mut tiles = self.tiles.iter_mut();
                // The widget may be gone, or want something else by now.
                if let Some(tile) = tiles.find(|t| t.widget.pending == Some(number)) {
                    learned |= tile.widget.reply(reply);
                    tile.next = now;
                }
            }
            if learned {
                self.save();
            }
            for i in 0..self.tiles.len() {
                if let Some(click) = self.tiles[i].widget.ask_first(self.env.fr) {
                    self.answer(i, click);
                }
            }
            let dark = self.power.as_ref().is_some_and(Power::screen_off);
            self.listen(dark);
            for i in 0..self.tiles.len() {
                if self.tiles[i].widget.stirred() {
                    self.tiles[i].next = now;
                }
                if self.tiles[i].widget.rings(&self.env) {
                    self.tiles[i].next = now;
                    let flags = SND_ALIAS | SND_ASYNC;
                    let _ = unsafe { PlaySoundW(w!("SystemExclamation"), None, flags) };
                }
                // Drawn once even when covered: a window first shown while the desktop is being
                // shown stays behind it.
                let tile = &self.tiles[i];
                if !dark && (!tile.hidden || tile.drawn.is_none()) && tile.next <= now {
                    self.refresh(i);
                }
            }
            let seen = self.tiles.iter().filter(|t| !dark && !t.hidden);
            let next = seen.map(|t| t.next);
            let alarms = self.tiles.iter().filter_map(|t| t.widget.alarm(&self.env));
            let next = next.chain(self.look_at);
            let next = next.chain(alarms.map(|left| now + left)).min();
            let wait = next.map(|t| t.saturating_duration_since(Instant::now()));
            let Some(events) = panel::wait(wait) else {
                return Ok(());
            };
            for (window, input) in events {
                self.input(window, input);
            }
            self.end_edit(false);
            if MOVED.take() && self.look_at.is_none() {
                self.look_at = Some(Instant::now() + SETTLE);
            }
            let switched = SWITCHED.take();
            if switched {
                self.follow = None;
            }
            self.count(switched || dark != self.power.as_ref().is_some_and(Power::screen_off));
            if self.power.as_ref().is_some_and(Power::battery_changed) {
                self.wake_kind(Kind::Batteries);
                self.wake_alive();
            }
            while let Ok(command) = rx.try_recv() {
                match command {
                    Command::Add(kind) => self.add(kind),
                    Command::Track(track) => self.play(track),
                    Command::Still(still) => {
                        self.env.still = still;
                        self.wake_kind(Kind::Gif);
                        self.wake_alive();
                        self.wake_music();
                    }
                    Command::Agenda => self.wake_kind(Kind::Agenda),
                    Command::Ambience => {
                        for tile in &mut self.tiles {
                            tile.drawn = None;
                            tile.next = Instant::now();
                        }
                    }
                    Command::Volume => self.wake_kind(Kind::Volume),
                    Command::Stop => {
                        self.end_edit(true);
                        self.stop_counting();
                        return Ok(());
                    }
                }
            }
        }
    }

    /// The sound is measured only while a widget that shows it is seen, and music plays.
    fn listen(&mut self, dark: bool) {
        let playing = self.env.track.as_ref().is_some_and(|t| t.playing);
        let seen = |t: &Tile| !t.hidden && t.widget.hears();
        let calm = dark || self.env.still || pc::on_battery();
        if calm || !playing || !self.tiles.iter().any(seen) {
            // One last drawing, at rest.
            if self.sound.take().is_some() {
                self.env.levels = None;
                self.wake_music();
            }
            return;
        }
        let sound = self.sound.get_or_insert_with(Sound::start);
        self.env.levels = Some(sound.levels());
    }

    /// Listens to other windows only while there are widgets.
    fn watch(&mut self) {
        if self.tiles.is_empty() {
            self.hooks = None;
            self.follow = None;
            self.power = None;
            return;
        }
        if self.power.is_none() {
            // Without it, widgets only work a little more than needed.
            self.power = Power::watch(Waker::here())
                .inspect_err(|e| crate::log(&format!("widgets, power: {e}")))
                .ok();
        }
        if self.hooks.is_none() {
            self.hooks = Some([
                Hook::new(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, 0),
                Hook::new(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MINIMIZEEND, 0, 0),
            ]);
            self.look();
        }
        // The active window can also change its size without the mouse, such as Win + an arrow.
        // shortcut: another window that closes or moves by itself is seen at the next change of
        // active window, hear all windows if a widget is seen late
        if !self.tiles.iter().any(|t| t.hidden) {
            self.follow = None;
        } else if self.follow.is_none() {
            let mut process = 0;
            let window = unsafe { GetForegroundWindow() };
            let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
            if thread != 0 {
                let event = EVENT_OBJECT_LOCATIONCHANGE;
                self.follow = Some(Hook::new(event, event, process, thread));
            }
        }
    }

    fn wake_kind(&mut self, kind: Kind) {
        for tile in self
            .tiles
            .iter_mut()
            .filter(|t| t.widget.saved.kind == kind)
        {
            tile.next = Instant::now();
        }
    }

    fn play(&mut self, track: Option<Track>) {
        let id = |t: &Option<Track>| t.as_ref().map(|t| t.cover_id);
        let new_cover = id(&track) != id(&self.env.track);
        self.env.track = track;
        for tile in &mut self.tiles {
            tile.widget.track_changed(new_cover);
        }
        self.wake_music();
    }

    /// What moves by itself may start or stop.
    fn wake_alive(&mut self) {
        for tile in self.tiles.iter_mut().filter(|t| t.widget.is_alive()) {
            tile.next = Instant::now();
        }
    }

    fn wake_music(&mut self) {
        self.wake_kind(Kind::Cover);
        self.wake_kind(Kind::Spectrum);
    }

    /// Follows the active app, only while a widget shows the time spent.
    fn count(&mut self, switched: bool) {
        let wanted = |t: &Tile| matches!(t.widget.saved.kind, Kind::ScreenTime | Kind::GameTime);
        // A probe shows made up times.
        let wanted = self.keep && self.tiles.iter().any(wanted);
        if !wanted {
            self.stop_counting();
            return;
        }
        let first = self.counting.is_none();
        if first {
            if let Some(path) = crate::store::path(USAGE_FILE).filter(|_| self.keep) {
                self.env.usage = Usage::read(&std::fs::read(path).unwrap_or_default());
            }
            self.counting = Some(Instant::now());
        }
        self.env.refresh_time();
        let (now, offset) = (self.env.now, self.env.offset);
        if first || switched {
            let dark = self.power.as_ref().is_some_and(Power::screen_off);
            let app = if dark { None } else { pc::active_app() };
            self.env.usage.switch(now, offset, app);
        } else {
            self.env.usage.count(now, offset);
        }
        if self.counting.is_some_and(|t| t.elapsed() > USAGE_SAVE) {
            self.counting = Some(Instant::now());
            self.save_usage();
        }
    }

    fn stop_counting(&mut self) {
        if self.counting.take().is_some() {
            self.env.usage.switch(self.env.now, self.env.offset, None);
            self.save_usage();
        }
    }

    fn save_usage(&self) {
        if self.keep
            && let Some(path) = crate::store::path(USAGE_FILE)
            && let Err(e) = crate::store::replace_file(&path, self.env.usage.write().as_bytes())
        {
            crate::log(&format!("widgets, usage not saved: {e}"));
        }
    }

    /// Finds which widgets are wholly under other windows, a full screen app included.
    fn look(&mut self) {
        let windows = windows();
        for tile in &mut self.tiles {
            let above = windows.iter().take_while(|w| w.0 != tile.panel.window);
            let above: Vec<Rect> = above.filter_map(|w| w.1).collect();
            let covered = hidden(tile.at, &above);
            if tile.hidden && !covered {
                tile.next = Instant::now();
            }
            tile.hidden = covered;
        }
    }

    fn refresh(&mut self, i: usize) {
        let tile = &mut self.tiles[i];
        tile.next = Instant::now() + tile.widget.refresh(&self.env);
        if tile.drawn.as_ref() == Some(&tile.widget.view) {
            return;
        }
        self.draws += 1;
        if let Err(e) = paint(&mut tile.panel, &tile.widget) {
            crate::log(&format!("widget not drawn: {e}"));
            // The graphics card was reset, for one: start again with a new window.
            if let Err(e) = self.remake(i) {
                crate::log(&format!("widget not made again: {e}"));
            }
        }
        let tile = &mut self.tiles[i];
        tile.drawn = Some(tile.widget.view.clone());
    }

    fn remake(&mut self, i: usize) -> Result<()> {
        let tile = &mut self.tiles[i];
        tile.panel = new_panel(tile.widget.saved.kind)?;
        let (w, h) = tile.widget.saved.units();
        tile.panel.place(tile.at.x as i32, tile.at.y as i32, w, h)?;
        paint(&mut tile.panel, &tile.widget)
    }

    /// Puts each widget where it was left, or on a screen that is still there.
    fn arrange(&mut self) {
        self.screens = screens();
        let mut taken = Vec::new();
        for tile in &mut self.tiles {
            let saved = &tile.widget.saved;
            let r = sized(saved, &self.screens);
            tile.at = shown_at(r, &taken, &self.screens);
            taken.push(tile.at);
            let (w, h) = saved.units();
            if let Err(e) = tile.panel.place(tile.at.x as i32, tile.at.y as i32, w, h) {
                crate::log(&format!("widget not placed: {e}"));
            }
            tile.drawn = None;
            tile.next = Instant::now();
        }
        self.look();
    }

    fn save(&self) {
        let all: Vec<Saved> = self.tiles.iter().map(|t| t.widget.saved.clone()).collect();
        if self.keep
            && let Some(path) = file()
            && let Err(e) = crate::store::replace_file(&path, write_all(&all).as_bytes())
        {
            crate::log(&format!("widgets not saved: {e}"));
        }
    }

    fn add(&mut self, kind: Kind) {
        self.add_sized(kind, kind.info().size);
    }

    fn add_sized(&mut self, kind: Kind, size: Size) {
        if self.tiles.len() >= MAX_WIDGETS {
            return;
        }
        self.screens = screens();
        let Some(screen) = self.screens.first() else {
            return;
        };
        let mut saved = blank(kind, size);
        let (w, h) = saved.units();
        let others: Vec<Rect> = self.tiles.iter().map(|t| t.at).collect();
        let (w, h) = (w * screen.scale, h * screen.scale);
        let icons = desktop_icons()
            .inspect_err(|e| crate::log(&format!("widgets, desktop icons: {e}")))
            .unwrap_or_default();
        let mut r = free_spot(w, h, &[&others[..], &icons].concat(), screen);
        // A full desktop: over the icons rather than over a widget.
        if others.iter().any(|o| overlap(o, &r)) {
            r = free_spot(w, h, &others, screen);
        }
        (saved.x, saved.y) = (r.x.round(), r.y.round());
        self.open(saved);
        self.arrange();
        self.save();
    }

    fn input(&mut self, window: HWND, input: Input) {
        if input == Input::Screen {
            // A widget dragged to another screen takes its scale there.
            if self.press.is_none() {
                self.revive();
                self.arrange();
            } else if let Some(tile) = self.tiles.iter_mut().find(|t| t.panel.window == window) {
                tile.drawn = None;
                tile.next = Instant::now();
            }
            return;
        }
        let Some(i) = self.tiles.iter().position(|t| t.panel.window == window) else {
            return;
        };
        match input {
            Input::Down(x, y) => {
                let held = self.tiles[i].widget.grab(x, y);
                self.tiles[i].next = Instant::now();
                self.press = Some(Press {
                    window,
                    pointer: pointer(),
                    from: self.tiles[i].at,
                    moved: false,
                    held,
                });
            }
            Input::Move(x, y) => self.drag(i, x, y),
            Input::Up(x, y) => {
                let press = self.press.take().filter(|p| p.window == window);
                self.tiles[i].widget.release();
                if press.as_ref().is_some_and(|p| !p.moved) {
                    self.click(i, x, y);
                } else if press.is_some_and(|p| !p.held) {
                    let tile = &mut self.tiles[i];
                    (tile.widget.saved.x, tile.widget.saved.y) = (tile.at.x, tile.at.y);
                    self.save();
                    self.arrange();
                }
            }
            Input::RightUp(..) => self.menu(i),
            Input::Wheel(delta) => {
                self.tiles[i].widget.wheel(delta);
                self.tiles[i].next = Instant::now();
            }
            Input::Text(c) => self.key(i, c.encode_utf8(&mut [0; 4])),
            Input::Key(VK_BACK) => self.key(i, "⌫"),
            Input::Key(VK_RETURN) => self.key(i, "="),
            Input::Key(VK_ESCAPE | VK_DELETE) => self.key(i, "C"),
            _ => {}
        }
    }

    /// Only the calculator takes the keyboard.
    fn key(&mut self, i: usize, key: &str) {
        self.tiles[i].widget.key(&self.env, key);
        self.tiles[i].next = Instant::now();
    }

    fn click(&mut self, i: usize, x: f32, y: f32) {
        self.env.refresh_time();
        let click = self.tiles[i].widget.click(&self.env, x, y);
        self.answer(i, click);
    }

    fn answer(&mut self, i: usize, click: Click) {
        self.tiles[i].next = Instant::now();
        match click {
            Click::Nothing => {}
            Click::Changed => self.save(),
            Click::Page(url) => {
                let url = HSTRING::from(url);
                unsafe { ShellExecuteW(None, w!("open"), &url, None, None, SW_SHOWNORMAL) };
            }
            Click::Folder | Click::File => match choose(matches!(click, Click::File)) {
                Ok(path) => {
                    self.tiles[i].widget.typed(Field::All, path);
                    self.save();
                }
                // Closing the dialog is not a problem.
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => {}
                Err(e) => crate::log(&format!("widgets, folder: {e}")),
            },
            Click::Confirm(text, ask) => {
                if self.agreed(i, &text) {
                    self.tiles[i].widget.work(&self.env, ask);
                }
            }
            Click::Edit { field, at, text } => {
                self.end_edit(true);
                let tile = &self.tiles[i];
                let scale = tile.panel.scale();
                let place = Rect {
                    x: tile.at.x + at.x * scale,
                    y: tile.at.y + at.y * scale,
                    // A small widget is too narrow to read a line.
                    w: at.w.max(260.0) * scale,
                    h: at.h * scale,
                };
                let screen = screen_of(&place, &self.screens);
                let place = screen.map_or(place, |s| inside(place, &s.work));
                let lines = tile.widget.saved.kind == Kind::Note;
                match Editor::open(place, scale, &text, lines) {
                    Ok(editor) => self.editor = Some((editor, tile.panel.window, field)),
                    Err(e) => crate::log(&format!("widget editor: {e}")),
                }
            }
        }
    }

    /// Keeps what was typed once the user is done, or right now.
    fn end_edit(&mut self, now: bool) {
        let ended = |e: &(Editor, HWND, Field)| e.0.ended().or(now.then_some(true));
        let Some(keep) = self.editor.as_ref().and_then(ended) else {
            return;
        };
        let Some((editor, window, field)) = self.editor.take() else {
            return;
        };
        let tile = self.tiles.iter_mut().find(|t| t.panel.window == window);
        if let Some(tile) = tile.filter(|_| keep) {
            tile.widget.typed(field, editor.text());
            tile.next = Instant::now();
            self.save();
        }
    }

    /// Explorer takes the widgets with it when it stops.
    fn revive(&mut self) {
        let desktop = unsafe { GetShellWindow() };
        for i in 0..self.tiles.len() {
            let owner = unsafe { GetWindow(self.tiles[i].panel.window, GW_OWNER) };
            if owner.unwrap_or_default() != desktop
                && let Err(e) = self.remake(i)
            {
                crate::log(&format!("widget not made again: {e}"));
            }
        }
    }

    fn drag(&mut self, i: usize, x: f32, y: f32) {
        let Some(press) = &mut self.press else {
            return;
        };
        let tile = &mut self.tiles[i];
        if press.window != tile.panel.window || (tile.widget.saved.locked && !press.held) {
            return;
        }
        let now = pointer();
        let (dx, dy) = (now.x - press.pointer.x, now.y - press.pointer.y);
        // Under this distance, it is a click.
        if !press.moved && dx.abs().max(dy.abs()) < 5 {
            return;
        }
        press.moved = true;
        if press.held {
            tile.widget.slide(x, y);
            tile.next = Instant::now();
            return;
        }
        let r = Rect {
            x: press.from.x + dx as f32,
            y: press.from.y + dy as f32,
            ..tile.at
        };
        let Some(screen) = screen_of(&r, &self.screens) else {
            return;
        };
        let (w, h) = tile.widget.saved.units();
        let r = Rect {
            w: w * screen.scale,
            h: h * screen.scale,
            ..r
        };
        let window = tile.panel.window;
        let others = self.tiles.iter().filter(|t| t.panel.window != window);
        let others: Vec<Rect> = others.map(|t| t.at).collect();
        let r = snap(r, &others, &screen);
        let tile = &mut self.tiles[i];
        tile.at = Rect {
            x: r.x.round(),
            y: r.y.round(),
            ..r
        };
        let _ = tile.panel.place(tile.at.x as i32, tile.at.y as i32, w, h);
    }

    fn resize(&mut self, i: usize, size: Size) {
        let saved = &mut self.tiles[i].widget.saved;
        saved.size = size;
        let r = sized(saved, &self.screens);
        if let Some(screen) = screen_of(&r, &self.screens) {
            let r = inside(r, &screen.work);
            (saved.x, saved.y) = (r.x.round(), r.y.round());
        }
        self.save();
        self.arrange();
    }

    fn set_look(&mut self, i: usize, look: Look) {
        self.tiles[i].widget.saved.text = look.write();
        self.answer(i, Click::Changed);
    }

    /// Asks first when the user wrote something that would be lost.
    fn may_remove(&self, i: usize) -> bool {
        let saved = &self.tiles[i].widget.saved;
        if !matches!(saved.kind, Kind::Note | Kind::Tasks) || saved.text.trim().is_empty() {
            return true;
        }
        let text = t(
            self.env.fr,
            "Retirer ce widget et effacer son contenu ?",
            "Remove this widget and erase its content?",
        );
        self.agreed(i, text)
    }

    /// "No" is the answer of a key pressed too fast.
    fn agreed(&self, i: usize, text: &str) -> bool {
        let window = Some(self.tiles[i].panel.window);
        let flags = MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2 | MB_SETFOREGROUND;
        let answer = unsafe { MessageBoxW(window, &HSTRING::from(text), w!("ORBIT"), flags) };
        answer == IDYES
    }

    fn menu(&mut self, i: usize) {
        const LOCK: usize = 1;
        const REMOVE: usize = 2;
        const EDIT: usize = 3;
        const CLEAR: usize = 4;
        const RESET: usize = 5;
        const FORGET: usize = 6;
        const CHROME: usize = 7;
        const SIZE: usize = 10;
        const STYLE: usize = 20;
        const COLOR: usize = 30;
        const ANY_COLOR: usize = 50;
        const PLAN: usize = 60;
        const TINT: usize = 80;
        const ADD: usize = 100;
        let fr = self.env.fr;
        let widget = &self.tiles[i].widget;
        let saved = &widget.saved;
        let window = self.tiles[i].panel.window;
        let look = Look::read(&saved.text);
        let plan = matches!(saved.kind, Kind::ClaudePlan | Kind::CodexPlan);
        let act = |id, icon, french, english| Item::act(id, t(fr, french, english)).icon(icon);
        let sub =
            |icon, french, english, items| Item::sub(t(fr, french, english), items).icon(icon);
        let mut items = Vec::new();
        if !saved.kind.info().ask.0.is_empty() {
            items.push(act(EDIT, icons::PENCIL, "Modifier…", "Edit…"));
        }
        if matches!(saved.kind, Kind::Timer | Kind::Stopwatch) {
            items.push(act(RESET, icons::ROTATE_CW, "Remettre à zéro", "Reset"));
        }
        if matches!(saved.kind, Kind::ScreenTime | Kind::GameTime) {
            let (french, english) = ("Effacer le temps enregistré", "Erase the recorded time");
            items.push(act(FORGET, icons::TRASH_2, french, english));
        }
        if widget.has_done_tasks() {
            let (french, english) = ("Effacer les tâches faites", "Clear done tasks");
            items.push(act(CLEAR, icons::CIRCLE_CHECK, french, english));
        }
        if saved.kind == Kind::Text {
            let chrome = act(
                CHROME,
                icons::SPARKLES,
                "Lettres chromées",
                "Chrome letters",
            );
            items.push(chrome.on(saved.chrome));
        }
        if plan {
            let now = plans::look(&saved.text);
            let looks = LOOKS.iter().enumerate();
            let looks = looks.map(|(n, l)| Item::act(PLAN + n, t(fr, l.2, l.3)).on(n == now));
            items.push(sub(icons::EYE, "Affichage", "Display", looks.collect()));
        }
        if saved.kind == Kind::Clock {
            let styles = Style::ALL.iter().enumerate();
            let styles =
                styles.map(|(n, s)| Item::act(STYLE + n, s.0.name(fr)).on(s.0 == look.style));
            items.push(sub(icons::CLOCK, "Style", "Style", styles.collect()));
            let colors = COLORS.iter().enumerate();
            let colors = colors.map(|(n, (rgb, french, english))| {
                let color = Item::act(COLOR + n, t(fr, french, english));
                color.dot(*rgb).on(*rgb == look.rgb)
            });
            let any = COLORS.iter().all(|c| c.0 != look.rgb);
            let other = act(ANY_COLOR, icons::PIPETTE, "Autre couleur…", "Other color…");
            let colors = colors.chain([other.on(any)]).collect();
            items.push(sub(icons::PALETTE, "Couleur", "Color", colors));
        } else if !saved.chrome && ambience::current().is_none() {
            // Letters of metal have no card, and an ambience chooses for all.
            let tints = Tint::ALL.iter().enumerate();
            let tints = tints.map(|(n, (tint, _))| {
                let item = Item::act(TINT + n, tint.name(fr)).on(*tint == saved.tint);
                item.dot(tint.skin(saved.kind).from)
            });
            items.push(sub(icons::PALETTE, "Couleur", "Color", tints.collect()));
        }
        let names = [("Petit", "Small"), ("Moyen", "Medium"), ("Grand", "Large")];
        let sizes = Size::ALL.iter().zip(names);
        let sizes = sizes.map(|(size, (french, english))| {
            Item::act(SIZE + *size as usize, t(fr, french, english)).on(*size == saved.size)
        });
        items.push(sub(icons::MAXIMIZE, "Taille", "Size", sizes.collect()));
        items.push(act(LOCK, icons::LOCK, "Verrouiller", "Lock").on(saved.locked));
        items.push(Item::line());
        let families = families(fr, ADD, |kind| Some(picture(kind)));
        items.push(sub(
            icons::PLUS,
            "Ajouter un widget",
            "Add a widget",
            families,
        ));
        items.push(act(
            REMOVE,
            icons::TRASH_2,
            "Retirer ce widget",
            "Remove this widget",
        ));
        let choice = menu::popup(window, &items, None);
        match choice {
            LOCK => {
                let saved = &mut self.tiles[i].widget.saved;
                saved.locked = !saved.locked;
                self.save();
            }
            EDIT => {
                let click = self.tiles[i].widget.edit();
                self.answer(i, click);
            }
            CLEAR => {
                self.tiles[i].widget.clear_done_tasks();
                self.answer(i, Click::Changed);
            }
            FORGET => {
                self.env.usage.clear();
                self.save_usage();
                self.wake_kind(Kind::ScreenTime);
                self.wake_kind(Kind::GameTime);
            }
            CHROME => {
                let saved = &mut self.tiles[i].widget.saved;
                saved.chrome = !saved.chrome;
                self.answer(i, Click::Changed);
            }
            RESET => {
                self.tiles[i].widget.reset_timer();
                self.answer(i, Click::Nothing);
            }
            REMOVE if self.may_remove(i) => {
                self.tiles.remove(i);
                self.save();
            }
            STYLE..COLOR => {
                if let Some((style, _)) = Style::ALL.get(choice - STYLE) {
                    self.set_look(
                        i,
                        Look {
                            style: *style,
                            ..look
                        },
                    );
                }
            }
            COLOR..ANY_COLOR => {
                if let Some((rgb, ..)) = COLORS.get(choice - COLOR) {
                    self.set_look(i, Look { rgb: *rgb, ..look });
                }
            }
            ANY_COLOR => {
                if let Some(rgb) = choose_color(window, look.rgb) {
                    self.set_look(i, Look { rgb, ..look });
                }
            }
            TINT..ADD => {
                if let Some((tint, _)) = Tint::ALL.get(choice - TINT) {
                    let tile = &mut self.tiles[i];
                    tile.widget.saved.tint = *tint;
                    tile.drawn = None;
                    self.answer(i, Click::Changed);
                }
            }
            PLAN..TINT => {
                if let Some(look) = LOOKS.get(choice - PLAN) {
                    self.tiles[i].widget.typed(Field::All, look.0.into());
                    self.answer(i, Click::Changed);
                }
            }
            SIZE..STYLE => {
                if let Some(size) = Size::ALL.get(choice - SIZE) {
                    self.resize(i, *size);
                }
            }
            ADD.. => {
                if let Some(info) = KINDS.get(choice - ADD) {
                    self.add(info.kind);
                }
            }
            _ => {}
        }
    }
}

/// The menus that add a widget: the kinds that have a picture, `add` and their place in `KINDS`.
pub fn families(fr: bool, add: usize, picture: fn(Kind) -> Option<&'static str>) -> Vec<Item> {
    let family = |family: &Family| {
        let own = KINDS.iter().enumerate();
        let own = own.filter(|(_, info)| info.kind.family() == *family);
        let own = own.filter_map(|(k, info)| {
            Some(Item::act(add + k, info.name(fr)).icon(picture(info.kind)?))
        });
        let icon = match family {
            Family::Pc => icons::MONITOR,
            Family::Money => icons::DATABASE,
            Family::Sky => icons::CLOUD_SUN,
            Family::Day => icons::CALENDAR_DAYS,
        };
        Item::sub(family.name(fr), own.collect()).icon(icon)
    };
    Family::ALL.iter().map(family).collect()
}

/// The picture of a kind in the menu that adds one.
fn picture(kind: Kind) -> &'static str {
    compact::picture(kind).unwrap_or(match kind {
        Kind::Cover => icons::DISC_3,
        Kind::Calculator => icons::CALCULATOR,
        Kind::Text => icons::TYPE,
        Kind::ScreenTime => icons::MONITOR,
        Kind::GameTime => icons::GAMEPAD_2,
        _ => icons::CLOCK,
    })
}

/// A GIF chosen by the user. An error when the dialog is closed too.
pub fn choose_file() -> Result<String> {
    choose(true)
}

pub fn choose_folder() -> Result<String> {
    choose(false)
}

/// A GIF, or a folder.
fn choose(gif: bool) -> Result<String> {
    unsafe {
        let dialog: IFileOpenDialog =
            CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        let options = dialog.GetOptions()? | FOS_FORCEFILESYSTEM;
        if gif {
            dialog.SetOptions(options)?;
            dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                pszName: w!("GIF"),
                pszSpec: w!("*.gif"),
            }])?;
        } else {
            dialog.SetOptions(options | FOS_PICKFOLDERS)?;
        }
        dialog.Show(None)?;
        let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = name.to_string();
        CoTaskMemFree(Some(name.0.cast()));
        path.map_err(|_| E_INVALIDARG.into())
    }
}

/// The dialog of Windows. `None` when it is closed without choosing.
fn choose_color(window: HWND, rgb: u32) -> Option<u32> {
    // Red and blue change places between the two.
    let swap = |c: u32| c.swap_bytes() >> 8;
    let mut others = [COLORREF(0xffffff); 16];
    let mut dialog = CHOOSECOLORW {
        lStructSize: size_of::<CHOOSECOLORW>() as u32,
        hwndOwner: window,
        rgbResult: COLORREF(swap(rgb)),
        lpCustColors: others.as_mut_ptr(),
        Flags: CC_RGBINIT | CC_FULLOPEN,
        ..Default::default()
    };
    let chosen = unsafe { ChooseColorW(&mut dialog) }.as_bool();
    chosen.then(|| swap(dialog.rgbResult.0))
}

fn blank(kind: Kind, size: Size) -> Saved {
    Saved {
        kind,
        size,
        x: 0.0,
        y: 0.0,
        locked: false,
        text: String::new(),
        place: None,
        chrome: false,
        tint: Default::default(),
    }
}

fn new_panel(kind: Kind) -> Result<Panel> {
    Panel::new(Options {
        layer: Layer::Desktop,
        keyboard: kind == Kind::Calculator,
        ..Default::default()
    })
}

fn paint(panel: &mut Panel, widget: &Widget) -> Result<()> {
    let (view, skin) = (&widget.view, widget.skin());
    panel.draw(|c| {
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w: c.w,
            h: c.h,
        };
        draw::back(c, all, view, &skin);
        draw::draw(c, all, view, &skin);
    })
}

/// The saved place, with the size it has at the scale of its screen.
fn sized(saved: &Saved, screens: &[Screen]) -> Rect {
    let (w, h) = saved.units();
    let r = Rect {
        x: saved.x,
        y: saved.y,
        w,
        h,
    };
    let scale = screen_of(&r, screens).map_or(1.0, |s| s.scale);
    Rect {
        w: (w * scale).round(),
        h: (h * scale).round(),
        ..r
    }
}

fn pointer() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

fn rect(r: &RECT) -> Rect {
    Rect {
        x: r.left as f32,
        y: r.top as f32,
        w: (r.right - r.left) as f32,
        h: (r.bottom - r.top) as f32,
    }
}

/// The main one comes first.
fn screens() -> Vec<Screen> {
    extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
        // SAFETY: the list below, for the time of the call.
        let all = unsafe { &mut *(data.0 as *mut Vec<Screen>) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut same) = (96, 96);
        unsafe {
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let main = info.dwFlags & MONITORINFOF_PRIMARY != 0;
                let place = if main { 0 } else { all.len() };
                all.insert(
                    place,
                    Screen {
                        work: rect(&info.rcWork),
                        scale: dpi as f32 / 96.0,
                    },
                );
            }
        }
        true.into()
    }
    let mut all: Vec<Screen> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Top level windows from the front to the back, with the place of those that hide what is behind.
fn windows() -> Vec<(HWND, Option<Rect>)> {
    extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
        // SAFETY: the list below, for the time of the call.
        let all = unsafe { &mut *(data.0 as *mut Vec<(HWND, Option<Rect>)>) };
        let style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
        // A layered window may let see through it.
        let solid = style & (WS_EX_LAYERED | WS_EX_TRANSPARENT).0 == 0;
        let shown = unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
        let mut place = None;
        if solid && shown {
            let mut cloaked = 0u32;
            let mut r = RECT::default();
            unsafe {
                // On another virtual desktop, or a suspended app: visible, but not on the screen.
                let _ = DwmGetWindowAttribute(
                    window,
                    DWMWA_CLOAKED,
                    (&raw mut cloaked).cast(),
                    size_of::<u32>() as u32,
                );
                // Without the invisible borders that `GetWindowRect` counts.
                let known = DwmGetWindowAttribute(
                    window,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut r).cast(),
                    size_of::<RECT>() as u32,
                );
                if known.is_ok() && cloaked == 0 {
                    place = Some(rect(&r));
                }
            }
        }
        all.push((window, place));
        true.into()
    }
    let mut all: Vec<(HWND, Option<Rect>)> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Where the icons of the desktop are. Reads places only, not names.
fn desktop_icons() -> Result<Vec<Rect>> {
    unsafe {
        let shell: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let (none, mut handle) = (VARIANT::default(), 0);
        let how = SWFO_NEEDDISPATCH;
        let desktop = shell.FindWindowSW(&none, &none, SWC_DESKTOP, &mut handle, how)?;
        let browser: IShellBrowser = desktop
            .cast::<IServiceProvider>()?
            .QueryService(&SID_STopLevelBrowser)?;
        let view = browser.QueryActiveShellView()?;
        let mut origin = POINT::default();
        if !ClientToScreen(view.GetWindow()?, &mut origin).as_bool() {
            return Err(windows::core::Error::from_thread());
        }
        let view: IFolderView = view.cast()?;
        let mut cell = POINT::default();
        view.GetSpacing(&mut cell)?;
        let mut icons = Vec::new();
        for i in 0..view.ItemCount(SVGIO_ALLVIEW)? {
            let item = view.Item(i)?;
            let at = view.GetItemPosition(item);
            CoTaskMemFree(Some(item as *const _));
            let at = at?;
            icons.push(Rect {
                x: (origin.x + at.x) as f32,
                y: (origin.y + at.y) as f32,
                w: cell.x as f32,
                h: cell.y as f32,
            });
        }
        Ok(icons)
    }
}

/// A made up answer and text for what would ask a server, read a folder or show private times.
fn sample(kind: Kind, now: f64) -> Option<(&'static str, Vec<Answer>)> {
    let today = (now / time::DAY).floor() as i64;
    let hour = (now / 3600.0).floor() as i64;
    let place = online::Place {
        name: "Lyon".into(),
        latitude: 45.76,
        longitude: 4.84,
        zone: "Europe/Paris".into(),
    };
    let (w, h) = (96u32, 96u32);
    let shade = |i: u32| {
        let (x, y) = (i % w, i / w);
        [90 + y as u8, 60 + x as u8, 200 - y as u8, 255]
    };
    let picture = Answer::Picture(Arc::new(Picture {
        w,
        h,
        pixels: (0..w * h).flat_map(shade).collect(),
    }));
    let rows = |rows: &[(&str, &str, f32)]| {
        let row = |&(label, value, gauge): &(&str, &str, f32)| Row {
            label: label.into(),
            value: value.into(),
            gauge: Some(gauge),
        };
        Answer::Rows(rows.iter().map(row).collect())
    };
    let days = [
        (3, 9.0, 2.0),
        (61, 7.0, 4.0),
        (0, 11.0, -1.0),
        (71, 1.0, -4.0),
        (45, 4.0, 1.0),
        (80, 12.0, 9.0),
    ];
    let days = (today..)
        .zip(days)
        .map(|(d, (code, high, low))| (d, code, high, low));
    Some(match kind {
        Kind::World => ("Tokyo, New York, Sydney, London", vec![]),
        Kind::Countdown => ("14/7 Vacances", vec![]),
        Kind::Tasks => ("x pain\n- courrier", vec![]),
        Kind::Note => ("Une note\nsur deux lignes", vec![]),
        Kind::Text => ("Déjà Noël", vec![]),
        Kind::Calculator => ("(12+7)×3", vec![]),
        Kind::Photos => ("-", vec![picture]),
        Kind::Cover => ("", vec![picture]),
        Kind::Batteries => (
            "",
            vec![rows(&[
                ("Casque", "82 %", 0.82),
                ("Souris", "35 %", 0.35),
                ("Clavier", "100 %", 1.0),
            ])],
        ),
        Kind::Disk => (
            "",
            vec![rows(&[
                ("C:", "412 Go libres", 0.56),
                ("D:", "1203 Go libres", 0.35),
            ])],
        ),
        Kind::Weather | Kind::Scene => {
            let weather = online::Weather {
                degrees: 8.0,
                code: 2,
                day: true,
                days: days.collect(),
                hours: (0..26)
                    .map(|h| online::Hour {
                        at: hour + h,
                        degrees: 8.0 + (h as f64 / 3.8).sin() * 4.0,
                        feels: Some(6.0),
                        code: Some([2, 3, 61, 0][h as usize / 7 % 4]),
                        day: !(6..18).contains(&h),
                    })
                    .collect(),
            };
            ("Lyon", vec![Answer::Place(place), Answer::Weather(weather)])
        }
        Kind::Air => {
            let parts = vec![("PM2.5", 8.0), ("PM10", 14.0), ("NO₂", 21.0), ("O₃", 48.0)];
            let air = online::Air { index: 32.0, parts };
            ("Lyon", vec![Answer::Place(place), Answer::Air(air)])
        }
        Kind::Sky | Kind::SunPath => ("Lyon", vec![Answer::Place(place)]),
        Kind::Wind => {
            let wind = online::Wind {
                speed: 23.0,
                gusts: Some(41.0),
                from: 315.0,
            };
            ("Lyon", vec![Answer::Place(place), Answer::Wind(wind)])
        }
        Kind::Cube => {
            let face = |n: u32| {
                let tones = [[60, 90, 230], [90, 200, 120], [230, 150, 70]];
                // Square, wide and tall ones, with an F to see how they are turned.
                let (w, h) = [(96, 96), (170, 96), (96, 200)][n as usize % 3];
                let shade = move |i: u32| {
                    let middle = |at: u32, side: u32| at.wrapping_sub((side - 96) / 2);
                    let (x, y) = (middle(i % w, w), middle(i / w, h));
                    let stem = (30..40).contains(&x) && (20..76).contains(&y);
                    let arms = (30..66).contains(&x) && matches!(y, 20..30 | 42..52);
                    let edge = x < 4 || y < 4 || x > 91 || y > 91;
                    let tone = tones[n as usize % 3];
                    let tone = tone.map(|v| if edge { v - 40 } else { v });
                    let letter = [255; 4];
                    match stem || arms {
                        true => letter,
                        false => [tone[0], tone[1], tone[2], 255],
                    }
                };
                Arc::new(Picture {
                    w,
                    h,
                    pixels: (0..w * h).flat_map(shade).collect(),
                })
            };
            ("-", vec![Answer::Pictures((0..6).map(face).collect())])
        }
        Kind::Heat => ("", vec![Answer::Heat(vec![(0, 41), (1, 36)])]),
        Kind::Currency => {
            let rate = Answer::Rate(1.08, "2026-01-02".into());
            ("100 EUR USD", vec![rate])
        }
        Kind::Ping => {
            let ms = (0..30u32).map(|i| (i != 11).then_some(5 + i * i % 7));
            ("192.0.2.1", ms.map(Answer::Ping).collect())
        }
        Kind::Site => ("example.com", vec![Answer::Site(Some((200, 84)))]),
        Kind::ClaudePlan | Kind::CodexPlan => {
            let now = std::time::UNIX_EPOCH.elapsed();
            let figures = crate::plans::sample(now.map_or(0.0, |t| t.as_secs_f64()));
            ("", vec![Answer::Plan(figures, None)])
        }
        Kind::GitHub => {
            let time = |i: i64| ((today - i * i % 29) as f64 + 0.5) * time::DAY;
            let times = (0..60).map(time).collect();
            ("example", vec![Answer::GitHub(times, false)])
        }
        Kind::Followers => ("example.com", vec![Answer::Followers(12_345)]),
        Kind::Network => {
            let rate = |i: u32| Some(200 + i * i * 37 % 900 + if i > 20 { 1500 } else { 0 });
            let mut all: Vec<Answer> = (0..29).map(|i| Answer::Ping(rate(i))).collect();
            all.push(Answer::Network("Maison".into(), Some(4)));
            all.push(Answer::Speed(Some(312.4)));
            ("", all)
        }
        Kind::Bin => ("", vec![Answer::Bin(1_288_490_189, 34)]),
        Kind::Crypto => {
            let quote = |symbol: &str, price, change| {
                let day = "24 h · EUR".into();
                let quote = feeds::Quote { price, change, day };
                (symbol.to_string(), Some(quote))
            };
            let quotes = vec![
                quote("BTC", 76_975.0, 1.24),
                quote("ETH", 2_345.67, -3.1),
                quote("SOL", 142.5, 0.4),
            ];
            ("BTC ETH SOL EUR", vec![Answer::Stocks(quotes)])
        }
        Kind::Stocks => {
            let quote = |symbol: &str, price, change| {
                let day = "2026-01-02".into();
                let quote = feeds::Quote { price, change, day };
                (symbol.to_string(), Some(quote))
            };
            let quotes = vec![quote("AAA", 182.3, 1.24), quote("BBB.XYZ", 0.52, -3.1)];
            ("AAA, BBB.XYZ", vec![Answer::Stocks(quotes)])
        }
        _ => return None,
    })
}

/// Gives a widget its made up text and answers.
fn fill(widget: &mut Widget, now: f64) {
    let Some((text, answers)) = sample(widget.saved.kind, now) else {
        return;
    };
    // The plans keep their look there.
    if !text.is_empty() {
        widget.typed(Field::All, text.into());
    }
    for answer in answers {
        widget.reply(Ok(answer));
    }
}

/// What the probes show in place of the apps, the events and the music of the user.
fn made_up(env: &mut Env) -> f64 {
    env.refresh_time();
    crate::agenda::show_sample(Some(1));
    let today = (env.local() / time::DAY).floor() as i64;
    let app = |name, seconds| format!(r#"{{"name":"{name}","seconds":{seconds},"game":true}}"#);
    let apps = [("Alpha", 5400), ("Beta", 2500), ("Gamma", 900)];
    let apps = apps.map(|(name, seconds)| app(name, seconds)).join(",");
    let usage = format!(r#"{{"days":[{{"day":{today},"apps":[{apps}]}}]}}"#);
    env.usage = Usage::read(usage.as_bytes());
    let mut track = Track::default();
    track.title = "Titre du morceau".into();
    track.artist = "Artiste".into();
    (track.duration, track.reported) = (221.0, 98.0);
    env.track = Some(track);
    env.local()
}

/// Each kind as a bar has it, for the probe of the bar.
pub fn invented(fr: bool) -> Result<Vec<Widget>> {
    let mut desk = Desk::new(false)?;
    desk.env.fr = fr;
    let mut ear = Ear::default();
    (0..40).for_each(|i| ear.hear([0.9, 0.5, 0.7, 0.4, 0.8][i % 5]));
    desk.env.levels = Some(ear.levels);
    let now = made_up(&mut desk.env);
    let all = KINDS.iter().map(|info| {
        let mut widget = Widget::new(blank(info.kind, Size::Small));
        widget.bar = true;
        fill(&mut widget, now);
        widget.refresh(&desk.env);
        widget
    });
    Ok(all.collect())
}

/// `--probe-widgets save [fr|en]`: each widget in each size, as `%TEMP%\orbit-widget-*.bmp`.
fn save_all(french: bool) -> Result<()> {
    let mut desk = Desk::new(false)?;
    desk.env.fr = french;
    let mut ear = Ear::default();
    for i in 0..40 {
        ear.hear([0.9, 0.5, 0.7, 0.4, 0.8][i % 5]);
    }
    desk.env.levels = Some(ear.levels);
    let now = made_up(&mut desk.env);
    let levels = crate::levels::Levels::start(|_| {});
    // Its first reading would write over what is made up.
    std::thread::sleep(Duration::from_millis(500));
    if let Ok(mut state) = levels.state.lock() {
        state.volume = Some(crate::levels::Volume {
            percent: 62,
            muted: false,
        });
        state.output = Some("Casque".into());
    }
    let save = |env: &Env, name: String, mut widget: Widget| -> Result<()> {
        widget.refresh(env);
        let mut panel = Panel::new(Options::default())?;
        let (w, h) = widget.saved.units();
        panel.place(0, 0, w, h)?;
        paint(&mut panel, &widget)?;
        let name = format!("orbit-widget-{name}-{}.bmp", widget.saved.size as u8);
        panel.save(&std::env::temp_dir().join(name))
    };
    for size in Size::ALL {
        // The digits in the middle of their fall.
        let now_shown = desk.env.now;
        desk.env.now = (now_shown / 60.0).floor() * 60.0 + 0.2;
        save(
            &desk.env,
            "falling".into(),
            Widget::new(blank(Kind::Flip, size)),
        )?;
        desk.env.now = now_shown;
        for info in KINDS {
            let mut widget = Widget::new(blank(info.kind, size));
            fill(&mut widget, now);
            widget.made_up = Some(cards::Measures {
                load: crate::perf::Load {
                    cpu: Some(34.0),
                    gpu: Some(62.0),
                    gpu_heat: Some(58.0),
                    zone_heat: Some(47.0),
                    ..Default::default()
                },
                cores: (0..16).map(|i| (i * 37 % 100) as f32).collect(),
                cpu_heat: None,
                fan: Some(1240),
            });
            save(&desk.env, info.id.into(), widget)?;
        }
        // The other skies, and the plan as a ring.
        let skies = [(0, true), (0, false), (2, false), (3, true), (45, true)];
        let skies = skies
            .into_iter()
            .chain([(63, true), (75, true), (95, true)]);
        for (code, day) in skies {
            let mut widget = Widget::new(blank(Kind::Weather, size));
            widget.typed(Field::All, "Lyon".into());
            for mut answer in sample(Kind::Weather, now).map_or(vec![], |s| s.1) {
                if let Answer::Weather(weather) = &mut answer {
                    (weather.code, weather.day) = (code, day);
                }
                widget.reply(Ok(answer));
            }
            save(
                &desk.env,
                format!("sky{code}{}", if day { "day" } else { "night" }),
                widget,
            )?;
        }
        save_sky(&mut desk.env, size, now, &save)?;
        let mut widget = Widget::new(blank(Kind::ClaudePlan, size));
        widget.typed(Field::All, "ring-5h".into());
        fill(&mut widget, now);
        save(&desk.env, "ring".into(), widget)?;
        for (tint, word) in Tint::ALL {
            let mut widget = Widget::new(blank(Kind::Weather, size));
            fill(&mut widget, now);
            widget.saved.tint = tint;
            save(&desk.env, format!("tint-{word}"), widget)?;
        }
        save(
            &desk.env,
            "silent".into(),
            Widget::new(blank(Kind::Cover, size)),
        )?;
        for (percent, muted) in [(0, false), (50, false), (100, false), (62, true)] {
            if let Ok(mut state) = levels.state.lock() {
                state.volume = Some(crate::levels::Volume { percent, muted });
            }
            let name = format!("volume{percent}");
            save(&desk.env, name, Widget::new(blank(Kind::Volume, size)))?;
        }
        if let Ok(mut state) = levels.state.lock() {
            let (percent, muted) = (62, false);
            state.volume = Some(crate::levels::Volume { percent, muted });
        }
        for count in [0, 3, 30] {
            let mut widget = Widget::new(blank(Kind::Tasks, size));
            let task = |i| format!("- Chose à faire numéro {i}, avec un nom assez long");
            let tasks: Vec<String> = (1..=count).map(task).collect();
            widget.typed(Field::All, format!("x pain\n{}", tasks.join("\n")));
            save(&desk.env, format!("tasks{count}"), widget)?;
        }
        for (name, count) in [("none", None), ("free", Some(0)), ("full", Some(7))] {
            crate::agenda::show_sample(count);
            let widget = Widget::new(blank(Kind::Agenda, size));
            save(&desk.env, format!("agenda-{name}"), widget)?;
        }
        crate::agenda::show_sample(Some(1));
        for faces in [0, 1, 2, 6] {
            for step in 0..4 {
                let mut widget = Widget::new(blank(Kind::Cube, size));
                widget.typed(Field::All, "-".into());
                for answer in sample(Kind::Cube, now).map_or(vec![], |s| s.1) {
                    if let Answer::Pictures(mut all) = answer {
                        all.truncate(faces);
                        widget.reply(Ok(Answer::Pictures(all)));
                    }
                }
                desk.env.now = 1000.0 + f64::from(step) * 6.3;
                save(&desk.env, format!("cube{faces}-{step}"), widget)?;
            }
        }
        desk.env.now = now_shown;
        // A stopwatch that was stopped, a timer that runs.
        let mut widget = Widget::new(blank(Kind::Stopwatch, size));
        widget.counted = 3725.43;
        save(&desk.env, "stopped".into(), widget)?;
        let mut widget = Widget::new(blank(Kind::Timer, size));
        widget.click(&desk.env, 0.0, 0.0);
        desk.env.now += 100.0;
        save(&desk.env, "running".into(), widget)?;
        desk.env.now = now_shown;
        let track = desk.env.track.clone();
        if let Some(track) = &mut desk.env.track {
            track.playing = true;
            track.title = "Un titre de morceau vraiment long (version de concert)".into();
            track.artist = "Un artiste, un autre artiste et tout un orchestre".into();
        }
        let mut widget = Widget::new(blank(Kind::Cover, size));
        fill(&mut widget, now);
        save(&desk.env, "playing".into(), widget)?;
        desk.env.track = None;
        let widget = Widget::new(blank(Kind::Cover, size));
        save(&desk.env, "nomusic".into(), widget)?;
        desk.env.track = track;
    }
    Ok(())
}

/// The sky and the world as they are not in `sample`: other hours, winds, moons, places and silences.
fn save_sky(
    env: &mut Env,
    size: Size,
    now: f64,
    save: &dyn Fn(&Env, String, Widget) -> Result<()>,
) -> Result<()> {
    let place = |name: &str, latitude, longitude, zone: &str| online::Place {
        name: name.into(),
        latitude,
        longitude,
        zone: zone.into(),
    };
    let long = place("Saint-Germain-en-Laye", 48.9, 2.09, "Europe/Paris");
    let at = |kind, place: &online::Place| {
        let mut widget = Widget::new(blank(kind, size));
        widget.typed(Field::All, place.name.clone());
        let _ = widget.reply(Ok(Answer::Place(place.clone())));
        widget
    };
    for (name, code, day, hour) in [
        ("rain", 63, true, 5.0),
        ("snow", 75, true, 12.0),
        ("storm", 95, false, 0.0),
        ("night", 0, false, 24.0),
        ("fog", 45, true, 18.0),
    ] {
        let mut widget = at(Kind::Scene, &long);
        for mut answer in sample(Kind::Scene, now).map_or(vec![], |s| s.1) {
            if let Answer::Weather(weather) = &mut answer {
                (weather.code, weather.day, weather.degrees) = (code, day, -12.0);
                for hour in &mut weather.hours {
                    (hour.code, hour.day) = (Some(code), day);
                    hour.degrees -= 20.0;
                    hour.feels = Some(hour.degrees - 4.0);
                }
                widget.reply(Ok(answer));
            }
        }
        let (w, h) = widget.saved.units();
        let line = hours_line(w, h);
        widget.grab(line.x + line.w * hour as f32 / 24.0, line.y + line.h / 2.0);
        save(env, format!("day-{name}"), widget)?;
    }
    // An hour that was looked at, long after: it is to be now again.
    let mut widget = Widget::new(blank(Kind::Scene, size));
    fill(&mut widget, now);
    let line = hours_line(280.0, 232.0);
    if size == Size::Large && widget.grab(line.x + line.w / 2.0, line.y + 5.0) {
        widget.release();
        widget.refresh(env);
        let shown = widget.hour;
        widget.glance_end = Instant::now();
        widget.refresh(env);
        crate::log(&format!("widgets: hour {shown}, then {}", widget.hour));
    }
    for (name, speed, gusts, from) in [
        ("calm", 0.4, None, 90.0),
        ("gale", 112.0, Some(158.0), 225.0),
    ] {
        let mut widget = at(Kind::Wind, &long);
        widget.reply(Ok(Answer::Wind(online::Wind { speed, gusts, from })));
        widget.saved.tint = if speed < 1.0 {
            Tint::Graphite
        } else {
            Tint::Rose
        };
        save(env, format!("wind-{name}"), widget)?;
    }
    let now = env.now;
    // The solstices of 2026.
    let (june, december) = (1_782_043_200.0, 1_797_852_600.0);
    for (name, time, place) in [
        (
            "polar-day",
            june,
            place("Tromsø", 69.65, 18.96, "Europe/Oslo"),
        ),
        (
            "polar-night",
            december,
            place("Tromsø", 69.65, 18.96, "Europe/Oslo"),
        ),
        ("summer", june, long.clone()),
        (
            "south",
            june,
            place("Auckland", -36.85, 174.76, "Pacific/Auckland"),
        ),
    ] {
        env.now = time;
        save(env, format!("sun-{name}"), at(Kind::SunPath, &place))?;
    }
    // Two weeks from one to the other.
    for (name, phase) in [
        ("new", 0.0),
        ("crescent", 0.12),
        ("full", 0.5),
        ("gibbous", 0.62),
    ] {
        env.now = sky::next_moon(now, phase);
        let mut moon = Widget::new(blank(Kind::Moon, size));
        if phase > 0.6 {
            moon.saved.tint = Tint::Plain;
        }
        save(env, format!("moon-{name}"), moon)?;
    }
    env.now = now;
    for (name, cities) in [
        ("one", "Buenos Aires"),
        ("two", "Honolulu, Auckland"),
        ("wrong", "Paris, Nullepart"),
        (
            "long",
            "Kuala Lumpur, Buenos Aires, Los Angeles, Dar es Salaam",
        ),
    ] {
        let mut world = Widget::new(blank(Kind::World, size));
        world.typed(Field::All, cities.into());
        save(env, format!("world-{name}"), world)?;
    }
    for (kind, name) in [
        (Kind::Weather, "weather"),
        (Kind::Scene, "scene"),
        (Kind::World, "world"),
        (Kind::SunPath, "sun"),
        (Kind::Wind, "wind"),
    ] {
        save(
            env,
            format!("nowhere-{name}"),
            Widget::new(blank(kind, size)),
        )?;
        if !matches!(kind, Kind::World | Kind::SunPath) {
            let mut widget = at(kind, &long);
            widget.reply(Err(Duration::from_secs(3600)));
            save(env, format!("offline-{name}"), widget)?;
        }
    }
    Ok(())
}

/// `--probe-widgets [fr|en] [small|medium|large]`: every widget, with every look of the clock and
/// of the text, for a minute, then the counts in the log. What they would ask outside is made up:
/// nothing goes on the network. The saved widgets are neither shown nor changed, nor is the time
/// spent in apps.
pub fn probe() {
    let run = || -> Result<()> {
        let words: Vec<String> = std::env::args().skip(2).collect();
        if words.first().is_some_and(|w| w == "save") {
            return save_all(words.get(1).is_none_or(|w| w == "fr"));
        }
        let mut desk = Desk::new(false)?;
        if let Some(language) = words.first() {
            desk.env.fr = language == "fr";
        }
        let sizes = ["small", "medium", "large"];
        let size = words
            .get(1)
            .and_then(|w| sizes.iter().position(|s| s == w))
            .map(|n| Size::ALL[n]);
        let now = made_up(&mut desk.env);
        let looks = Style::ALL.map(|(style, _)| {
            let look = Look {
                style,
                rgb: COLORS[0].0,
            };
            (Kind::Clock, look.write())
        });
        let others = KINDS.iter().filter(|i| i.kind != Kind::Clock);
        let others = others.map(|i| (i.kind, String::new()));
        let others = others.chain(
            [
                (Kind::Text, "chrome"),
                (Kind::ClaudePlan, "ring-5h"),
                (Kind::CodexPlan, "ring-week"),
            ]
            .map(|(kind, text)| (kind, text.to_string())),
        );
        for (n, (kind, text)) in looks.into_iter().chain(others).enumerate() {
            let size = size.unwrap_or(match kind {
                Kind::Clock if n > 0 => Size::Small,
                _ => kind.info().size,
            });
            desk.add_sized(kind, size);
            let Some(tile) = desk.tiles.get_mut(n) else {
                break;
            };
            let widget = &mut tile.widget;
            widget.saved.chrome = text == "chrome";
            if matches!(kind, Kind::Clock | Kind::ClaudePlan | Kind::CodexPlan) {
                widget.typed(Field::All, text);
            }
            fill(widget, now);
        }
        let sample = std::env::temp_dir().join("orbit-probe.gif");
        std::fs::write(&sample, gif::SAMPLE)?;
        let right = gif::check(&sample);
        crate::log(&format!("widgets: the GIF plays as expected: {right:?}"));
        for tile in &mut desk.tiles {
            if tile.widget.saved.kind == Kind::Gif {
                let path = sample.to_string_lossy().into_owned();
                tile.widget.typed(Field::All, path);
            }
        }
        let (tx, rx) = channel();
        let waker = Waker::here();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(60));
            let _ = tx.send(Command::Stop);
            waker.wake();
        });
        let ran = desk.run(&rx);
        let hidden = desk.tiles.iter().filter(|t| t.hidden).count();
        crate::log(&format!(
            "widgets: {} shown, {hidden} covered at the end, {} drawings, {} screens",
            desk.tiles.len(),
            desk.draws,
            desk.screens.len(),
        ));
        // Its reader keeps the file open.
        drop(desk);
        std::thread::sleep(Duration::from_millis(300));
        let _ = std::fs::remove_file(&sample);
        ran
    };
    if let Err(e) = run() {
        crate::log(&format!("widgets: {e}"));
    }
}
