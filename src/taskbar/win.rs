//! The thread of the bars: their windows, what they show, and when to work.

use super::apps::{self, App, MAX_PINS, Moved, Pin, Window};
use super::center::{self, Center};
use super::compact::{self, Meter};
use super::guard::{self, Guard};
use super::keys::{Act, Hook as Keyboard};
use super::layout::{self, Area, Edge, LEVEL, Part, Side, Style, THICK, Want};
use super::preview::Preview;
use super::progress::{self, Downloads, Progress};
use super::quick::{self, DARK, EDGE, FAINT, Quick, SOFT, TEXT, accent, icon};
use super::shell::{self, Network, NetworkWatch};
use super::shrink;
use super::tray_host::Host;
use super::tray_panel::Icons;
use super::{MAX_WIDGETS, Settings};
use crate::icons;
use crate::launcher::{self, Target};
use crate::levels::{Levels, State as Level};
use crate::logic::{Rect, Spring};
use crate::media::Track;
use crate::menu::{self, Item};
use crate::panel::color;
use crate::panel::{self, Align, Canvas, Color, Input, Options, Panel, Text, Waker};
use crate::perf::Load;
use crate::plans;
use crate::sound::Sound;
use crate::start::{self, Start};
use crate::widgets::edit::Editor;
use crate::widgets::live::{Click, Env, Field, Widget};
use crate::widgets::typed;
use crate::widgets::usage::Usage;
use crate::widgets::worker::Worker;
use crate::widgets::{self, Card, KINDS, Kind, Saved, Size, View, t};
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Direct2D::Common::*;
use windows::Win32::Graphics::Direct2D::*;
use windows::Win32::Graphics::Dwm::DwmFlush;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::System::Com::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Result, w};
use windows_numerics::{Matrix3x2, Vector2};

/// Hovering an app this long shows its windows.
const HOVER: Duration = Duration::from_millis(350);
/// Leaving the bar and what it opened for this long closes them.
const LEAVE: Duration = Duration::from_millis(350);
/// Windows, screens and Explorer change in several steps.
const SETTLE: Duration = Duration::from_millis(60);
/// Explorer that insists on showing its taskbar is not fought more often than this.
const HIDE_AGAIN: Duration = Duration::from_millis(400);
const FRAME: Duration = Duration::from_millis(8);
/// Enough to measure how busy the PC is.
const SETTLE_LOAD: Duration = Duration::from_secs(1);
/// The range of icons that Windows has ready.
const ICON: i32 = 64;

/// How high the edge of the bar rises under the pointer.
const BUMP: f32 = 9.0;
const ATTENTION: Color = color(0xffa94d, 1.0);

/// The figures of the PC, while a bar shows them.
const SPECS: Duration = Duration::from_secs(5);

/// What other threads tell the bar.
enum Note {
    Stop,
    Key(Act),
    Guard(guard::Event),
    Icon(String, Option<Arc<Vec<u8>>>),
    Pinned(Pin, usize),
    /// Volume, battery or quick settings.
    Levels,
    Badges(Vec<(String, u32)>),
    Still(bool),
    Ambience,
    Track(Option<Track>),
    Agenda,
    /// The notifications changed.
    Center,
    /// What this PC does, and how full its disk is.
    Specs(Load, Option<f32>),
    Network(Network),
    /// The programs that are writing a download.
    Downloads(Vec<String>),
    Menu(start::Note),
    /// The notification icons that the panel shows.
    Tray,
}

/// The bar, until this is dropped, which waits for the taskbar of Windows to be asked back.
pub struct Taskbar {
    tx: Sender<Note>,
    waker: Waker,
    on: Arc<AtomicBool>,
    ended: Receiver<()>,
}

impl Taskbar {
    /// Shows the bar with the saved settings. The first one saves that it is on.
    pub fn start() -> std::io::Result<Taskbar> {
        let mut settings = Settings::load();
        settings.on = true;
        settings.save();
        Taskbar::start_with(settings, true)
    }

    pub(super) fn start_with(settings: Settings, keep: bool) -> std::io::Result<Taskbar> {
        let (tx, rx) = channel();
        let (ready, started) = channel();
        let (done, ended) = channel();
        let (on, shown) = (Arc::new(AtomicBool::new(true)), tx.clone());
        let state = Arc::clone(&on);
        std::thread::spawn(move || {
            let waker = Waker::here();
            let tell = Tell { tx: shown, waker };
            let guard = tell.clone();
            // Nothing is hidden before the guard is there.
            match Guard::start(move |event| {
                guard.send(Note::Guard(event));
                menu::close()
            }) {
                Ok(guard) => {
                    let _ = ready.send(Ok(waker));
                    if let Err(e) = Desk::run(settings, keep, guard, tell, &rx) {
                        crate::log(&format!("taskbar stopped: {e}"));
                    }
                }
                Err(e) => _ = ready.send(Err(e)),
            }
            state.store(false, Ordering::Relaxed);
            let _ = done.send(());
        });
        let waker = started
            .recv()
            .unwrap_or_else(|_| Err(std::io::ErrorKind::Other.into()))?;
        Ok(Taskbar {
            tx,
            waker,
            on,
            ended,
        })
    }

    /// False once the user, or `orbit.exe --restore-taskbar`, turned the bar off.
    pub fn is_on(&self) -> bool {
        self.on.load(Ordering::Relaxed)
    }

    /// How many notifications wait for each AppUserModelID: Windows lets nobody but its own
    /// taskbar read the badge of an app.
    pub fn set_badges(&self, badges: Vec<(String, u32)>) {
        self.tell(Note::Badges(badges));
    }

    /// What plays now, for the wide widget. To be called at each change of track, of cover or of
    /// state, and once after the start.
    pub fn set_track(&self, track: Option<Track>) {
        self.tell(Note::Track(track));
    }

    pub fn agenda_changed(&self) {
        self.tell(Note::Agenda);
    }

    /// See `crate::ambience`.
    pub fn ambience_changed(&self) {
        self.tell(Note::Ambience);
    }

    /// No animation: pictures stop moving.
    pub fn set_still(&self, still: bool) {
        self.tell(Note::Still(still));
    }

    fn tell(&self, note: Note) {
        let _ = self.tx.send(note);
        self.waker.wake();
    }
}

impl Drop for Taskbar {
    fn drop(&mut self) {
        self.tell(Note::Stop);
        menu::close();
        // If the bar hangs, the guard does the work as soon as the island ends.
        if let Err(RecvTimeoutError::Timeout) = self.ended.recv_timeout(Duration::from_secs(3)) {
            crate::log("taskbar: slow to end");
        }
    }
}

#[derive(Clone)]
struct Tell {
    tx: Sender<Note>,
    waker: Waker,
}

impl Tell {
    fn send(&self, note: Note) {
        let _ = self.tx.send(note);
        self.waker.wake();
    }
}

// What Windows told this thread since the last look. Many come at once: one wake up is enough.
const WINDOWS: u32 = 1;
const ACTIVE: u32 = 2;
const MOVED: u32 = 4;
const TRAY: u32 = 8;
const PLACE: u32 = 16;
const GIVE_UP: u32 = 32;
const SCREENS: u32 = 64;
const PROGRESS: u32 = 128;
const START: u32 = 256;

thread_local! {
    static SIGNALS: Cell<u32> = const { Cell::new(0) };
    static WAKER: Cell<Option<Waker>> = const { Cell::new(None) };
    /// The active window is one of an administrator.
    static OVER_ADMIN: Cell<bool> = const { Cell::new(false) };
    /// Windows that ask to be looked at.
    static FLASHED: RefCell<Vec<isize>> = const { RefCell::new(Vec::new()) };
    static DROPPED: RefCell<Vec<(HWND, Vec<PathBuf>)>> = const { RefCell::new(Vec::new()) };
}

fn signal(what: u32) {
    let before = SIGNALS.get();
    SIGNALS.set(before | what);
    if before & what != what
        && let Some(waker) = WAKER.get()
    {
        waker.wake();
    }
}

extern "system" fn on_event(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    child: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 || child != 0 {
        return;
    }
    match event {
        EVENT_SYSTEM_FOREGROUND => {
            signal(ACTIVE | WINDOWS);
            // The keyboard is hidden from us over the window of an administrator: the menu of
            // Windows that opens there tells of the Windows key, when the hotkey of `keys` fails.
            if OVER_ADMIN.get() && shell::is_start(window) {
                signal(START);
            }
            OVER_ADMIN.set(crate::switcher::elevated(window));
        }
        EVENT_OBJECT_LOCATIONCHANGE => {
            if window == unsafe { GetForegroundWindow() } {
                signal(MOVED);
            }
        }
        EVENT_OBJECT_SHOW => {
            if guard::trays().contains(&window) {
                signal(TRAY);
            }
        }
        _ => signal(WINDOWS),
    }
}

struct Hook(HWINEVENTHOOK);

impl Hook {
    fn new(first: u32, last: u32, process: u32, thread: u32) -> Hook {
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        Hook(unsafe { SetWinEventHook(first, last, None, Some(on_event), process, thread, flags) })
    }
}

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

const APPBAR: u32 = WM_APP + 2;

fn shell_hook() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("SHELLHOOK")) })
}

/// What the windows of `panel` do not hear by themselves.
unsafe extern "system" fn on_message(
    window: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    _: usize,
) -> LRESULT {
    const FLASH: u32 = 0x8006;
    match msg {
        APPBAR => {
            // A bar over a full screen app looks at it again too.
            signal(match wp.0 as u32 {
                ABN_POSCHANGED => PLACE,
                _ => MOVED,
            });
            return LRESULT(0);
        }
        WM_DROPFILES => {
            let drop = HDROP(wp.0 as *mut _);
            let mut paths = Vec::new();
            unsafe {
                for i in 0..DragQueryFileW(drop, u32::MAX, None).min(MAX_PINS as u32) {
                    let mut name = vec![0; DragQueryFileW(drop, i, None) as usize + 1];
                    let n = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                    paths.push(String::from_utf16_lossy(&name[..n]).into());
                }
                DragFinish(drop);
            }
            DROPPED.with_borrow_mut(|d| d.push((window, paths)));
            if let Some(waker) = WAKER.get() {
                waker.wake();
            }
            return LRESULT(0);
        }
        _ if msg == guard::give_up_message() => signal(GIVE_UP),
        _ if msg == shell_hook() => {
            match wp.0 as u32 {
                FLASH => {
                    FLASHED.with_borrow_mut(|f| f.push(lp.0));
                    signal(WINDOWS);
                }
                // A title that changes, which some do many times a second, is read when shown.
                HSHELL_WINDOWCREATED | HSHELL_WINDOWDESTROYED => signal(WINDOWS),
                HSHELL_REDRAW if progress::heard(lp.0) => signal(PROGRESS),
                HSHELL_GETMINRECT if shrink::answer(lp) => return LRESULT(1),
                _ => {}
            }
            return LRESULT(0);
        }
        _ => {}
    }
    unsafe { DefSubclassProc(window, msg, wp, lp) }
}

fn listen(window: HWND) {
    let _ = unsafe { SetWindowSubclass(window, Some(on_message), 1, 0) };
}

/// Every screen with its scale, the main one first.
fn screens() -> Vec<(Area, f32)> {
    extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
        // SAFETY: the list below, for the time of the call.
        let list = unsafe { &mut *(list.0 as *mut Vec<(Area, f32)>) };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let (mut dpi, mut same) = (96, 96);
        unsafe {
            let _ = GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            if GetMonitorInfoW(monitor, &mut info).as_bool() {
                let r = info.rcMonitor;
                let main = info.dwFlags & MONITORINFOF_PRIMARY != 0;
                let place = if main { 0 } else { list.len() };
                let area = [r.left, r.top, r.right, r.bottom];
                list.insert(place, (area, dpi as f32 / 96.0));
            }
        }
        true.into()
    }
    let mut all: Vec<(Area, f32)> = Vec::new();
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut all as isize)) };
    all
}

/// Which process and thread hold the taskbar of Windows: others once Explorer started again.
fn tray_thread() -> (u32, u32) {
    let Some(tray) = guard::trays().first().copied() else {
        return (0, 0);
    };
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(tray, Some(&mut process)) };
    (process, thread)
}

fn pointer() -> POINT {
    let mut p = POINT::default();
    let _ = unsafe { GetCursorPos(&mut p) };
    p
}

struct Bar {
    panel: Panel,
    screen: Area,
    scale: f32,
    layout: layout::Bar,
    /// What was on the screen when `layout` changed, and how far it is from there to it.
    old: layout::Bar,
    unfold: Spring,
    /// The room asked for, so as not to ask twice.
    kept: Option<Area>,
    /// An app fills this screen.
    full: bool,
    /// 0 on the screen, 1 away.
    out: Spring,
    /// How much the icons near the pointer grow.
    grow: Spring,
    /// Where the pointer is.
    over: Option<(f32, f32)>,
    /// What follows it along the edge, a little late.
    drop: Spring,
    pictures: HashMap<String, ID2D1Bitmap>,
    /// Of the track with this number, when it can be read.
    cover: Option<(u64, Option<ID2D1Bitmap>)>,
}

impl Bar {
    /// What is on the screen now.
    fn drawn(&self, edge: Edge) -> layout::Bar {
        layout::between(edge, &self.old, &self.layout, self.unfold.pos)
    }

    /// Where the part that is dragged is drawn: it follows the pointer along the bar.
    fn held(&self, edge: Edge, press: &Press) -> Option<(Part, Rect)> {
        press.to?;
        let (r, back) = (self.layout.place(press.part)?, self.layout.back);
        let along =
            |at: f32, long: f32, from: f32, whole: f32| at.min(from + whole - long).max(from);
        let (dx, dy) = (press.now.0 - press.from.0, press.now.1 - press.from.1);
        let r = match edge {
            Edge::Bottom => Rect {
                x: along(press.place.x + dx, r.w, back.x, back.w),
                ..r
            },
            _ => Rect {
                y: along(press.place.y + dy, r.h, back.y, back.h),
                ..r
            },
        };
        Some((press.part, r))
    }

    fn appbar(&self, edge: Edge) -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: self.panel.window,
            uCallbackMessage: APPBAR,
            uEdge: match edge {
                Edge::Bottom => ABE_BOTTOM,
                Edge::Left => ABE_LEFT,
                Edge::Right => ABE_RIGHT,
            },
            ..Default::default()
        }
    }

    /// Asks Windows to keep other windows out of the bar, then goes where Windows says.
    fn reserve(&mut self, side: Side, room: bool) -> Result<()> {
        let mut screen = self.screen;
        if room {
            let mut data = self.appbar(side.edge);
            let area = |r: RECT| [r.left, r.top, r.right, r.bottom];
            if self.kept.is_none() {
                unsafe { SHAppBarMessage(ABM_NEW, &mut data) };
            }
            let [left, top, right, bottom] = screen;
            data.rc = RECT {
                left,
                top,
                right,
                bottom,
            };
            unsafe { SHAppBarMessage(ABM_QUERYPOS, &mut data) };
            // Another bar may hold the same edge: this one goes beside it.
            screen = area(data.rc);
            let kept = layout::reserved(side, screen, self.scale);
            if self.kept != Some(kept) {
                self.kept = Some(kept);
                [data.rc.left, data.rc.top, data.rc.right, data.rc.bottom] = kept;
                unsafe { SHAppBarMessage(ABM_SETPOS, &mut data) };
            }
        } else {
            self.release();
        }
        let (x, y, w, h) = layout::window(side, screen, self.scale);
        self.panel.place(x, y, w, h)
    }

    fn release(&mut self) {
        if self.kept.take().is_some() {
            unsafe { SHAppBarMessage(ABM_REMOVE, &mut self.appbar(Edge::Bottom)) };
        }
    }

    /// The pixel along the edge of the middle of a part.
    fn middle(&self, side: Side, r: Rect) -> i32 {
        let along = match side.edge {
            Edge::Bottom => r.x + r.w / 2.0,
            _ => r.y + r.h / 2.0,
        };
        let from = if side.edge == Edge::Bottom { 0 } else { 1 };
        self.screen[from] + (along * self.scale) as i32
    }
}

impl Drop for Bar {
    fn drop(&mut self) {
        self.release();
    }
}

/// The button is down on a part.
struct Press {
    bar: usize,
    part: Part,
    from: (f32, f32),
    now: (f32, f32),
    /// The place of the part when the button went down.
    place: Rect,
    /// Once an app or a widget is dragged: its place among its own, and how many widgets are then
    /// before the apps.
    to: Option<(usize, usize)>,
}

struct Tile {
    widget: Widget,
    next: Instant,
}

struct Desk {
    settings: Settings,
    /// False for the probe, which leaves the files of the user alone.
    keep: bool,
    fr: bool,
    tell: Tell,
    listener: Panel,
    bars: Vec<Bar>,
    screens: Vec<(Area, f32)>,
    tray: (u32, u32),
    hooks: Vec<Hook>,
    follow: Option<Hook>,
    keyboard: Option<Keyboard>,
    levels: Levels,
    env: Env,
    widgets: Vec<Tile>,
    /// No animation is wanted.
    still: bool,
    /// Nobody could see a widget at the last look.
    unseen: bool,
    /// Widgets stop with the screen.
    power: Option<widgets::Power>,
    sound: Option<Sound>,
    meter: Option<Meter>,
    editor: Option<(Editor, usize, Field)>,
    programs: shell::Programs,
    windows: Vec<Window>,
    order: Vec<String>,
    apps: Vec<App>,
    active: isize,
    attention: Vec<isize>,
    badges: Vec<(String, u32)>,
    /// `None` while it is being read.
    icons: HashMap<String, Option<Arc<Vec<u8>>>>,
    clock: (String, String),
    /// The language of the keyboard and its country.
    language: Option<(String, String)>,
    track: Option<Track>,
    network: Network,
    _network: Option<NetworkWatch>,
    downloads: Vec<String>,
    _downloads: Option<Downloads>,
    press: Option<Press>,
    preview: Option<Preview>,
    quick: Option<Quick>,
    center: Option<Center>,
    menu: Option<Start>,
    /// The menu of Windows was asked to close, and ours comes after it.
    start_leaves: bool,
    tray_panel: Option<Icons>,
    tray_host: Option<Host>,
    /// The notification area of Windows is shown, over the bar of the main screen.
    peek: bool,
    /// The session may end: the taskbar of Windows is back meanwhile.
    ending: bool,
    hidden_at: Instant,
    hide_at: Option<Instant>,
    look_at: Option<Instant>,
    hover_at: Option<(Instant, usize, Part)>,
    leave_at: Option<Instant>,
    frame: Option<Instant>,
    dirty: bool,
}

impl Desk {
    fn run(
        settings: Settings,
        keep: bool,
        mut guard: Guard,
        tell: Tell,
        rx: &Receiver<Note>,
    ) -> Result<()> {
        // Unless it fails for another reason, COM was only started before.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        WAKER.set(Some(tell.waker));
        SIGNALS.set(0);
        OVER_ADMIN.set(crate::switcher::elevated(unsafe { GetForegroundWindow() }));
        let result = Desk::new(settings, keep, tell).and_then(|mut desk| desk.turn(rx));
        // The bars are gone by now, and their room with them.
        guard.cleaned();
        result
    }

    fn new(settings: Settings, keep: bool, tell: Tell) -> Result<Desk> {
        let listener = Panel::new(Options::default())?;
        listen(listener.window);
        let _ = unsafe { RegisterShellHookWindow(listener.window) };
        let keys = tell.clone();
        let keyboard = Keyboard::start(settings.win_key, move |act| keys.send(Note::Key(act)));
        keyboard.hidden(OVER_ADMIN.get());
        let notify = tell.clone();
        let changed = tell.clone();
        let watch = NetworkWatch::start(move |n| changed.send(Note::Network(n)))
            .inspect_err(|e| crate::log(&format!("taskbar, network: {e}")));
        let downloads = settings.progress.then(|| {
            progress::follow();
            let tell = tell.clone();
            Downloads::start(move |all| tell.send(Note::Downloads(all)))
                .inspect_err(|e| crate::log(&format!("taskbar, downloads: {e}")))
                .ok()
        });
        let downloads = downloads.flatten();
        shell::dark_menus();
        let mut desk = Desk {
            keep,
            fr: super::french(),
            listener,
            bars: Vec::new(),
            screens: Vec::new(),
            tray: (0, 0),
            hooks: vec![
                Hook::new(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, 0),
                Hook::new(EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND, 0, 0),
                Hook::new(EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED, 0, 0),
            ],
            follow: None,
            keyboard: Some(keyboard),
            levels: Levels::start(move |_| notify.send(Note::Levels)),
            env: Env {
                fr: super::french(),
                now: 0.0,
                offset: 0.0,
                track: None,
                usage: Usage::default(),
                still: false,
                levels: None,
                worker: Worker::new(tell.waker),
            },
            widgets: Vec::new(),
            still: false,
            unseen: false,
            power: None,
            sound: None,
            meter: None,
            editor: None,
            programs: Default::default(),
            windows: Vec::new(),
            order: Vec::new(),
            apps: Vec::new(),
            active: 0,
            attention: Vec::new(),
            badges: Vec::new(),
            icons: HashMap::new(),
            clock: Default::default(),
            language: None,
            track: None,
            network: Network::default(),
            _network: watch.ok(),
            downloads: Vec::new(),
            _downloads: downloads,
            press: None,
            preview: None,
            quick: None,
            center: None,
            menu: None,
            start_leaves: false,
            tray_panel: None,
            tray_host: None,
            peek: false,
            ending: false,
            hidden_at: Instant::now(),
            hide_at: None,
            look_at: None,
            hover_at: None,
            leave_at: None,
            frame: None,
            dirty: true,
            settings,
            tell,
        };
        for saved in desk.settings.widgets.clone() {
            desk.widgets.push(tile(saved));
        }
        desk.follow_active();
        desk.look();
        // The bars are drawn first, then the taskbar of Windows goes.
        desk.build()?;
        // `Levels` does not tell its first readings: the battery shows then.
        desk.look_at = Some(Instant::now() + Duration::from_secs(1));
        Ok(desk)
    }

    /// Makes the bars, one for each screen. Also when screens change, or Explorer starts again.
    fn build(&mut self) -> Result<()> {
        self.close_all();
        quick::read_accent();
        self.press = None;
        self.bars.clear();
        self.screens = screens();
        self.tray = tray_thread();
        let empty = layout::bar(self.settings.side(), 0.0, Want::default());
        for (screen, scale) in self.screens.clone() {
            let panel = Panel::new(Options {
                look: quick::look(),
                ..Default::default()
            })?;
            listen(panel.window);
            unsafe { DragAcceptFiles(panel.window, true) };
            self.bars.push(Bar {
                panel,
                screen,
                scale,
                layout: empty.clone(),
                old: empty.clone(),
                unfold: Spring::default(),
                kept: None,
                full: false,
                out: Spring::default(),
                grow: Spring::default(),
                over: None,
                drop: Spring::default(),
                pictures: HashMap::new(),
                cover: None,
            });
        }
        self.reserve()?;
        self.look_full();
        self.draw();
        self.hooks.truncate(3);
        if self.tray.1 != 0 {
            let show = EVENT_OBJECT_SHOW;
            self.hooks
                .push(Hook::new(show, show, self.tray.0, self.tray.1));
        }
        self.hide_tray();
        self.host_tray();
        Ok(())
    }

    /// Takes the notification icons as long as the bar has the arrow that shows them.
    fn host_tray(&mut self) {
        if self.settings.minimal {
            self.tray_host = None;
        } else if self.tray_host.is_none() {
            let tell = self.tell.clone();
            self.tray_host = Host::start(move || tell.send(Note::Tray))
                .inspect_err(|e| crate::log(&format!("taskbar, notification icons: {e}")))
                .ok();
        }
    }

    fn reserve(&mut self) -> Result<()> {
        let (side, room) = (self.settings.side(), !self.settings.hide);
        for bar in &mut self.bars {
            bar.reserve(side, room)?;
        }
        self.dirty = true;
        Ok(())
    }

    fn hide_tray(&mut self) {
        self.hide_at = None;
        if !self.peek && !self.ending {
            self.hidden_at = Instant::now();
            let front = unsafe { GetForegroundWindow() };
            if guard::trays().contains(&front) {
                // It comes out again as long as it is the active window.
                let windows = shell::windows(&mut self.programs);
                let next = windows.iter().find(|w| !w.minimized);
                let desktop = || unsafe { GetShellWindow() };
                shell::take_foreground(next.map_or_else(desktop, |w| shell::handle(w.handle)));
            }
            guard::hide();
        }
    }

    fn turn(&mut self, rx: &Receiver<Note>) -> Result<()> {
        loop {
            self.work()?;
            let Some(events) = panel::wait(self.next()) else {
                return Ok(());
            };
            for (window, input) in events {
                self.input(window, input);
            }
            self.end_edit();
            for (window, paths) in DROPPED.take() {
                self.dropped(window, paths);
            }
            while let Ok(note) = rx.try_recv() {
                match note {
                    Note::Stop => return Ok(()),
                    // Nobody would give the taskbar of Windows back: this does it now.
                    Note::Guard(guard::Event::Dead) => {
                        crate::log("taskbar: the guard ended, the bar goes too");
                        self.bars.clear();
                        guard::recover();
                        return Ok(());
                    }
                    Note::Guard(event) => {
                        self.ending = event == guard::Event::Ending;
                        self.hide_tray();
                    }
                    note => self.note(note),
                }
            }
            let signals = SIGNALS.take();
            if signals & GIVE_UP != 0 || !self.settings.on {
                if self.keep {
                    Settings::turn_off();
                }
                return Ok(());
            }
            self.told(signals);
        }
    }

    fn told(&mut self, signals: u32) {
        let now = Instant::now();
        if signals & ACTIVE != 0
            && let Some(keyboard) = &self.keyboard
        {
            keyboard.hidden(OVER_ADMIN.get());
        }
        if signals & (START | ACTIVE) != 0 {
            // Over its own menu, Windows does not let ours have the keyboard: it closes first.
            let open = shell::is_start(unsafe { GetForegroundWindow() });
            if self.start_leaves && !open {
                self.start_leaves = false;
                if self.menu.is_none() {
                    self.toggle_menu(None);
                }
            } else if signals & START != 0 && open && self.settings.win_key {
                self.start_leaves = shell::toggle_start();
            }
        }
        if signals & TRAY != 0 && !self.peek {
            self.hide_at = Some(now.max(self.hidden_at + HIDE_AGAIN));
        }
        if signals & PLACE != 0
            && let Err(e) = self.reserve()
        {
            crate::log(&format!("taskbar, place: {e}"));
        }
        if signals & ACTIVE != 0 {
            self.follow_active();
            self.end_peek();
            // Windows chose its taskbar after a window closed: nothing shows it, no event tells.
            let front = unsafe { GetForegroundWindow() };
            if !self.peek && guard::trays().contains(&front) {
                self.hide_at = Some(now);
            }
        }
        if signals & (WINDOWS | ACTIVE | SCREENS) != 0 && self.look_at.is_none() {
            self.look_at = Some(now + SETTLE);
        }
        // A bar that is away is drawn when it comes back.
        if signals & PROGRESS != 0 && self.bars.iter().any(|b| b.out.pos < 1.0) {
            self.dirty = true;
        }
        if signals & (MOVED | ACTIVE) != 0 {
            self.look_full();
        }
    }

    /// What has its time come, then the drawing.
    fn work(&mut self) -> Result<()> {
        let now = Instant::now();
        let due = |t: Option<Instant>| t.is_some_and(|t| t <= now);
        if due(self.look_at) {
            self.look_at = None;
            if self.screens != screens() || self.tray != tray_thread() {
                self.build()?;
            }
            self.look();
            // Windows may tell of an app of the Store before it is the active window, and only then.
            self.end_peek();
        }
        if due(self.hide_at) {
            self.hide_tray();
        }
        if due(self.tray_panel.as_ref().and_then(|t| t.close_at)) {
            self.tray_panel = None;
            self.dirty = true;
        }
        if due(self.leave_at) {
            // Nothing is told of the pointer between the bar and the preview.
            self.leave_at = self.near_preview().then(|| now + LEAVE);
            if self.leave_at.is_none() {
                self.leave();
            }
        }
        if self.leave_at.is_none() && (0..self.bars.len()).any(|i| self.idle(i)) {
            self.leave_at = Some(now + LEAVE);
        }
        if let Some((at, bar, part)) = self.hover_at
            && at <= now
        {
            self.hover_at = None;
            self.show_preview(bar, part);
        }
        self.refresh(now);
        self.animate();
        if self.dirty {
            self.draw();
        }
        Ok(())
    }

    /// How long nothing has to be done.
    fn next(&self) -> Option<Duration> {
        let now = Instant::now();
        if self.frame.is_some() {
            // `animate` waits for the screen.
            return Some(Duration::ZERO);
        }
        // Just after the clock changes.
        let minute = 60.05 - self.env.local().rem_euclid(60.0);
        let hover = self.hover_at.map(|h| h.0);
        let tray = self.tray_panel.as_ref().and_then(|t| t.close_at);
        let alarms = self
            .widgets
            .iter()
            .filter_map(|w| w.widget.alarm(&self.env));
        let away = self.away();
        self.widgets
            .iter()
            .filter(|_| !away)
            .map(|w| w.next)
            .chain([now + Duration::from_secs_f64(minute)])
            .chain(alarms.map(|left| now + left))
            .chain(
                [self.look_at, self.hide_at, self.leave_at, hover, tray]
                    .into_iter()
                    .flatten(),
            )
            .min()
            .map(|t| t.saturating_duration_since(now))
    }

    /// Nobody can see a widget: no bar is on the screen, or the screen is off.
    fn away(&self) -> bool {
        let gone = |(i, b): (usize, &Bar)| b.out.target != 0.0 || b.full || self.peek && i == 0;
        self.settings.minimal
            || self.power.as_ref().is_some_and(widgets::Power::screen_off)
            || self.bars.iter().enumerate().all(gone)
    }

    fn refresh(&mut self, now: Instant) {
        // Some widgets measure since the last time, which is long ago after a rest.
        const SHORT: Duration = Duration::from_secs(10);
        self.env.refresh_time();
        let clock = shell::clock();
        if clock != self.clock {
            self.clock = clock;
            self.dirty = true;
            self.show_center();
        }
        for (number, reply) in self.env.worker.replies() {
            let mut widgets = self.widgets.iter_mut();
            if let Some(tile) = widgets.find(|w| w.widget.pending == Some(number)) {
                tile.widget.reply(reply);
                tile.next = now;
            }
        }
        self.watch_power();
        let away = self.away();
        let back = std::mem::replace(&mut self.unseen, away) && !away;
        self.listen(away);
        self.pause(away);
        let mut learned = false;
        let mut measured = false;
        for (tile, saved) in self.widgets.iter_mut().zip(&mut self.settings.widgets) {
            if tile.widget.rings(&self.env) {
                tile.next = now;
                let flags = SND_ALIAS | SND_ASYNC;
                let _ = unsafe { PlaySoundW(w!("SystemExclamation"), None, flags) };
            }
            let specs = specs(saved);
            measured |= specs;
            if away {
                continue;
            }
            if tile.widget.stirred() {
                tile.next = now;
            }
            if tile.next <= now {
                let wait = if specs {
                    let tell = self.tell.clone();
                    let start =
                        || Meter::start(move |load, disk| tell.send(Note::Specs(load, disk)));
                    // Drawn again with its answer.
                    self.meter.get_or_insert_with(start).read();
                    SPECS
                } else {
                    self.dirty = true;
                    tile.widget.refresh(&self.env)
                };
                let soon = back && wait < SHORT;
                tile.next = now + if soon { wait.min(SETTLE_LOAD) } else { wait };
            }
            // The size is that of the bar. The widget itself is always a small one.
            let size = std::mem::replace(&mut saved.size, tile.widget.saved.size);
            if tile.widget.saved != *saved {
                *saved = tile.widget.saved.clone();
                learned = true;
            }
            saved.size = size;
        }
        if !measured {
            self.meter = None;
        }
        if learned {
            self.save();
        }
    }

    /// Tells when the screen goes off, as long as there are widgets.
    fn watch_power(&mut self) {
        if self.widgets.is_empty() || self.settings.minimal {
            self.power = None;
        } else if self.power.is_none() {
            self.power = widgets::Power::watch(self.tell.waker)
                .inspect_err(|e| crate::log(&format!("taskbar, power: {e}")))
                .ok();
        }
    }

    /// The sound is measured only while a widget that shows it is seen, and music plays.
    fn listen(&mut self, away: bool) {
        let playing = self.track.as_ref().is_some_and(|t| t.playing);
        let hears = |w: &Tile| w.widget.hears();
        if away || !playing || self.still || !self.widgets.iter().any(hears) {
            // One last drawing, at rest.
            if self.sound.take().is_some() {
                self.env.levels = None;
                self.wake(Kind::Spectrum, Duration::ZERO);
            }
            return;
        }
        if self.sound.is_none() {
            self.wake(Kind::Spectrum, Duration::ZERO);
        }
        let sound = self.sound.get_or_insert_with(Sound::start);
        self.env.levels = Some(sound.levels());
    }

    /// A picture moves only while a bar shows it.
    fn pause(&mut self, away: bool) {
        let still = self.still || away;
        if still != self.env.still {
            self.env.still = still;
            self.wake(Kind::Gif, Duration::ZERO);
        }
    }

    fn wake(&mut self, kind: Kind, wait: Duration) {
        for tile in &mut self.widgets {
            if tile.widget.saved.kind == kind {
                tile.next = Instant::now() + wait;
            }
        }
    }

    fn save(&self) {
        if self.keep {
            self.settings.save();
        }
    }

    // ---- The windows of other apps ----

    fn look(&mut self) {
        let front = unsafe { GetForegroundWindow() };
        // The bar and its menus do not make the app before them inactive.
        if !self.ours(front) {
            self.active = front.0 as isize;
        }
        for window in FLASHED.take() {
            if window != self.active {
                self.attention.push(window);
            }
        }
        let mut windows = shell::windows(&mut self.programs);
        windows.retain(|w| !self.ours(shell::handle(w.handle)));
        progress::look(&windows);
        self.windows = windows;
        let (active, windows) = (self.active, &self.windows);
        self.attention
            .retain(|a| *a != active && windows.iter().any(|w| w.handle == *a));
        self.group();
        let (_, now) = shell::keyboards();
        let code = shell::language(now, LOCALE_SISO639LANGNAME2).to_uppercase();
        let country = shell::language(now, LOCALE_SISO3166CTRYNAME);
        self.language = (!code.is_empty()).then_some((code, country));
        if let Some(preview) = &self.preview {
            let app = self.apps.iter().find(|a| a.key == preview.key);
            if app.is_none_or(|a| !preview.matches(a)) {
                self.preview = None;
            }
        }
        self.dirty = true;
    }

    /// Windows that the bar itself opened.
    fn ours(&self, window: HWND) -> bool {
        let panels = self.bars.iter().map(|b| b.panel.window);
        let quick = self.quick.iter().map(|q| q.panel.window);
        let menu = self.menu.iter().map(|m| m.panel.window);
        let tray = self.tray_panel.iter().map(|t| t.panel.window);
        let center = self.center.iter().map(|c| c.panel.window);
        panels
            .chain(quick)
            .chain(center)
            .chain(menu)
            .chain(tray)
            .chain([self.listener.window])
            .any(|w| w == window)
    }

    fn group(&mut self) {
        let apps = apps::group(&self.settings.pins, &self.windows, &mut self.order);
        if let Some(Part::App(n)) = self.press.as_ref().map(|p| p.part)
            && apps.get(n).map(|a| &a.key) != self.apps.get(n).map(|a| &a.key)
        {
            // What is held would be another app.
            self.press = None;
        }
        self.apps = apps;
        let mut wanted = Vec::new();
        for app in &self.apps {
            if self.icons.contains_key(&app.key) {
                continue;
            }
            let pin = app.pin.and_then(|i| self.settings.pins.get(i));
            let identity = pin.map(|p| &p.app).or(app.windows.first().map(|w| &w.app));
            let Some(identity) = identity else { continue };
            self.icons.insert(app.key.clone(), None);
            wanted.push((app.key.clone(), shell::icon_names(identity, pin)));
        }
        self.read_icons(wanted);
    }

    /// Each one comes back as a note.
    fn read_icons(&self, wanted: Vec<(String, Vec<PathBuf>)>) {
        if wanted.is_empty() {
            return;
        }
        let tell = self.tell.clone();
        launcher::on_shell_thread(move || {
            for (key, names) in wanted {
                let mut found = names
                    .iter()
                    .filter_map(|n| crate::picture::of_item(n, ICON, true).ok());
                tell.send(Note::Icon(key, found.next().map(Arc::new)));
            }
        });
    }

    /// Hears the active window move, for the one that goes full screen without another change.
    fn follow_active(&mut self) {
        let mut process = 0;
        let front = unsafe { GetForegroundWindow() };
        let thread = unsafe { GetWindowThreadProcessId(front, Some(&mut process)) };
        let event = EVENT_OBJECT_LOCATIONCHANGE;
        self.follow = (thread != 0).then(|| Hook::new(event, event, process, thread));
    }

    fn look_full(&mut self) {
        let front = unsafe { GetForegroundWindow() };
        let place = shell::active_place().filter(|_| !self.ours(front));
        for bar in &mut self.bars {
            let full = place.is_some_and(|(r, caption, maximized)| {
                layout::full_screen(r, bar.screen, caption, maximized)
            });
            if full != bar.full {
                bar.full = full;
                self.dirty = true;
            }
        }
    }

    // ---- Notes ----

    fn note(&mut self, note: Note) {
        self.dirty = true;
        match note {
            Note::Key(Act::Menu) => {
                // Tells a key that never came from a menu of Windows that opened all the same.
                let open = self.menu.is_some();
                crate::log(&format!("taskbar, Windows key: menu open {open}"));
                self.toggle_menu(None);
            }
            Note::Key(Act::App(i)) => self.press_app(0, i, true),
            Note::Icon(key, icon) => {
                self.icons.insert(key, icon);
                self.show_center();
            }
            Note::Pinned(pin, at) => self.add_pin(pin, at),
            Note::Badges(badges) => self.badges = badges,
            Note::Still(still) => self.still = still,
            Note::Ambience => {
                quick::read_accent();
                for bar in &mut self.bars {
                    bar.panel.look = quick::look();
                }
            }
            Note::Track(track) => self.track = track.filter(|t| !t.title.is_empty()),
            Note::Agenda => {
                self.wake(Kind::Agenda, Duration::ZERO);
                self.show_center();
            }
            Note::Center => self.show_center(),
            Note::Specs(load, disk) => {
                let rows = compact::specs(&load, disk, self.fr);
                let tiles = self.widgets.iter_mut().zip(&self.settings.widgets);
                for (tile, _) in tiles.filter(|(_, saved)| specs(saved)) {
                    tile.widget.view = View::Card(Card {
                        rows: rows.clone(),
                        ..Default::default()
                    });
                }
            }
            Note::Network(network) => self.network = network,
            Note::Downloads(all) => self.downloads = all,
            Note::Levels => {
                // The widget reads what another thread is told at the same time.
                self.wake(Kind::Volume, SETTLE);
                let level = self.level();
                if let Some(quick) = &mut self.quick
                    && let Err(e) = quick.show(&level)
                {
                    crate::log(&format!("taskbar, settings: {e}"));
                }
            }
            Note::Menu(note) => {
                if let Some(menu) = &mut self.menu {
                    menu.note(note);
                }
            }
            Note::Tray => {
                if let Some(Err(e)) = self.tray_panel.as_mut().map(Icons::refresh) {
                    crate::log(&format!("taskbar, notification icons: {e}"));
                }
            }
            Note::Stop | Note::Guard(_) => {}
        }
    }

    fn level(&self) -> Level {
        self.levels.state.lock().unwrap().clone()
    }

    fn answer(&mut self, answer: quick::Answer) {
        match answer {
            quick::Answer::Nothing => {}
            quick::Answer::Close => self.quick = None,
            quick::Answer::Volume(percent) => self.levels.set_volume(percent),
            quick::Answer::Brightness(percent) => self.levels.set_brightness(percent),
            quick::Answer::Mute => {
                let muted = self.level().volume.is_some_and(|v| v.muted);
                self.levels.set_muted(!muted);
            }
        }
    }

    // ---- The pointer ----

    fn input(&mut self, window: HWND, input: Input) {
        if input == Input::Screen {
            signal(SCREENS);
            return;
        }
        if self.menu.as_ref().is_some_and(|m| m.panel.window == window) {
            // The bar shows nothing of where the pointer is in the menu.
            self.dirty |= !matches!(input, Input::Move(..));
            let asked = self.menu.as_mut().and_then(|m| m.input(input));
            if self.menu.as_ref().is_some_and(Start::moving) {
                self.frame.get_or_insert_with(Instant::now);
            }
            match asked {
                Some(start::Ask::Close) => self.menu = None,
                Some(start::Ask::Pin(target, name)) => self.pin(target, name, usize::MAX),
                None => {}
            }
            return;
        }
        if self
            .quick
            .as_ref()
            .is_some_and(|q| q.panel.window == window)
        {
            let level = self.level();
            if let Some(quick) = &mut self.quick {
                let answer = quick.input(input, &level);
                self.answer(answer);
            }
            return;
        }
        if let Some(center) = &mut self.center
            && center.panel.window == window
        {
            if center.input(input) {
                self.center = None;
                self.dirty = true;
            }
            return;
        }
        if let Some(tray) = &mut self.tray_panel
            && tray.panel.window == window
        {
            if tray.input(input) {
                self.tray_panel = None;
                self.dirty = true;
            }
            return;
        }
        if self
            .preview
            .as_ref()
            .is_some_and(|p| p.panel.window == window)
        {
            self.leave_at = (input == Input::Leave).then(|| Instant::now() + LEAVE);
            match self.preview.as_mut().and_then(|p| p.input(&input)) {
                Some(super::preview::Do::Activate(window)) => {
                    self.preview = None;
                    shell::activate(window);
                }
                Some(super::preview::Do::Close(window)) => shell::close(window),
                None => {}
            }
            return;
        }
        let Some(i) = self.bars.iter().position(|b| b.panel.window == window) else {
            return;
        };
        match input {
            Input::Move(x, y) => self.moved(i, x, y),
            Input::Leave => {
                self.bars[i].over = None;
                self.bars[i].grow.target = 0.0;
                self.hover_at = None;
                self.leave_at = Some(Instant::now() + LEAVE);
                self.dirty = true;
            }
            Input::Down(x, y) => {
                self.hover_at = None;
                self.press = self.bars[i].layout.at(x, y).map(|(part, place)| Press {
                    bar: i,
                    part,
                    from: (x, y),
                    now: (x, y),
                    place,
                    to: None,
                });
                self.dirty = true;
            }
            Input::Up(x, y) => self.released(i, x, y),
            Input::RightUp(x, y) => self.context(i, x, y),
            Input::Wheel(delta) => {
                // Down is positive, and lowers the volume.
                let level = self.level();
                self.answer(quick::step(&level, -(delta as f32 / 60.0).round() as i32));
            }
            _ => {}
        }
    }

    fn moved(&mut self, i: usize, x: f32, y: f32) {
        let leaving = self.leave_at.take();
        let edge = self.settings.edge;
        let bar = &mut self.bars[i];
        let last = bar.over.replace((x, y));
        let to_preview = self.preview.is_some()
            && last.is_some_and(|last| layout::leads_away(edge, last, (x, y)));
        bar.drop.target = if edge == Edge::Bottom { x } else { y };
        // It comes up where the pointer is, not from where it was.
        if bar.grow.pos < 0.05 {
            bar.drop.snap();
        }
        bar.out.target = 0.0;
        bar.grow.target = 1.0;
        self.dirty = true;
        if let Some(press) = &mut self.press {
            let far = (x - press.from.0).abs().max((y - press.from.1).abs()) > 6.0;
            press.now = (x, y);
            if matches!(press.part, Part::App(_) | Part::Widget(_)) && (far || press.to.is_some()) {
                let left = self.settings.left;
                let (mut to, left) = bar.layout.aim(edge, press.part, (x, y), left);
                if let Part::App(from) = press.part {
                    to = apps::landing(self.settings.pins.len(), self.apps.len(), from, to);
                }
                press.to = Some((to, left));
                self.preview = None;
            }
            return;
        }
        let part = bar.layout.at(x, y).map(|p| p.0);
        let Some(part @ Part::App(n)) = part else {
            self.hover_at = None;
            if self.preview.is_some() {
                let leaving = leaving.filter(|_| !to_preview);
                self.leave_at = leaving.or(Some(Instant::now() + LEAVE));
            }
            return;
        };
        let key = self.apps.get(n).map(|a| &a.key);
        let shown = self.preview.as_ref().map(|p| (p.bar, &p.key));
        if shown.is_some() && shown == key.map(|k| (i, k)) {
            self.hover_at = None;
            return;
        }
        // Once one is shown, the next ones come at once, but not on the way to it.
        let wait = if shown.is_some() && !to_preview {
            SETTLE
        } else {
            HOVER
        };
        if to_preview || self.hover_at.is_none_or(|h| (h.1, h.2) != (i, part)) {
            self.hover_at = Some((Instant::now() + wait, i, part));
        }
    }

    fn released(&mut self, i: usize, x: f32, y: f32) {
        let Some(press) = self.press.take() else {
            return;
        };
        self.dirty = true;
        match (press.part, press.to) {
            (Part::App(from), Some((to, _))) => return self.drop_app(&press, from, to),
            (Part::Widget(n), Some((to, left))) => {
                return self.move_widget(Some(&press), n, to, left);
            }
            _ => {}
        }
        let part = self.bars[i].layout.at(x, y);
        if press.bar != i || part.map(|p| p.0) != Some(press.part) {
            return;
        }
        let Some((part, place)) = part else { return };
        self.preview = None;
        match part {
            Part::App(n) => self.press_app(i, n, false),
            Part::Start => self.toggle_menu(Some(i)),
            Part::Quick => self.toggle_quick(i, place),
            Part::Tray => self.toggle_tray(i, place),
            Part::Language => self.choose_language(i),
            Part::More => self.choose_more(i),
            Part::Widget(n) => self.press_widget(i, n, place),
            Part::Line(_) => {}
            Part::Music => {
                if !crate::media::play_pause() {
                    shell::play_pause();
                }
            }
            Part::Desktop => shell::toggle_desktop(),
            Part::Clock | Part::Bell => self.toggle_center(i, place),
        }
    }

    /// `direct`: from the keyboard, where nothing shows which windows there are.
    fn press_app(&mut self, bar: usize, n: usize, direct: bool) {
        let Some(app) = self.apps.get(n) else { return };
        let handles: Vec<isize> = app.windows.iter().map(|w| w.handle).collect();
        let front = handles.iter().position(|w| *w == self.active);
        match (handles.as_slice(), front) {
            ([], _) => {
                if let Some(pin) = app.pin.and_then(|i| self.settings.pins.get(i)) {
                    shell::open(pin, false);
                }
            }
            ([one], Some(_)) if !app.windows[0].minimized => shell::minimize(*one),
            ([one], _) => shell::activate(*one),
            (all, front) if direct => {
                let next = front.map_or(0, |i| (i + 1) % all.len());
                self.active = all[next];
                shell::activate(all[next]);
            }
            _ => self.show_preview(bar, Part::App(n)),
        }
    }

    /// Reads the titles as they are now. The place of the app may have changed.
    fn look_again(&mut self, n: usize) -> Option<usize> {
        let key = self.apps.get(n)?.key.clone();
        self.look();
        self.apps.iter().position(|a| a.key == key)
    }

    fn show_preview(&mut self, bar: usize, part: Part) {
        let Part::App(n) = part else { return };
        let Some(n) = self.look_again(n) else { return };
        let (Some(app), Some(b)) = (self.apps.get(n), self.bars.get(bar)) else {
            return;
        };
        let Some(place) = b.layout.place(Part::App(n)) else {
            return;
        };
        let pin = app.pin.and_then(|i| self.settings.pins.get(i));
        let name = pin.map_or("", |p| &p.name);
        let side = self.settings.side();
        let at = b.middle(side, place);
        self.preview = Preview::open(bar, app, name, (side, b.screen, b.scale), at)
            .inspect_err(|e| crate::log(&format!("taskbar, preview: {e}")))
            .ok();
    }

    /// The pointer is on the preview, or between the bar and it.
    fn near_preview(&self) -> bool {
        self.preview.as_ref().is_some_and(|p| {
            let mut r = RECT::default();
            if unsafe { GetWindowRect(p.panel.window, &mut r) }.is_err() {
                return false;
            }
            let area = [r.left, r.top, r.right, r.bottom];
            let [left, top, right, bottom] =
                layout::reach(self.settings.edge, area, p.panel.scale());
            let at = pointer();
            (left..right).contains(&at.x) && (top..bottom).contains(&at.y)
        })
    }

    /// The pointer left the bar, and what it opened.
    fn leave(&mut self) {
        self.preview = None;
        self.dirty = true;
        for i in 0..self.bars.len() {
            if self.idle(i) {
                self.bars[i].out.target = 1.0;
            }
        }
    }

    // ---- What opens from the bar ----

    fn close_all(&mut self) {
        self.preview = None;
        self.quick = None;
        self.center = None;
        self.menu = None;
        self.tray_panel = None;
        self.hover_at = None;
    }

    /// What opened from this bar is still there: it stays too.
    fn busy(&self, i: usize) -> bool {
        self.preview.as_ref().is_some_and(|p| p.bar == i)
            || self.quick.as_ref().is_some_and(|q| q.bar == i)
            || self.center.as_ref().is_some_and(|c| c.bar == i)
            || self.menu.as_ref().is_some_and(|m| m.bar == i)
            || self.tray_panel.as_ref().is_some_and(|t| t.bar == i)
    }

    /// A bar on the screen that nothing keeps there, when it has to hide.
    fn idle(&self, i: usize) -> bool {
        let bar = &self.bars[i];
        self.settings.hide && bar.out.target == 0.0 && bar.over.is_none() && !self.busy(i)
    }

    /// `None`: from the keyboard, on the screen where the pointer is.
    fn toggle_menu(&mut self, bar: Option<usize>) {
        if self.menu.is_some() {
            self.close_all();
            return;
        }
        self.close_all();
        let p = pointer();
        let here = |b: &Bar| {
            let [left, top, right, bottom] = b.screen;
            (left..right).contains(&p.x) && (top..bottom).contains(&p.y)
        };
        let i = bar.or(self.bars.iter().position(here)).unwrap_or(0);
        let Some(b) = self.bars.get_mut(i) else {
            return;
        };
        b.out.target = 0.0;
        let side = self.settings.side();
        // Over the middle of the bar, which is about as wide.
        let from = (side, b.screen, b.scale, b.middle(side, b.layout.back));
        quick::read_accent();
        let tell = self.tell.clone();
        let menu = Start::open(i, from, self.fr, self.keep, move |n| {
            tell.send(Note::Menu(n));
        });
        match menu {
            Ok(menu) => {
                shell::take_foreground(menu.panel.window);
                self.menu = Some(menu);
            }
            Err(e) => crate::log(&format!("taskbar, menu: {e}")),
        }
    }

    fn toggle_quick(&mut self, i: usize, place: Rect) {
        if self.quick.is_some() {
            self.close_all();
            return;
        }
        self.close_all();
        let (side, tell) = (self.settings.side(), self.tell.clone());
        let b = &self.bars[i];
        let from = (side, b.screen, b.scale, b.middle(side, place));
        quick::read_accent();
        let level = self.level();
        let quick = Quick::open(i, from, self.fr, move || tell.send(Note::Levels));
        match quick.and_then(|mut q| q.show(&level).map(|()| q)) {
            Ok(quick) => {
                shell::take_foreground(quick.panel.window);
                self.quick = Some(quick);
            }
            Err(e) => crate::log(&format!("taskbar, settings: {e}")),
        }
    }

    /// The notifications and the calendar.
    fn toggle_center(&mut self, i: usize, place: Rect) {
        let open = self.center.is_some();
        self.close_all();
        if open {
            return;
        }
        let (side, tell) = (self.settings.side(), self.tell.clone());
        let b = &self.bars[i];
        let from = (side, b.screen, b.scale, b.middle(side, place));
        quick::read_accent();
        match Center::open(i, from, self.fr, move || tell.send(Note::Center)) {
            Ok(center) => {
                self.center = Some(center);
                self.show_center();
                if let Some(center) = &self.center {
                    shell::take_foreground(center.panel.window);
                }
            }
            Err(e) => crate::log(&format!("taskbar, notifications: {e}")),
        }
    }

    fn show_center(&mut self) {
        let Some(center) = &mut self.center else {
            return;
        };
        if let Err(e) = center.show(&self.icons) {
            crate::log(&format!("taskbar, notifications: {e}"));
        }
        let mut wanted = Vec::new();
        for id in center.apps() {
            let name = Target::app(id).and_then(|a| launcher::shell_name(&a));
            if let (Some(name), Entry::Vacant(place)) = (name, self.icons.entry(center::key(id))) {
                wanted.push((place.key().clone(), vec![name]));
                place.insert(None);
            }
        }
        self.read_icons(wanted);
    }

    /// The notification icons. When we could not take them, the taskbar of Windows has them.
    fn toggle_tray(&mut self, i: usize, place: Rect) {
        let host = self.tray_host.as_ref().filter(|h| h.works());
        let Some(shared) = host.map(|h| Arc::clone(&h.shared)) else {
            return self.toggle_peek();
        };
        let open = self.tray_panel.is_some();
        self.close_all();
        if open {
            return;
        }
        let side = self.settings.side();
        let b = &self.bars[i];
        let from = (side, b.screen, b.scale, b.middle(side, place));
        quick::read_accent();
        match Icons::open(i, from, self.fr, shared) {
            Ok(icons) => {
                shell::take_foreground(icons.panel.window);
                self.tray_panel = Some(icons);
            }
            Err(e) => crate::log(&format!("taskbar, notification icons: {e}")),
        }
    }

    /// Shows the taskbar of Windows in the place of the main bar, until another window is chosen.
    fn toggle_peek(&mut self) {
        if self.peek {
            self.peek = false;
            self.hide_tray();
            self.dirty = true;
            return;
        }
        self.close_all();
        self.peek = true;
        self.draw();
        guard::show(true);
        if let Some(tray) = guard::trays().first() {
            // It comes out by itself when it is the active window, although it hides itself.
            shell::take_foreground(*tray);
        }
    }

    fn end_peek(&mut self) {
        if !self.peek {
            return;
        }
        let front = unsafe { GetForegroundWindow() };
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(front, Some(&mut process)) };
        // The hidden icons and the calendar are windows of Explorer too, unlike the desktop and
        // folders for what the user does next.
        let elsewhere = ["Progman", "WorkerW", "CabinetWClass"];
        if process != self.tray.0 || elsewhere.contains(&shell::class(front).as_str()) {
            self.toggle_peek();
        }
    }

    fn choose_language(&mut self, i: usize) {
        let (all, now) = shell::keyboards();
        let items: Vec<Item> = all
            .iter()
            .enumerate()
            .map(|(i, k)| {
                let name = shell::language(*k, LOCALE_SLOCALIZEDDISPLAYNAME);
                Item::act(i + 1, name).on(*k == now)
            })
            .collect();
        let choice = self.popup(i, &items);
        // The menu took the foreground and gave it back: the language is for that window.
        if let Some(keyboard) = choice.checked_sub(1).and_then(|c| all.get(c)) {
            shell::set_language(*keyboard);
            self.look_at = Some(Instant::now() + HOVER);
        }
    }

    /// The apps that have no room on the bar.
    fn choose_more(&mut self, i: usize) {
        let shown = self.bars[i].layout.shown;
        let hidden: Vec<String> = self.apps.iter().skip(shown).map(|a| self.name(a)).collect();
        let items = hidden.into_iter().enumerate();
        let items: Vec<Item> = items.map(|(i, n)| Item::act(i + 1, n)).collect();
        if let Some(n) = self.popup(i, &items).checked_sub(1) {
            self.press_app(i, shown + n, true);
        }
    }

    fn name(&self, app: &App) -> String {
        let pin = app.pin.and_then(|i| self.settings.pins.get(i));
        let title = || app.windows.first().map(|w| w.title.clone());
        pin.map(|p| p.name.clone())
            .or_else(title)
            .unwrap_or_default()
    }

    fn popup(&mut self, i: usize, items: &[Item]) -> usize {
        self.preview = None;
        self.hover_at = None;
        self.bars[i].out.target = 0.0;
        let bar = &self.bars[i];
        let mut r = RECT::default();
        let place = unsafe { GetWindowRect(bar.panel.window, &mut r) };
        // The window is larger than what is seen of it.
        let pixel = |v: f32| (v * bar.scale) as i32;
        let (back, (x, y)) = (bar.layout.back, (r.left, r.top));
        let seen = RECT {
            left: x + pixel(back.x),
            top: y + pixel(back.y),
            right: x + pixel(back.x + back.w),
            bottom: y + pixel(back.y + back.h),
        };
        let choice = menu::popup(bar.panel.window, items, place.is_ok().then_some(seen));
        self.leave_at = Some(Instant::now() + LEAVE);
        choice
    }

    // ---- Pins ----

    /// Reads what the shell knows of it on another thread, then comes back as a note.
    fn pin(&self, target: Target, name: String, at: usize) {
        let tell = self.tell.clone();
        launcher::on_shell_thread(move || {
            tell.send(Note::Pinned(shell::pin(target, &name), at));
        });
    }

    fn add_pin(&mut self, pin: Pin, at: usize) {
        let pins = &mut self.settings.pins;
        if pins.len() >= MAX_PINS || pins.iter().any(|p| p.app.key() == pin.app.key()) {
            return;
        }
        // An open app may have been without its best icon.
        self.icons.remove(&pin.app.key());
        pins.insert(at.min(pins.len()), pin);
        self.save();
        self.group();
        self.dirty = true;
    }

    /// The parts take these names, with what is on the screen as it is: they go to their new
    /// places from there.
    fn rename(&mut self, press: Option<&Press>, name: impl Fn(Part) -> Option<Part>) {
        let edge = self.settings.edge;
        for (i, bar) in self.bars.iter_mut().enumerate() {
            let mut now = bar.drawn(edge);
            let held = press.filter(|p| p.bar == i).and_then(|p| bar.held(edge, p));
            if let Some((part, r)) = held
                && let Some(place) = now.parts.iter_mut().find(|p| p.0 == part)
            {
                place.1 = r;
            }
            now.rename(&name);
            bar.old = now.clone();
            bar.layout = now;
        }
        self.dirty = true;
    }

    fn move_widget(&mut self, press: Option<&Press>, n: usize, to: usize, left: usize) {
        self.editor = None;
        self.rename(press, |part| match part {
            Part::Widget(i) => Some(Part::Widget(start::arranged(i, n, to))),
            part => Some(part),
        });
        apps::shift(&mut self.widgets, n, to);
        apps::shift(&mut self.settings.widgets, n, to);
        self.settings.left = left;
        self.save();
    }

    fn drop_app(&mut self, press: &Press, from: usize, to: usize) {
        let before: Vec<String> = self.apps.iter().map(|a| a.key.clone()).collect();
        self.reorder(from, to);
        // An app that was just pinned may have another key.
        let after: Vec<Option<usize>> = (before.iter().enumerate())
            .map(|(i, key)| {
                let place = self.apps.iter().position(|a| a.key == *key);
                place.or((i == from).then_some(to))
            })
            .collect();
        self.rename(Some(press), |part| match part {
            Part::App(i) => after.get(i).copied().flatten().map(Part::App),
            part => Some(part),
        });
    }

    fn reorder(&mut self, from: usize, to: usize) {
        let pins = self.settings.pins.len();
        match apps::moved(pins, self.apps.len(), from, to) {
            Moved::Nothing => {}
            Moved::Pin(from, to) => apps::shift(&mut self.settings.pins, from, to),
            Moved::Order(from, to) => apps::shift(&mut self.order, from, to),
            Moved::NewPin(at) => {
                let window = self.apps[from].windows.first().cloned();
                if let Some(pin) = window.and_then(|w| shell::pin_of(&w)) {
                    self.add_pin(pin, at);
                }
                return;
            }
        }
        self.save();
        self.group();
    }

    /// Files dropped on the bar: apps and shortcuts are pinned.
    fn dropped(&mut self, window: HWND, paths: Vec<PathBuf>) {
        let Some(bar) = self.bars.iter().find(|b| b.panel.window == window) else {
            return;
        };
        let mut p = pointer();
        let _ = unsafe { ScreenToClient(window, &mut p) };
        let (x, y) = (p.x as f32 / bar.scale, p.y as f32 / bar.scale);
        let at = bar.layout.slot(self.settings.edge, x, y);
        for path in paths {
            if let Some(target) = Target::path(path, false) {
                let name = launcher::Slot::new(target.clone(), None).name;
                self.pin(target, name, at);
            }
        }
    }

    fn context(&mut self, i: usize, x: f32, y: f32) {
        self.press = None;
        match self.bars[i].layout.at(x, y).map(|p| p.0) {
            Some(Part::App(n)) if n < self.apps.len() => self.app_menu(i, n),
            Some(Part::Widget(n)) => self.widget_menu(i, n),
            Some(Part::Tray) => self.toggle_peek(),
            _ => self.bar_menu(i),
        }
    }

    fn app_menu(&mut self, i: usize, n: usize) {
        const NEW: usize = 1;
        const ADMIN: usize = 2;
        const PIN: usize = 3;
        const CLOSE: usize = 4;
        const WINDOW: usize = 100;
        let fr = self.fr;
        let Some(n) = self.look_again(n) else { return };
        let app = self.apps[n].clone();
        let pinned = app.pin.and_then(|i| self.settings.pins.get(i)).cloned();
        let pin = pinned.or_else(|| shell::pin_of(app.windows.first()?));
        let mut items = Vec::new();
        for (k, window) in app.windows.iter().enumerate() {
            let active = window.handle == self.active;
            let line = Item::act(WINDOW + k, window.title.clone());
            items.push(line.icon(icons::APP_WINDOW).on(active));
        }
        if !items.is_empty() {
            items.push(Item::line());
        }
        let mut act = |id, icon, french: &str, english: &str| {
            items.push(Item::act(id, t(fr, french, english)).icon(icon));
        };
        if pin.is_some() {
            if app.windows.is_empty() {
                act(NEW, icons::EXTERNAL_LINK, "Ouvrir", "Open");
            } else {
                act(NEW, icons::PLUS, "Nouvelle fenêtre", "New window");
            }
            act(
                ADMIN,
                icons::SHIELD_CHECK,
                "Exécuter en administrateur",
                "Run as administrator",
            );
            if app.pin.is_some() {
                act(
                    PIN,
                    icons::PIN_OFF,
                    "Détacher de la barre",
                    "Unpin from the bar",
                );
            } else {
                act(PIN, icons::PIN, "Épingler à la barre", "Pin to the bar");
            }
        }
        match app.windows.len() {
            0 => {}
            1 => act(CLOSE, icons::X, "Fermer la fenêtre", "Close the window"),
            _ => act(
                CLOSE,
                icons::X,
                "Fermer toutes les fenêtres",
                "Close all windows",
            ),
        }
        let choice = self.popup(i, &items);
        match (choice, pin) {
            (NEW, Some(pin)) => shell::open(&pin, false),
            (ADMIN, Some(pin)) => shell::open(&pin, true),
            (PIN, Some(pin)) => match app.pin {
                Some(at) => {
                    self.settings.pins.remove(at);
                    self.save();
                    self.group();
                }
                None => self.add_pin(pin, usize::MAX),
            },
            (CLOSE, _) => app.windows.iter().for_each(|w| shell::close(w.handle)),
            (WINDOW.., _) => {
                if let Some(window) = app.windows.get(choice - WINDOW) {
                    shell::activate(window.handle);
                }
            }
            _ => {}
        }
        self.dirty = true;
    }

    fn bar_menu(&mut self, i: usize) {
        const EDGE: usize = 1;
        const MINIMAL: usize = 10;
        const HIDE: usize = 11;
        const STILL: usize = 12;
        const WIN: usize = 13;
        const STYLE: usize = 20;
        const TASKS: usize = 14;
        const PAGE: usize = 15;
        const OFF: usize = 16;
        const NOTICES: usize = 17;
        const ADD: usize = 100;
        let fr = self.fr;
        let s = &self.settings;
        let act = |id, icon, french: &str, english: &str, on| {
            Item::act(id, t(fr, french, english)).icon(icon).on(on)
        };
        let edges = [
            (icons::PANEL_BOTTOM, "En bas", "Bottom"),
            (icons::ARROW_LEFT, "À gauche", "Left"),
            (icons::ARROW_RIGHT, "À droite", "Right"),
        ];
        let edges = Edge::ALL.iter().zip(edges).enumerate();
        let edges = edges.map(|(k, (e, n))| act(EDGE + k, n.0, n.1, n.2, s.edge == e.0));
        let styles = [
            (icons::PANEL_BOTTOM, "Encoche", "Notch"),
            (icons::MINUS, "Îlot", "Island"),
        ];
        let styles = Style::ALL.iter().zip(styles).enumerate();
        let styles = styles.map(|(k, (e, n))| act(STYLE + k, n.0, n.1, n.2, s.style == e.0));
        let win = (
            "Touche Windows : ouvrir ce menu Démarrer",
            "Windows key: open this Start menu",
        );
        let hide = ("Masquer automatiquement", "Hide automatically");
        let mut items = vec![
            Item::sub(t(fr, "Style", "Style"), styles.collect()).icon(icons::PALETTE),
            Item::sub(t(fr, "Position", "Position"), edges.collect()).icon(icons::MOVE),
            act(
                MINIMAL,
                icons::MINIMIZE,
                "Barre minimale",
                "Minimal bar",
                s.minimal,
            ),
            act(HIDE, icons::EYE_OFF, hide.0, hide.1, s.hide),
            act(
                STILL,
                icons::DROPLETS,
                "Effet liquide",
                "Liquid effect",
                !s.still,
            ),
            act(WIN, icons::KEYBOARD, win.0, win.1, s.win_key),
        ];
        if self.widgets.len() < MAX_WIDGETS && !s.minimal {
            let kinds = widgets::families(fr, ADD, compact::picture);
            let add = t(fr, "Ajouter un widget", "Add a widget");
            items.push(Item::sub(add, kinds).icon(icons::PLUS));
        }
        let own = |id, icon, french, english| act(id, icon, french, english, false);
        let notices = ("Notifications de Windows", "Windows notifications");
        let off = (
            "Remettre la barre de Windows",
            "Bring the Windows taskbar back",
        );
        items.extend([
            Item::line(),
            own(
                TASKS,
                icons::ACTIVITY,
                "Gestionnaire des tâches",
                "Task Manager",
            ),
            own(
                PAGE,
                icons::SETTINGS,
                "Paramètres de Windows",
                "Windows settings",
            ),
            own(NOTICES, icons::BELL, notices.0, notices.1),
            Item::line(),
            own(OFF, icons::UNDO_2, off.0, off.1),
        ]);
        let choice = self.popup(i, &items);
        let s = &mut self.settings;
        match choice {
            EDGE..MINIMAL => {
                if let Some(edge) = Edge::ALL.get(choice - EDGE) {
                    s.edge = edge.0;
                }
            }
            MINIMAL => s.minimal = !s.minimal,
            HIDE => s.hide = !s.hide,
            STILL => s.still = !s.still,
            WIN => {
                s.win_key = !s.win_key;
                if let Some(keyboard) = &self.keyboard {
                    keyboard.menu.store(s.win_key, Ordering::Relaxed);
                }
                if s.no_start {
                    let ours = s.win_key;
                    std::thread::spawn(move || {
                        if ours {
                            crate::windows_start::START.turn_off();
                        } else {
                            crate::windows_start::START.bring_back();
                        }
                    });
                }
            }
            TASKS => return shell::open_page("taskmgr.exe"),
            PAGE => return shell::open_page("ms-settings:"),
            NOTICES => return shell::open_page("ms-actioncenter:"),
            // The loop sees it, and ends.
            OFF => s.on = false,
            STYLE..ADD => {
                if let Some(style) = Style::ALL.get(choice - STYLE) {
                    s.style = style.0;
                }
            }
            ADD.. => {
                if let Some(info) = KINDS.get(choice - ADD) {
                    let saved = Saved {
                        kind: info.kind,
                        size: Size::Medium,
                        x: 0.0,
                        y: 0.0,
                        locked: false,
                        text: String::new(),
                        place: None,
                        chrome: false,
                        tint: Default::default(),
                    };
                    s.widgets.push(saved.clone());
                    self.widgets.push(tile(saved));
                }
            }
            _ => return,
        }
        self.save();
        if self.settings.on
            && let Err(e) = self.build()
        {
            crate::log(&format!("taskbar: {e}"));
        }
    }

    // ---- Widgets ----

    fn press_widget(&mut self, bar: usize, n: usize, place: Rect) {
        let Some(tile) = self.widgets.get_mut(n) else {
            return;
        };
        match tile.widget.saved.kind {
            Kind::Timer | Kind::Stopwatch | Kind::Volume => {
                // Its place in its own units, which these do not look at.
                let _ = tile.widget.click(&self.env, 0.0, 0.0);
                tile.next = Instant::now();
            }
            Kind::Agenda | Kind::Month => self.toggle_center(bar, place),
            Kind::Bin => shell::open_page("shell:RecycleBinFolder"),
            kind if kind == Kind::Tasks || !kind.info().ask(self.fr).is_empty() => {
                self.edit_widget(bar, n, place);
            }
            _ => {}
        }
    }

    fn edit_widget(&mut self, bar: usize, n: usize, place: Rect) {
        const SIZE: (f32, f32) = (280.0, 28.0);
        let widget = &mut self.widgets[n].widget;
        let asked = match widget.saved.kind {
            // Under the last one: a new one.
            Kind::Tasks => widget.click(&self.env, 0.0, f32::MAX),
            _ => widget.edit(),
        };
        let (field, text) = match asked {
            Click::Edit { field, text, .. } => (field, text),
            Click::File | Click::Folder => {
                let path = if matches!(asked, Click::File) {
                    widgets::choose_file()
                } else {
                    widgets::choose_folder()
                };
                // Closing the dialog is not a problem. The tile may be gone meanwhile.
                if let Ok(path) = path
                    && let Some(tile) = self.widgets.get_mut(n)
                {
                    tile.widget.typed(Field::All, path);
                    tile.next = Instant::now();
                }
                return;
            }
            _ => return,
        };
        let b = &self.bars[bar];
        let side = self.settings.side();
        let at = b.middle(side, place);
        let (x, y) = layout::flyout(side, b.screen, b.scale, at, SIZE.0, SIZE.1);
        let r = Rect {
            x: x as f32,
            y: y as f32,
            w: SIZE.0 * b.scale,
            h: SIZE.1 * b.scale,
        };
        match Editor::open(r, b.scale, &text, false) {
            Ok(editor) => self.editor = Some((editor, n, field)),
            Err(e) => crate::log(&format!("taskbar, editor: {e}")),
        }
    }

    fn end_edit(&mut self) {
        let Some(keep) = self.editor.as_ref().and_then(|e| e.0.ended()) else {
            return;
        };
        if let Some((editor, n, field)) = self.editor.take()
            && keep
            && let Some(tile) = self.widgets.get_mut(n)
        {
            tile.widget.typed(field, editor.text());
            tile.next = Instant::now();
        }
    }

    fn widget_menu(&mut self, i: usize, n: usize) {
        const EDIT: usize = 1;
        const RESET: usize = 2;
        const REMOVE: usize = 3;
        const DONE: usize = 4;
        const SIZE: usize = 5;
        const SIDE: usize = 9;
        const LOOK: usize = 10;
        let Some(tile) = self.widgets.get(n) else {
            return;
        };
        let (fr, kind) = (self.fr, tile.widget.saved.kind);
        let mut items = Vec::new();
        if !kind.info().ask(fr).is_empty() {
            items.push(Item::act(EDIT, t(fr, "Modifier…", "Edit…")).icon(icons::PENCIL));
        }
        let tasks = match kind {
            Kind::Tasks => typed::tasks(&tile.widget.saved.text),
            _ => Vec::new(),
        };
        let first = tasks.iter().position(|t| !t.0);
        if kind == Kind::Tasks {
            let text = t(fr, "Nouvelle tâche…", "New task…");
            items.push(Item::act(EDIT, text).icon(icons::PLUS));
        }
        if let Some(first) = first {
            let task = crate::logic::one_line(&tasks[first].1);
            let text = format!("{} {task}", t(fr, "Fait :", "Done:"));
            items.push(Item::act(DONE, text).icon(icons::CHECK));
        }
        if matches!(kind, Kind::Timer | Kind::Stopwatch) {
            let text = t(fr, "Remettre à zéro", "Reset");
            items.push(Item::act(RESET, text).icon(icons::ROTATE_CW));
        }
        if matches!(kind, Kind::ClaudePlan | Kind::CodexPlan) {
            let now = plans::look(&tile.widget.saved.text);
            let looks = plans::LOOKS.iter().enumerate();
            items.extend(looks.map(|(k, l)| Item::act(LOOK + k, t(fr, l.2, l.3)).on(k == now)));
            items.push(Item::line());
        }
        let now = self.settings.widgets[n].size;
        let names = [("Petit", "Small"), ("Moyen", "Medium"), ("Grand", "Large")];
        let sizes = Size::ALL.iter().zip(names).enumerate();
        let sizes = sizes
            .map(|(k, (size, name))| Item::act(SIZE + k, t(fr, name.0, name.1)).on(*size == now));
        items.push(Item::sub(t(fr, "Taille", "Size"), sizes.collect()).icon(icons::MAXIMIZE));
        let left = self.settings.left;
        let (icon, text) = if n < left {
            let text = t(fr, "Mettre après les apps", "Move after the apps");
            (icons::ARROW_RIGHT, text)
        } else {
            let text = t(fr, "Mettre avant les apps", "Move before the apps");
            (icons::ARROW_LEFT, text)
        };
        items.push(Item::act(SIDE, text).icon(icon));
        let text = t(fr, "Retirer ce widget", "Remove this widget");
        items.push(Item::act(REMOVE, text).icon(icons::TRASH_2));
        match self.popup(i, &items) {
            EDIT => {
                if let Some(place) = self.bars[i].layout.place(Part::Widget(n)) {
                    self.edit_widget(i, n, place);
                }
            }
            RESET => {
                self.widgets[n].widget.reset_timer();
                self.widgets[n].next = Instant::now();
            }
            DONE => {
                let mut tasks = tasks;
                if let (Some(first), Some(tile)) = (first, self.widgets.get_mut(n)) {
                    tasks[first].0 = true;
                    tile.widget.typed(Field::All, typed::write_tasks(&tasks));
                    tile.next = Instant::now();
                }
            }
            SIDE if n < left => self.move_widget(None, n, left - 1, left - 1),
            SIDE => self.move_widget(None, n, left, left + 1),
            id @ SIZE..SIDE => {
                if let (Some(size), Some(saved)) =
                    (Size::ALL.get(id - SIZE), self.settings.widgets.get_mut(n))
                {
                    saved.size = *size;
                    self.widgets[n].next = Instant::now();
                    self.save();
                    self.dirty = true;
                }
            }
            id @ LOOK.. => {
                if let (Some(look), Some(tile)) =
                    (plans::LOOKS.get(id - LOOK), self.widgets.get_mut(n))
                {
                    tile.widget.typed(Field::All, look.0.into());
                    tile.next = Instant::now();
                }
            }
            REMOVE => {
                self.editor = None;
                self.widgets.remove(n);
                self.settings.widgets.remove(n);
                self.settings.left -= (n < left) as usize;
                self.save();
                self.dirty = true;
            }
            _ => {}
        }
    }

    // ---- Drawing ----

    fn animate(&mut self) {
        let springs = |b: &Bar| {
            [&b.out, &b.grow, &b.unfold, &b.drop]
                .iter()
                .any(|s| s.moving())
        };
        let bars = self.bars.iter().any(springs);
        let menu = self.menu.as_ref().is_some_and(Start::moving);
        if !bars && !menu {
            self.frame = None;
            return;
        }
        // One picture for each one of the screen: a timer would be late or early on it.
        if unsafe { DwmFlush() }.is_err() {
            std::thread::sleep(FRAME);
        }
        let now = Instant::now();
        let step = self.frame.map_or(FRAME, |last| now - last).as_secs_f32();
        self.frame = Some(now);
        let calm = shell::calm();
        if let Some(menu) = self.menu.as_mut().filter(|_| menu) {
            menu.step(step, calm);
        }
        if !bars {
            return;
        }
        for bar in &mut self.bars {
            for spring in [&mut bar.out, &mut bar.unfold, &mut bar.drop] {
                if calm {
                    spring.snap();
                } else {
                    spring.step(step);
                }
            }
            if calm {
                bar.grow.snap();
            } else {
                bar.grow.wobble(step);
            }
        }
        self.dirty = true;
    }

    fn draw(&mut self) {
        self.dirty = false;
        for i in 0..self.bars.len() {
            if self.bars[i].full || self.peek && i == 0 {
                self.bars[i].panel.hide();
            } else if let Err(e) = self.draw_bar(i) {
                crate::log(&format!("taskbar not drawn: {e}"));
                // The graphics card was reset, for one: all is made again after a moment.
                self.tray = (0, 0);
                self.look_at = Some(Instant::now() + Duration::from_secs(1));
                return;
            }
        }
        if self.settings.shrink {
            let still = self.settings.still || shell::calm();
            shrink::set(if still { Vec::new() } else { self.places() });
        }
    }

    /// Where Windows sends each window that is minimized.
    fn places(&self) -> Vec<shrink::Place> {
        let flat = self.settings.edge == Edge::Bottom;
        let mut all = Vec::new();
        for bar in &self.bars {
            let mut corner = RECT::default();
            if unsafe { GetWindowRect(bar.panel.window, &mut corner) }.is_err() {
                continue;
            }
            for (n, app) in self.apps.iter().enumerate() {
                let place = bar.layout.place(Part::App(n));
                let Some(r) = place.or_else(|| bar.layout.place(Part::More)) else {
                    continue;
                };
                let half = layout::icon(if flat { r.w } else { r.h }) / 2.0;
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                let px = |from: i32, at: f32| from + (at * bar.scale).round() as i32;
                let icon = [
                    px(corner.left, x - half),
                    px(corner.top, y - half),
                    px(corner.left, x + half),
                    px(corner.top, y + half),
                ];
                all.extend(app.windows.iter().map(|w| shrink::Place {
                    screen: bar.screen,
                    window: w.handle,
                    icon,
                }));
            }
        }
        all
    }

    fn draw_bar(&mut self, i: usize) -> Result<()> {
        let side = self.settings.side();
        let edge = side.edge;
        let still = self.settings.still || shell::calm();
        let level = self.level();
        let saved = self.settings.widgets.iter();
        let mut wanted: Vec<_> = saved
            .map(|w| (w.size, compact::long(w.kind, edge == Edge::Bottom)))
            .collect();
        // What is dragged already has its new place, and the others make room for it.
        let press = self.press.as_ref().filter(|p| p.bar == i);
        let drag = press.and_then(|p| Some((p.part, p.to?)));
        if let Some((Part::Widget(n), (to, _))) = drag {
            apps::shift(&mut wanted, n, to);
        }
        let want = Want {
            apps: self.apps.len(),
            music: self.track.is_some(),
            widgets: wanted,
            left: drag.map_or(self.settings.left, |d| d.1.1),
            language: self.language.is_some(),
            tray: i == 0,
            battery: level.battery.is_some(),
            minimal: self.settings.minimal,
        };
        let apps = self.apps.iter();
        let work: Vec<Option<Progress>> = apps.map(|a| progress::of(a, &self.downloads)).collect();
        let bar = &mut self.bars[i];
        let long = match edge {
            Edge::Bottom => bar.screen[2] - bar.screen[0],
            _ => bar.screen[3] - bar.screen[1],
        };
        let mut layout = layout::bar(side, long as f32 / bar.scale, want);
        if let Some((held, (to, _))) = drag {
            layout.rename(|part| {
                Some(match (part, held) {
                    (Part::App(k), Part::App(n)) => Part::App(start::occupant(k, n, to)),
                    (Part::Widget(k), Part::Widget(n)) => Part::Widget(start::occupant(k, n, to)),
                    _ => part,
                })
            });
        }
        if layout != bar.layout {
            // The first time, there is nothing to come from.
            let first = !unsafe { IsWindowVisible(bar.panel.window) }.as_bool();
            bar.old = bar.drawn(edge);
            bar.layout = layout;
            bar.unfold = Spring::default();
            bar.unfold.target = 1.0;
            if first {
                bar.unfold.snap();
            } else {
                self.frame.get_or_insert_with(Instant::now);
            }
        }
        for app in &self.apps {
            if let Some(Some(png)) = self.icons.get(&app.key)
                && !bar.pictures.contains_key(&app.key)
            {
                match bar.panel.load(png) {
                    Ok(picture) => _ = bar.pictures.insert(app.key.clone(), picture),
                    Err(e) => crate::log(&format!("taskbar, icon: {e}")),
                }
            }
        }
        let track = self.track.as_ref();
        if bar.cover.as_ref().map(|c| c.0) != track.map(|t| t.cover_id) {
            bar.cover = track.map(|t| (t.cover_id, bar.panel.load(&t.cover).ok()));
        }
        let cover = bar.cover.as_ref().and_then(|c| c.1.as_ref());
        let held = press.and_then(|p| bar.held(edge, p));
        let (dx, dy) = layout::slide(side, bar.out.pos);
        let over = bar.over.and_then(|(x, y)| bar.layout.at(x, y)).map(|p| p.0);
        let much = if still { 0.0 } else { bar.grow.pos.max(0.0) };
        let drawn = bar.drawn(edge);
        // The bar comes out of the edge as a drop does, and swells under the pointer.
        let out = bar.out.pos.clamp(0.0, 1.0);
        let rise = if still { 0.0 } else { 4.0 * out * (1.0 - out) };
        let bump = (bar.drop.pos, BUMP * (much + rise).min(1.4));
        // An icon stretches the way the pointer goes.
        let stretch = (bar.drop.speed().abs() / 12000.0 * much).min(0.08);
        let peak = bar.drop.pos;
        let hides = self.settings.hide;
        let (layout, rest, pictures, moving) =
            (&drawn, &bar.layout, &bar.pictures, bar.unfold.moving());
        let flat = edge == Edge::Bottom;
        let desk = (&self.apps, &self.attention, &self.badges, self.active);
        let (widgets, clock, language) = (&self.widgets, &self.clock, &self.language);
        let network = self.network;
        let tray = self.tray_panel.is_some();
        let center = self.center.is_some();
        let open = (self.menu.is_some(), self.quick.is_some());
        bar.panel.draw(|c| {
            // In units of `Canvas` too.
            let away = Matrix3x2::translation(dx, dy);
            unsafe { c.target.SetTransform(&away) };
            if let Err(e) = fill_shape(c, side, layout.back, bump) {
                crate::log(&format!("taskbar, shape: {e}"));
                c.fill(layout.back, 17.0, quick::BACK);
            }
            // What is held is above the others.
            let others = layout.parts.iter().copied();
            let others = others.filter(|p| held.is_none_or(|h| h.0 != p.0));
            for (part, r) in others.chain(held) {
                let lit = over == Some(part)
                    || part == Part::Start && open.0
                    || part == Part::Quick && open.1
                    || matches!(part, Part::Clock | Part::Bell) && center
                    || part == Part::Tray && tray;
                let app = matches!(part, Part::App(_));
                if moving && !app {
                    let clip = D2D_RECT_F {
                        left: r.x,
                        top: r.y,
                        right: r.x + r.w,
                        bottom: r.y + r.h,
                    };
                    let mode = D2D1_ANTIALIAS_MODE_PER_PRIMITIVE;
                    unsafe { c.target.PushAxisAlignedClip(&clip, mode) };
                }
                if lit
                    && !matches!(
                        part,
                        Part::App(_)
                            | Part::Line(_)
                            | Part::Music
                            | Part::Widget(_)
                            | Part::Desktop
                    )
                {
                    c.fill(inset(r, 7.0), 12.0, FAINT);
                }
                match part {
                    Part::Start => squares(c, r),
                    Part::App(n) => {
                        let app = &desk.0[n];
                        let badge = app_badge(app, desk.2);
                        let state = Look {
                            open: app.windows.len(),
                            active: app.windows.iter().any(|w| w.handle == desk.3),
                            asks: app.windows.iter().any(|w| desk.1.contains(&w.handle)),
                            over: lit && still,
                            badge,
                            work: work[n],
                        };
                        let (at, cell) = if flat { (r.x, r.w) } else { (r.y, r.h) };
                        let near = layout::grow(at + cell / 2.0 - peak) - 1.0;
                        let icon = layout::icon(cell) * (1.0 + near * much);
                        let picture = pictures.get(&app.key);
                        draw_app(c, r, edge, (icon, stretch), picture, &state);
                    }
                    Part::More => {
                        let left = desk.0.len() - layout.shown;
                        c.text(&format!("+{left}"), r, &centered(13.0, SOFT));
                    }
                    Part::Line(_) => separator(c, r, flat, 0.5),
                    Part::Desktop => {
                        // Nearer to the bell than to the end, as the round corner is there.
                        separator(c, r, flat, 0.2);
                        if lit {
                            let end = if flat {
                                Rect {
                                    x: r.x + 8.0,
                                    y: r.y + 18.0,
                                    w: 8.0,
                                    h: r.h - 36.0,
                                }
                            } else {
                                Rect {
                                    x: r.x + 18.0,
                                    y: r.y + 8.0,
                                    w: r.w - 36.0,
                                    h: 8.0,
                                }
                            };
                            c.fill(end, 4.0, SOFT);
                        }
                    }
                    Part::Music => {
                        if let Some(track) = track {
                            draw_music(c, r, track, cover, lit, flat);
                        }
                    }
                    Part::Widget(n) => {
                        let widget = &widgets[n].widget;
                        let size = layout.sizes[n];
                        if held.is_some_and(|h| h.0 == part) {
                            c.fill(inset(r, 5.0), 12.0, quick::BACK);
                        }
                        compact::draw(c, r, flat, widget.saved.kind, size, &widget.view, lit);
                    }
                    Part::Language => {
                        if let Some((code, country)) = language {
                            two_lines(c, r, code, country, flat);
                        }
                    }
                    Part::Tray => {
                        let up = match edge {
                            Edge::Bottom => icons::CHEVRON_UP,
                            Edge::Left => icons::CHEVRON_RIGHT,
                            Edge::Right => icons::CHEVRON_LEFT,
                        };
                        icon(c, up, r, 16.0, if lit { TEXT } else { SOFT });
                    }
                    Part::Quick => draw_levels(c, r, &level, network, flat),
                    Part::Clock => {
                        // Without the year, which a narrow bar has no room for.
                        let date = if flat { &clock.1 } else { short(&clock.1) };
                        two_lines(c, r, &clock.0, date, flat);
                    }
                    Part::Bell => {
                        icon(c, icons::BELL, r, 17.0, TEXT);
                        if desk.2.iter().any(|b| b.1 > 0) {
                            let (x, y) = (r.x + r.w / 2.0 + 6.0, r.y + r.h / 2.0 - 7.0);
                            c.circle((x, y), 5.5, quick::BACK);
                            c.circle((x, y), 3.5, accent());
                        }
                    }
                }
                if moving && !app {
                    unsafe { c.target.PopAxisAlignedClip() };
                }
            }
            unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
            if hides {
                // Nothing to see, but the pointer goes through a pixel that is wholly clear.
                let strip = layout::strip(side, rest.back);
                c.fill(strip, 0.0, color(0x000000, 1.5 / 255.0));
            }
        })
    }
}

/// The bar, with a thin line where it does not touch the edge of the screen.
fn fill_shape(c: &Canvas, side: Side, back: Rect, bump: layout::Bump) -> Result<()> {
    let point = |p: (f32, f32)| Vector2 { x: p.0, y: p.1 };
    let (start, curves) = layout::outline(side, back, bump);
    let segment = |[a, b, end]: [(f32, f32); 3]| D2D1_BEZIER_SEGMENT {
        point1: point(a),
        point2: point(b),
        point3: point(end),
    };
    let curves: Vec<_> = curves.into_iter().map(segment).collect();
    unsafe {
        let shape = c.target.GetFactory()?.CreatePathGeometry()?;
        let sink = shape.Open()?;
        sink.BeginFigure(point(start), D2D1_FIGURE_BEGIN_FILLED);
        sink.AddBeziers(&curves);
        sink.EndFigure(D2D1_FIGURE_END_OPEN);
        sink.Close()?;
        c.target.FillGeometry(&shape, c.paint(quick::BACK), None);
        c.target.DrawGeometry(&shape, c.paint(EDGE), 1.0, None);
    }
    Ok(())
}

/// The size stays in the settings: the widget gives what a small one says, which the bar draws.
fn tile(saved: Saved) -> Tile {
    let mut widget = Widget::new(Saved {
        size: Size::Small,
        ..saved
    });
    widget.bar = true;
    Tile {
        widget,
        next: Instant::now(),
    }
}

/// Shows all the figures of this PC, which `Meter` reads.
fn specs(saved: &Saved) -> bool {
    saved.kind == Kind::Pc && saved.size == Size::Large
}

/// `28/12/2026` is `28/12` on a narrow bar. A date that starts with the year is left whole.
fn short(date: &str) -> &str {
    let cut = date.rfind(|c: char| !c.is_ascii_digit());
    match cut {
        Some(i) if date[i..].len() == 5 => &date[..i],
        _ => date,
    }
}

fn app_badge(app: &App, badges: &[(String, u32)]) -> u32 {
    let id = |b: &&(String, u32)| b.0.to_lowercase() == app.key;
    badges.iter().find(id).map_or(0, |b| b.1)
}

fn inset(r: Rect, by: f32) -> Rect {
    Rect {
        x: r.x + by / 2.0,
        y: r.y + by,
        w: r.w - by,
        h: r.h - 2.0 * by,
    }
}

fn centered(size: f32, color: Color) -> Text {
    Text {
        align: Align::Center,
        ..quick::style(size, color)
    }
}

/// Four squares: the menu.
fn squares(c: &Canvas, r: Rect) {
    const SIDE: f32 = 8.5;
    let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
    for (dx, dy) in [(-1.0, -1.0), (0.0, -1.0), (-1.0, 0.0), (0.0, 0.0)] {
        let one = Rect {
            x: x + dx * SIDE + if dx < 0.0 { -0.75 } else { 0.75 },
            y: y + dy * SIDE + if dy < 0.0 { -0.75 } else { 0.75 },
            w: SIDE,
            h: SIDE,
        };
        c.fill(one, 2.0, TEXT);
    }
}

/// A thin line across the bar, `at` some part of `r`.
fn separator(c: &Canvas, r: Rect, flat: bool, at: f32) {
    let line = color(0xffffff, 0.14);
    if flat {
        let x = (r.x + r.w * at).floor() + 0.5;
        c.line((x, r.y + 13.0), (x, r.y + r.h - 13.0), 1.0, line);
    } else {
        let y = (r.y + r.h * at).floor() + 0.5;
        c.line((r.x + 13.0, y), (r.x + r.w - 13.0, y), 1.0, line);
    }
}

fn two_lines(c: &Canvas, r: Rect, first: &str, second: &str, flat: bool) {
    let size = if flat { 13.5 } else { 12.5 };
    let half = Rect {
        y: r.y + r.h / 2.0 - 16.0,
        h: 17.0,
        ..r
    };
    let bold = Text {
        bold: true,
        ..centered(size, TEXT)
    };
    c.text(first, half, &bold);
    let below = Rect {
        y: half.y + 15.5,
        ..half
    };
    c.text(second, below, &centered(size - 2.0, SOFT));
}

/// Behind a widget, as high as the bar allows.
pub(super) fn draw_card(c: &Canvas, r: Rect, lit: bool) {
    let card = Rect {
        y: r.y + 4.0,
        h: r.h - 7.0,
        ..r
    };
    c.fill(card, 14.0, if lit { FAINT } else { quick::CARD });
    quick::line_around(c, card, 14.0, EDGE);
}

fn draw_music(
    c: &Canvas,
    r: Rect,
    track: &Track,
    cover: Option<&ID2D1Bitmap>,
    lit: bool,
    flat: bool,
) {
    let play = if track.playing {
        icons::PAUSE
    } else {
        icons::PLAY
    };
    let side = 28.0;
    let place = Rect {
        x: r.x + if flat { 7.0 } else { (r.w - side) / 2.0 },
        y: r.y + (r.h - side) / 2.0,
        w: side,
        h: side,
    };
    if flat {
        draw_card(c, r, lit);
    }
    let shown = cover.is_some_and(|cover| fill_cover(c, cover, place).is_ok());
    if !shown {
        c.fill(place, 8.0, FAINT);
        icon(c, icons::MUSIC, place, 17.0, SOFT);
    }
    if !flat {
        // No room for the button beside: over the cover, under the pointer.
        if lit {
            c.fill(place, 8.0, color(0x0a0a0b, 0.6));
            icon(c, play, place, 17.0, TEXT);
        }
        return;
    }
    let button = Rect {
        x: r.x + r.w - 32.0,
        w: 26.0,
        ..r
    };
    icon(c, play, button, 16.0, if lit { TEXT } else { SOFT });
    let text = Rect {
        x: place.x + side + 9.0,
        y: r.y + r.h / 2.0 - 16.0,
        w: button.x - place.x - side - 11.0,
        h: 18.0,
    };
    let bold = Text {
        bold: true,
        ..quick::style(12.5, TEXT)
    };
    let below = Rect {
        y: text.y + 14.5,
        ..text
    };
    if track.artist.is_empty() {
        let middle = Rect {
            y: text.y + 8.0,
            ..text
        };
        c.text(&track.title, middle, &bold);
    } else {
        c.text(&track.title, text, &bold);
        c.text(&track.artist, below, &quick::style(11.5, SOFT));
    }
}

/// The middle of a cover, in a square with round corners.
fn fill_cover(c: &Canvas, cover: &ID2D1Bitmap, r: Rect) -> Result<()> {
    unsafe {
        let size = cover.GetSize();
        let scale = (r.w / size.width.max(1.0)).max(r.h / size.height.max(1.0));
        let brush = c.target.CreateBitmapBrush(cover, None, None)?;
        brush.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
        brush.SetTransform(&Matrix3x2 {
            m11: scale,
            m12: 0.0,
            m21: 0.0,
            m22: scale,
            m31: r.x + (r.w - size.width * scale) / 2.0,
            m32: r.y + (r.h - size.height * scale) / 2.0,
        });
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: r.x,
                top: r.y,
                right: r.x + r.w,
                bottom: r.y + r.h,
            },
            radiusX: 8.0,
            radiusY: 8.0,
        };
        c.target.FillRoundedRectangle(&shape, &brush);
    }
    Ok(())
}

struct Look {
    open: usize,
    active: bool,
    asks: bool,
    over: bool,
    badge: u32,
    work: Option<Progress>,
}

fn draw_app(
    c: &Canvas,
    r: Rect,
    edge: Edge,
    (side, stretch): (f32, f32),
    picture: Option<&ID2D1Bitmap>,
    look: &Look,
) {
    if look.over || look.asks {
        let back = if look.asks {
            Color {
                a: 0.35,
                ..ATTENTION
            }
        } else {
            FAINT
        };
        c.fill(inset(r, 5.0), 12.0, back);
    }
    let (long, thin) = (side * (1.0 + stretch), side * (1.0 - stretch));
    let (w, h) = if edge == Edge::Bottom {
        (long, thin)
    } else {
        (thin, long)
    };
    // It grows away from the edge of the screen.
    const BASE: f32 = 10.0;
    let (x, y) = (r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0);
    let place = Rect {
        x: match edge {
            Edge::Bottom => x,
            Edge::Left => r.x + BASE,
            Edge::Right => r.x + r.w - BASE - w,
        },
        y: match edge {
            Edge::Bottom => r.y + r.h - BASE - h,
            _ => y,
        },
        w,
        h,
    };
    match picture {
        Some(picture) => c.picture(picture, place, 1.0),
        None => c.fill(place, 7.0, FAINT),
    }
    if let Some(work) = look.work {
        draw_work(c, r, work);
    }
    // At the bottom, both would be in the same place.
    if look.open > 0 && (look.work.is_none() || edge != Edge::Bottom) {
        let long = if look.active {
            18.0
        } else if look.open > 1 {
            12.0
        } else {
            7.0
        };
        let mark = match edge {
            Edge::Bottom => Rect {
                x: r.x + (r.w - long) / 2.0,
                y: r.y + r.h - 6.0,
                w: long,
                h: 4.0,
            },
            Edge::Left | Edge::Right => Rect {
                x: if edge == Edge::Left {
                    r.x + 2.0
                } else {
                    r.x + r.w - 6.0
                },
                y: r.y + (r.h - long) / 2.0,
                w: 4.0,
                h: long,
            },
        };
        let line = if look.asks {
            ATTENTION
        } else if look.active {
            accent()
        } else {
            SOFT
        };
        c.fill(mark, 2.0, line);
    }
    if look.badge > 0 {
        let at = Rect {
            x: place.x + w - 11.0,
            y: place.y - 4.0,
            w: 18.0,
            h: 15.0,
        };
        c.fill(at, 7.5, accent());
        let text = look.badge.min(99).to_string();
        let bold = Text {
            bold: true,
            ..centered(10.0, DARK)
        };
        c.text(&text, at, &bold);
    }
}

/// A line that fills up, or three dashes when nobody says how far it is.
fn draw_work(c: &Canvas, r: Rect, work: Progress) {
    const LONG: f32 = 26.0;
    let line = |from: f32, long: f32| Rect {
        x: r.x + (r.w - LONG) / 2.0 + from,
        y: r.y + r.h - 6.0,
        w: long,
        h: 4.0,
    };
    match work {
        Progress::Percent(value) => {
            c.fill(line(0.0, LONG), 2.0, color(0xffffff, 0.22));
            let done = LONG * value as f32 / 100.0;
            c.fill(line(0.0, done.max(4.0)), 2.0, accent());
        }
        // Still: moving, it would keep the processor busy during the whole download.
        Progress::Busy => {
            for i in 0..3 {
                c.fill(line(i as f32 * 9.0, 8.0), 2.0, accent());
            }
        }
    }
}

fn draw_levels(c: &Canvas, r: Rect, level: &Level, network: Network, flat: bool) {
    let network = match network {
        Network::Off => (icons::WIFI_OFF, SOFT),
        Network::Wifi => (icons::WIFI, TEXT),
        Network::Wired => (icons::ETHERNET_PORT, TEXT),
    };
    let battery = level.battery.map(|b| match b.percent {
        _ if b.plugged => (icons::BATTERY_CHARGING, TEXT),
        0..=20 => (icons::BATTERY_LOW, ATTENTION),
        21..=60 => (icons::BATTERY_MEDIUM, TEXT),
        _ => (icons::BATTERY_FULL, TEXT),
    });
    let all = [Some(network), Some((quick::speaker(level), TEXT)), battery];
    for (i, (picture, color)) in all.into_iter().flatten().enumerate() {
        let at = i as f32 * LEVEL;
        let one = if flat {
            Rect {
                x: r.x + 13.0 + at,
                w: LEVEL,
                ..r
            }
        } else {
            Rect {
                y: r.y + 4.0 + at,
                h: LEVEL,
                ..r
            }
        };
        icon(c, picture, one, 17.0, color);
    }
}

/// `--probe-taskbar`: the bar for 20 seconds with a widget, then the taskbar of Windows again,
/// and whether all is as before. The settings of the user are neither read nor changed, and the
/// log has only counts. After the edge: `island` for the other style, `plain` for no widget,
/// `hide` for a bar that hides itself, `key` for the Windows key.
pub fn probe() {
    let log = |line: String| crate::log(&format!("taskbar probe: {line}"));
    if guard::shown() != Some(true) || !guard::finished(Duration::ZERO) {
        return log("the taskbar of Windows is not there, or already replaced".into());
    }
    let edge = match std::env::args().nth(2).as_deref() {
        Some("left") => Edge::Left,
        Some("right") => Edge::Right,
        _ => Edge::Bottom,
    };
    let word = |w: &str| std::env::args().any(|a| a == w);
    let style = Style::ALL[word("island") as usize].0;
    let before = guard::now();
    let mut settings = Settings {
        on: true,
        edge,
        style,
        hide: word("hide"),
        win_key: word("key"),
        widgets: vec![Saved {
            kind: Kind::Pc,
            size: Size::Medium,
            x: 0.0,
            y: 0.0,
            locked: false,
            text: String::new(),
            place: None,
            chrome: false,
            tint: Default::default(),
        }],
        ..Default::default()
    };
    if word("plain") {
        settings.widgets.clear();
    }
    let bar = match Taskbar::start_with(settings, false) {
        Ok(bar) => bar,
        Err(e) => return log(format!("not started: {e}")),
    };
    std::thread::sleep(Duration::from_secs(5));
    // Not what plays on this PC, which is private.
    let mut track = Track::default();
    track.title = "Un titre d'essai".into();
    track.artist = "ORBIT".into();
    track.playing = true;
    bar.set_track(Some(track));
    std::thread::sleep(Duration::from_secs(15));
    let during = guard::now();
    let room = during.screens.iter().zip(&before.screens);
    log(format!(
        "{} screens, taskbar of Windows shown {:?}, still on {}, screens with another room {}",
        during.screens.len(),
        guard::shown(),
        bar.is_on(),
        room.filter(|(a, b)| a != b).count(),
    ));
    drop(bar);
    let done = guard::finished(Duration::from_secs(10));
    // Explorer gives the room back a moment later.
    let end = Instant::now() + Duration::from_secs(3);
    while guard::now() != before && Instant::now() < end {
        std::thread::sleep(Duration::from_millis(100));
    }
    let after = guard::now();
    log(format!(
        "guard ended {done}, taskbar shown {:?}, same as before: {}",
        guard::shown(),
        after == before
    ));
    if after != before {
        log(format!("before {before:?}, after {after:?}"));
    }
}

/// `--probe-bar`: every widget of the bar in each size, and the panel of the date, with invented
/// content, as `%TEMP%\orbit-bar-….bmp` and `orbit-center-….bmp`. No bar is shown, and neither the
/// taskbar of Windows nor the settings are touched.
pub fn probe_pictures() -> Result<()> {
    let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    quick::read_accent();
    let levels = Levels::start(|_| {});
    // Its first reading would write over what is made up.
    std::thread::sleep(Duration::from_millis(500));
    if let Ok(mut state) = levels.state.lock() {
        state.volume = Some(crate::levels::Volume {
            percent: 62,
            muted: false,
        });
        state.output = Some("Casque".into());
    }
    let load = Load {
        cpu: Some(12.0),
        gpu: Some(100.0),
        ram: Some(63.0),
        gpu_heat: Some(54.0),
        down: Some(12_400_000.0),
        ..Default::default()
    };
    let mut panel = Panel::new(Options {
        look: quick::look(),
        ..Default::default()
    })?;
    for (fr, language) in [(true, "fr"), (false, "en")] {
        center::probe(fr)?;
        let all = widgets::invented(fr)?;
        let offered = |w: &&Widget| compact::picture(w.saved.kind).is_some();
        let all: Vec<&Widget> = all.iter().filter(offered).collect();
        for (edge, name) in Edge::ALL {
            let flat = edge == Edge::Bottom;
            let side = Side {
                edge,
                ..Default::default()
            };
            for size in Size::ALL {
                for (k, some) in all.chunks(MAX_WIDGETS).enumerate() {
                    let long = |w: &&Widget| (size, compact::long(w.saved.kind, flat));
                    let want = Want {
                        widgets: some.iter().map(long).collect(),
                        ..Default::default()
                    };
                    let bar = layout::bar(side, 2600.0, want);
                    let (w, h) = if flat {
                        (2600.0, THICK + layout::HEAD)
                    } else {
                        (THICK + layout::HEAD, 2600.0)
                    };
                    panel.place(0, 0, w, h)?;
                    panel.draw(|c| {
                        if let Err(e) = fill_shape(c, side, bar.back, (0.0, 0.0)) {
                            crate::log(&format!("bar pictures, shape: {e}"));
                        }
                        for (part, r) in &bar.parts {
                            let Part::Widget(n) = *part else { continue };
                            let kind = some[n].saved.kind;
                            let specs = View::Card(Card {
                                rows: compact::specs(&load, Some(71.0), fr),
                                ..Default::default()
                            });
                            let view = match (kind, size) {
                                (Kind::Pc, Size::Large) => &specs,
                                _ => &some[n].view,
                            };
                            compact::draw(c, *r, flat, kind, bar.sizes[n], view, n == 1);
                        }
                    })?;
                    let file = format!("orbit-bar-{language}-{name}-{}-{k}.bmp", size as u8);
                    panel.save(&std::env::temp_dir().join(file))?;
                }
            }
        }
    }
    Ok(())
}
