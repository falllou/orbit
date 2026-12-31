//! Hears what programs say about their notification icons.
//!
//! `Shell_NotifyIcon` sends its message to the first window of the class `Shell_TrayWnd`. While our
//! bar is on, that is a hidden one of ours. It passes everything on to the taskbar of Windows and
//! gives its answer back, so nothing is missing there once ours is gone. Nothing runs in Explorer
//! nor in other programs.
//!
//! Explorer must never start beside our window: found before its own, it leaves it half a shell.
//! Ours waits for the taskbar to be whole, and goes as soon as Explorer ends.

use super::guard::trays;
use super::layout::Area;
use super::shell;
use super::tray::{self, Action, Entry, Key, Table};
use std::cell::{Cell, OnceCell};
use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::System::DataExchange::COPYDATASTRUCT;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Shell::IsUserAnAdmin;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, Error, PCWSTR, Result, w};

const CLASS: PCWSTR = w!("Shell_TrayWnd");
/// Where programs find the window that takes the progress and the badges of their button.
const TASKBAND: PCWSTR = w!("TaskbandHWND");
/// How long Explorer has to answer, in milliseconds. The program waits meanwhile.
const PATIENCE: u32 = 2000;
/// Timers of the listener, and how long they take in milliseconds.
const TRY: (usize, u32) = (1, 1000);
const LOOK: (usize, u32) = (2, 300);
const TRIES: u32 = 60;
const STOP: u32 = WM_APP + 1;
/// A clicked icon keeps its place for a moment: its program may ask where to open.
const LINGER: Duration = Duration::from_secs(2);

pub fn window(handle: u32) -> HWND {
    // Handles are 32 bits wide, with their sign.
    HWND(handle as i32 as isize as *mut _)
}

/// Our copy of the icon of a program.
pub struct Icon(isize);

impl Icon {
    fn copy(handle: u32) -> Option<Arc<Icon>> {
        let icon = HICON(window(handle).0);
        let copy = unsafe { CopyIcon(icon) }.ok()?;
        Some(Arc::new(Icon(copy.0 as isize)))
    }

    pub fn handle(&self) -> HICON {
        HICON(self.0 as *mut _)
    }
}

impl Drop for Icon {
    fn drop(&mut self) {
        let _ = unsafe { DestroyIcon(self.handle()) };
    }
}

#[derive(Clone, Copy, Debug, Default)]
struct Counts {
    /// Add, modify, delete, focus, version.
    icons: [u32; 5],
    unread: u32,
    places: u32,
    bars: u32,
    others: u32,
    failed: u32,
    slowest: Duration,
}

#[derive(Default)]
struct State {
    table: Table<Arc<Icon>>,
    /// At least one icon came.
    heard: bool,
    /// Where our panel shows them, until then if it is closed.
    places: Vec<(Key, Area)>,
    until: Option<Instant>,
    counts: Counts,
}

pub struct Shared {
    state: Mutex<State>,
    /// The panel wants to hear of the next change, once.
    wanted: AtomicBool,
    /// Our window, 0 while there is none.
    ours: AtomicIsize,
    notify: Box<dyn Fn() + Send + Sync>,
}

impl Shared {
    /// The icons to show now. `notify` runs at the next change.
    pub fn icons(&self) -> Vec<Entry<Arc<Icon>>> {
        self.wanted.store(true, Ordering::Relaxed);
        let mut state = self.state.lock().unwrap();
        prune(&mut state);
        let entries = state.table.entries.iter();
        entries.filter(|e| e.shown()).cloned().collect()
    }

    pub fn place(&self, places: Vec<(Key, Area)>) {
        let mut state = self.state.lock().unwrap();
        (state.places, state.until) = (places, None);
    }

    /// The panel closes, after a click on this icon.
    pub fn close(&self, clicked: Option<Key>) {
        self.wanted.store(false, Ordering::Relaxed);
        let mut state = self.state.lock().unwrap();
        state.places.retain(|p| Some(p.0) == clicked);
        state.until = Some(Instant::now() + LINGER);
    }
}

/// Programs that ended, or crashed, without a word.
fn prune(state: &mut State) {
    let alive = |k: &Key| unsafe { IsWindow(Some(window(k.window))) }.as_bool();
    state.table.entries.retain(|e| alive(&e.key));
}

pub struct Host {
    pub shared: Arc<Shared>,
    listener: isize,
    ended: Receiver<()>,
}

impl Host {
    /// `notify` runs on another thread, see `Shared::icons`.
    pub fn start(notify: impl Fn() + Send + Sync + 'static) -> Result<Host> {
        // shortcut: Windows would keep the messages of ordinary programs from an elevated window,
        // so there is none; let them through if somebody runs the island as administrator.
        if unsafe { IsUserAnAdmin() }.as_bool() {
            return Err(E_ACCESSDENIED.into());
        }
        let shared = Arc::new(Shared {
            state: Mutex::default(),
            wanted: AtomicBool::new(false),
            ours: AtomicIsize::new(0),
            notify: Box::new(notify),
        });
        let (ready, started) = channel();
        let (done, ended) = channel();
        let mine = Arc::clone(&shared);
        std::thread::spawn(move || {
            let _ = SHARED.with(|s| s.set(mine));
            match listener() {
                Ok(window) => {
                    LISTENER.set(window);
                    let _ = ready.send(Ok(window.0 as isize));
                    run(window);
                }
                Err(e) => _ = ready.send(Err(e)),
            }
            let _ = done.send(());
        });
        let listener = started.recv().map_err(|_| Error::from(E_FAIL))??;
        Ok(Host {
            shared,
            listener,
            ended,
        })
    }

    /// Our panel has something to show, now or before.
    pub fn works(&self) -> bool {
        self.shared.state.lock().unwrap().heard
    }
}

impl Drop for Host {
    /// Waits for the window to go: the taskbar of Windows is asked back right after.
    fn drop(&mut self) {
        let window = HWND(self.listener as *mut _);
        let _ = unsafe { PostMessageW(Some(window), STOP, WPARAM(0), LPARAM(0)) };
        let patience = Duration::from_millis(PATIENCE as u64 + 500);
        if self.ended.recv_timeout(patience).is_err() {
            crate::log("notification icons: slow to end");
        }
    }
}

thread_local! {
    static SHARED: OnceCell<Arc<Shared>> = const { OnceCell::new() };
    static LISTENER: Cell<HWND> = const { Cell::new(HWND(std::ptr::null_mut())) };
    /// The window that programs find.
    static OURS: Cell<Option<HWND>> = const { Cell::new(None) };
    /// The process of Explorer with its number, to hear it end.
    static EXPLORER: Cell<Option<(u32, HANDLE)>> = const { Cell::new(None) };
    /// What the taskbar of Windows does.
    static TRAY_HOOK: Cell<Option<HWINEVENTHOOK>> = const { Cell::new(None) };
    static TRIED: Cell<u32> = const { Cell::new(0) };
    static LOOKING: Cell<bool> = const { Cell::new(false) };
}

fn shared() -> Arc<Shared> {
    SHARED.with(|s| Arc::clone(s.get().expect("set when the thread starts")))
}

fn created() -> u32 {
    static ID: OnceLock<u32> = OnceLock::new();
    *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
}

/// The main taskbar of Explorer.
fn real() -> Option<HWND> {
    let main = |t: &HWND| shell::class(*t) == "Shell_TrayWnd";
    trays().into_iter().find(main)
}

fn first() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, None) }.ok()
}

fn hidden(class: PCWSTR, ex: WINDOW_EX_STYLE, answer: WNDPROC) -> Result<HWND> {
    unsafe {
        let module: HINSTANCE = GetModuleHandleW(None)?.into();
        RegisterClassW(&WNDCLASSW {
            lpfnWndProc: answer,
            hInstance: module,
            lpszClassName: class,
            ..Default::default()
        });
        let ex = ex | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let none = PCWSTR::null();
        CreateWindowExW(
            ex,
            class,
            none,
            WS_POPUP,
            0,
            0,
            0,
            0,
            None,
            None,
            Some(module),
            None,
        )
    }
}

fn listener() -> Result<HWND> {
    hidden(w!("orbit-tray"), WINDOW_EX_STYLE(0), Some(on_listener))
}

fn hook(first: u32, last: u32, process: u32, thread: u32) -> HWINEVENTHOOK {
    let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
    unsafe { SetWinEventHook(first, last, None, Some(on_event), process, thread, flags) }
}

fn unhook(hook: Option<HWINEVENTHOOK>) {
    if let Some(hook) = hook {
        let _ = unsafe { UnhookWinEvent(hook) };
    }
}

fn after(listener: HWND, (timer, time): (usize, u32)) {
    unsafe { SetTimer(Some(listener), timer, time, None) };
}

fn run(listener: HWND) {
    let front = hook(EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND, 0, 0);
    after(listener, TRY);
    'all: loop {
        let explorer = EXPLORER.get().map(|e| e.1);
        let forever = u32::MAX;
        let (what, how) = (QS_ALLINPUT, MWMO_INPUTAVAILABLE);
        let woken =
            unsafe { MsgWaitForMultipleObjectsEx(explorer.as_slice().into(), forever, what, how) };
        if woken == WAIT_FAILED {
            crate::log("notification icons: the wait failed");
            break;
        }
        if explorer.is_some() && woken == WAIT_OBJECT_0 {
            leave();
            TRIED.set(0);
            after(listener, TRY);
        }
        let mut msg = MSG::default();
        while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
            if msg.message == WM_QUIT {
                break 'all;
            }
            unsafe { DispatchMessageW(&msg) };
        }
    }
    leave();
    unhook(Some(front));
    let _ = unsafe { DestroyWindow(listener) };
}

/// Programs find Explorer again.
fn leave() {
    if let Some(window) = OURS.take() {
        shared().ours.store(0, Ordering::Relaxed);
        unsafe {
            let _ = RemovePropW(window, TASKBAND);
            let _ = DestroyWindow(window);
        }
    }
    unhook(TRAY_HOOK.take());
    if let Some((_, process)) = EXPLORER.take() {
        let _ = unsafe { CloseHandle(process) };
    }
}

/// Goes before the taskbar of Windows, once it is whole.
fn settle(listener: HWND) {
    let band = |t: HWND| unsafe { GetPropW(t, TASKBAND) };
    let Some(real) = real().filter(|t| !band(*t).is_invalid()) else {
        TRIED.set(TRIED.get() + 1);
        if TRIED.get() < TRIES {
            after(listener, TRY);
        }
        return;
    };
    TRIED.set(0);
    let mut process = 0;
    let thread = unsafe { GetWindowThreadProcessId(real, Some(&mut process)) };
    if EXPLORER.get().is_none_or(|e| e.0 != process) {
        leave();
        // Without its end, our window could be there when the next one starts.
        match unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process) } {
            Ok(handle) => EXPLORER.set(Some((process, handle))),
            Err(e) => return crate::log(&format!("notification icons, Explorer: {e}")),
        }
    }
    let new = OURS.get().is_none();
    if new {
        if first() != Some(real) {
            return crate::log("notification icons: another program takes them already");
        }
        match hidden(CLASS, WS_EX_TOPMOST, Some(on_tray)) {
            Ok(window) => OURS.set(Some(window)),
            Err(e) => return crate::log(&format!("notification icons: {e}")),
        }
    }
    let Some(ours) = OURS.get() else { return };
    shared().ours.store(ours.0 as isize, Ordering::Relaxed);
    let mut r = RECT::default();
    unsafe {
        let _ = SetPropW(ours, TASKBAND, Some(band(real)));
        // Some programs open beside the taskbar they find.
        if GetWindowRect(real, &mut r).is_ok() {
            let (w, h) = (r.right - r.left, r.bottom - r.top);
            let _ = SetWindowPos(ours, None, r.left, r.top, w, h, QUIET | SWP_NOZORDER);
        }
    }
    unhook(TRAY_HOOK.take());
    let events = (EVENT_OBJECT_SHOW, EVENT_OBJECT_REORDER);
    TRAY_HOOK.set(Some(hook(events.0, events.1, process, thread)));
    raise();
    if new {
        announce();
    }
}

const QUIET: SET_WINDOW_POS_FLAGS = SWP_NOACTIVATE;

/// Before the taskbar of Windows again, which comes to the front at times. Another program that
/// does as we do is left there.
fn raise() {
    let Some(ours) = OURS.get() else { return };
    if first().is_some_and(|f| f != ours && trays().contains(&f)) {
        let flags = QUIET | SWP_NOMOVE | SWP_NOSIZE;
        let _ = unsafe { SetWindowPos(ours, Some(HWND_TOPMOST), 0, 0, 0, 0, flags) };
    }
}

/// Asks programs to add their icons again, as Explorer does when it starts or when the scale of the
/// screen changes. Explorer has icons of its own, such as the one to eject a disk: only its
/// taskbars are left out, and our own windows, which would be made again: but the one of the
/// island, which has an icon too.
fn announce() {
    extern "system" fn each(window: HWND, _: LPARAM) -> BOOL {
        let mut process = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut process));
            let ours = process == GetCurrentProcessId() && shell::class(window) != "ilot";
            if !ours && !trays().contains(&window) {
                let _ = PostMessageW(Some(window), created(), WPARAM(0), LPARAM(0));
            }
        }
        true.into()
    }
    let _ = unsafe { EnumWindows(Some(each), LPARAM(0)) };
}

extern "system" fn on_event(
    _: HWINEVENTHOOK,
    _: u32,
    _: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if object != OBJID_WINDOW.0 {
        return;
    }
    raise();
    // Explorer may put its taskbar to the front a little after.
    if !LOOKING.replace(true) {
        after(LISTENER.get(), LOOK);
    }
}

extern "system" fn on_listener(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_TIMER => {
            let _ = unsafe { KillTimer(Some(window), wp.0) };
            if wp.0 == TRY.0 {
                settle(window);
            } else {
                LOOKING.set(false);
                raise();
            }
        }
        STOP => unsafe { PostQuitMessage(0) },
        WM_CLOSE => {}
        // Said by Explorer: ours leaves us out.
        _ if msg == created() => {
            TRIED.set(0);
            after(window, TRY);
        }
        _ => return unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
    LRESULT(0)
}

extern "system" fn on_tray(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        WM_COPYDATA if lp.0 != 0 => LRESULT(received(wp, lp)),
        // Asked of the taskbar by programs that know its numbers, such as to show the desktop.
        WM_COMMAND | WM_USER..0xc000 => LRESULT(relay(msg, wp, lp)),
        WM_SYSCOMMAND if wp.0 as u32 & 0xfff0 == SC_TASKLIST => LRESULT(relay(msg, wp, lp)),
        WM_CLOSE => LRESULT(0),
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

fn relay(msg: u32, wp: WPARAM, lp: LPARAM) -> isize {
    if unsafe { InSendMessage() }.as_bool() {
        return forward(msg, wp, lp).unwrap_or(0);
    }
    if let Some(real) = real() {
        let _ = unsafe { PostMessageW(Some(real), msg, wp, lp) };
    }
    0
}

/// The answer of the taskbar of Windows, `None` when it gives none in time. Other messages may
/// come in meanwhile: nothing can be locked here.
fn forward(msg: u32, wp: WPARAM, lp: LPARAM) -> Option<isize> {
    let answer = real().and_then(|real| {
        let mut answer = 0;
        let how = SMTO_ABORTIFHUNG;
        let sent =
            unsafe { SendMessageTimeoutW(real, msg, wp, lp, how, PATIENCE, Some(&mut answer)) };
        (sent.0 != 0).then_some(answer as isize)
    });
    if answer.is_none() {
        shared().state.lock().unwrap().counts.failed += 1;
    }
    answer
}

fn received(wp: WPARAM, lp: LPARAM) -> isize {
    let start = Instant::now();
    // SAFETY: Windows gives this structure and its bytes with this message, for its time.
    let (kind, bytes) = unsafe {
        let data = &*(lp.0 as *const COPYDATASTRUCT);
        let bytes = if data.lpData.is_null() {
            &[]
        } else {
            std::slice::from_raw_parts(data.lpData as *const u8, data.cbData as usize)
        };
        (data.dwData, bytes)
    };
    let answer = match kind {
        1 => about_icon(bytes, wp, lp),
        3 => place_of(bytes).or_else(|| forward(WM_COPYDATA, wp, lp)),
        _ => forward(WM_COPYDATA, wp, lp),
    };
    let shared = shared();
    let counts = &mut shared.state.lock().unwrap().counts;
    match kind {
        0 => counts.bars += 1,
        1 => {}
        3 => counts.places += 1,
        _ => counts.others += 1,
    }
    counts.slowest = counts.slowest.max(start.elapsed());
    answer.unwrap_or(0)
}

fn about_icon(bytes: &[u8], wp: WPARAM, lp: LPARAM) -> Option<isize> {
    let mut answer = forward(WM_COPYDATA, wp, lp);
    let shared = shared();
    let Some(ask) = tray::parse(bytes) else {
        shared.state.lock().unwrap().counts.unread += 1;
        return answer;
    };
    // Explorer refuses to add what it has, and we just asked programs to add theirs again. Told
    // no, many would not say their version. Changing it instead works only if it is there.
    if answer == Some(0) && ask.action == Action::Add {
        let mut again = bytes.to_vec();
        again[4..8].copy_from_slice(&1u32.to_le_bytes());
        let data = COPYDATASTRUCT {
            dwData: 1,
            cbData: again.len() as u32,
            lpData: again.as_mut_ptr().cast(),
        };
        let changed = forward(WM_COPYDATA, wp, LPARAM(&raw const data as isize));
        if changed.is_some_and(|c| c != 0) {
            answer = Some(1);
        }
    }
    // The program waits for us: its icon is still there.
    let icon = ask.icon.map(Icon::copy);
    let mut state = shared.state.lock().unwrap();
    state.counts.icons[ask.action as usize] += 1;
    if state.table.entries.len() >= tray::MOST {
        prune(&mut state);
    }
    let changed = state.table.apply(ask, answer != Some(0), icon);
    state.heard |= !state.table.entries.is_empty();
    drop(state);
    if changed && shared.wanted.swap(false, Ordering::Relaxed) {
        (shared.notify)();
    }
    answer
}

/// Where our panel shows the icon.
fn place_of(bytes: &[u8]) -> Option<isize> {
    let (key, size) = tray::parse_place(bytes)?;
    let shared = shared();
    let state = shared.state.lock().unwrap();
    if state.until.is_some_and(|t| t < Instant::now()) {
        return None;
    }
    let place = state.places.iter().find(|p| p.0.same(&key))?;
    let [left, top, right, bottom] = place.1;
    let answer = if size {
        tray::pack(right - left, bottom - top)
    } else {
        tray::pack(left, top)
    };
    Some(answer as isize)
}

/// `--probe-tray`: hears the icons for some seconds and shows nothing. The log has only counts.
pub fn probe() {
    let log = |line: String| crate::log(&format!("tray probe: {line}"));
    if super::guard::shown() != Some(true) {
        return log("the taskbar of Windows is not there, or already replaced".into());
    }
    let host = match Host::start(|| ()) {
        Ok(host) => host,
        Err(e) => return log(format!("not started: {e}")),
    };
    std::thread::sleep(Duration::from_secs(6));
    let ours = host.shared.ours.load(Ordering::Relaxed);
    let found = first().is_some_and(|f| f.0 as isize == ours);
    let band = |t: Option<HWND>| t.map(|t| unsafe { GetPropW(t, TASKBAND) });
    let same = found && band(first()) == band(real());
    log(format!(
        "our window made {}, found first {found}, same task band {same}",
        ours != 0
    ));
    let icons = host.shared.icons();
    {
        let state = host.shared.state.lock().unwrap();
        let c = &state.counts;
        let [add, modify, delete, focus, version] = c.icons;
        log(format!(
            "add {add}, modify {modify}, delete {delete}, focus {focus}, version {version}, \
             unread {}, places {}, bars {}, others {}",
            c.unread, c.places, c.bars, c.others
        ));
        let versions = [0, 3, 4].map(|v| icons.iter().filter(|e| e.version == v).count());
        log(format!(
            "icons held {}, shown {}, with a tip {}, versions 0, 3 and 4: {versions:?}",
            state.table.entries.len(),
            icons.len(),
            icons.iter().filter(|e| !e.tip.is_empty()).count(),
        ));
        log(format!(
            "failures {}, slowest answer {} ms",
            c.failed,
            c.slowest.as_millis()
        ));
    }
    drop(host);
    log(format!(
        "gone, Explorer found first: {}",
        first().is_some() && first() == real()
    ));
}
