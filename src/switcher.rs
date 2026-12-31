//! Alt+Tab with live windows in a ring, a fan or a stack, off by default.
//!
//! Windows keeps its own Alt+Tab whenever this one steps back: full screen, elevated window.

/// What the windows look like while choosing.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Style {
    #[default]
    Ring,
    Fan,
    Stack,
}

impl Style {
    pub const ALL: [Style; 3] = [Style::Ring, Style::Fan, Style::Stack];

    /// For the settings file.
    pub fn word(self) -> &'static str {
        match self {
            Style::Ring => "switcher-ring",
            Style::Fan => "switcher-fan",
            Style::Stack => "switcher-stack",
        }
    }

    pub fn name(self, french: bool) -> &'static str {
        match (self, french) {
            (Style::Ring, true) => "Anneau",
            (Style::Ring, false) => "Ring",
            (Style::Fan, true) => "Éventail",
            (Style::Fan, false) => "Fan",
            (Style::Stack, true) => "Pile 3D",
            (Style::Stack, false) => "3D stack",
        }
    }
}

/// Place of a card. The middle of the screen is 0, y goes down and z goes away.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Pose {
    x: f32,
    y: f32,
    z: f32,
    /// Around the vertical axis, then in the plane of the screen.
    yaw: f32,
    roll: f32,
    alpha: f32,
}

/// Where the card `i` of `n` is when the choice is at `at`, which moves smoothly from one card to
/// the next. In a stack, a card that leaves the front fades in at the back: it is there twice.
fn poses(style: Style, i: usize, n: usize, at: f32, (w, h): (f32, f32)) -> Vec<Pose> {
    let n = n.max(1) as f32;
    let offset = i as f32 - at;
    match style {
        Style::Ring => {
            let a = offset * std::f32::consts::TAU / n;
            let away = 1.0 - a.cos();
            vec![Pose {
                x: w * 0.36 * a.sin(),
                y: -h * 0.35 * away,
                z: h * 0.9 * away,
                yaw: -0.5 * a.sin(),
                roll: 0.0,
                alpha: 1.0 - 0.25 * away,
            }]
        }
        Style::Fan => {
            // Closer and closer, so that the last ones stay on the screen.
            let a = 0.5 * (offset * 0.34).tanh();
            vec![Pose {
                x: h * 1.7 * a.sin(),
                y: h * 1.7 * (1.0 - a.cos()),
                z: h * 0.12 * offset.abs(),
                yaw: 0.0,
                roll: a,
                alpha: (7.0 - offset.abs()).clamp(0.0, 1.0),
            }]
        }
        Style::Stack => {
            let place = |o: f32, alpha: f32| Pose {
                x: w * (0.14 - 0.095 * o),
                y: h * (0.04 - 0.07 * o),
                z: h * 0.18 * o,
                yaw: 0.45,
                roll: 0.0,
                alpha: alpha.min(9.0 - o).clamp(0.0, 1.0),
            };
            // From just in front (-1) to the back (n - 1).
            let o = (offset + 1.0).rem_euclid(n) - 1.0;
            if o < 0.0 {
                vec![place(o, 1.0 + o), place(o + n, -o)]
            } else {
                vec![place(o, 1.0)]
            }
        }
    }
}

/// Rows for x, y and 1 on the card; columns for x, y and w on the screen.
type Matrix = [[f32; 3]; 3];

/// Turns the card, moves it, then looks at it from the middle of the screen.
fn matrix(p: &Pose, (w, h): (f32, f32)) -> Matrix {
    let eye = h * 1.6;
    let (cx, cy) = (w / 2.0, h / 2.0);
    let (sr, cr) = p.roll.sin_cos();
    let (sy, cy_) = p.yaw.sin_cos();
    let row = |x: f32, y: f32, depth: f32| [x + cx * depth, y + cy * depth, depth];
    [
        row(cr * cy_, sr, cr * sy / eye),
        row(-sr * cy_, cr, -sr * sy / eye),
        row(p.x, p.y, 1.0 + p.z / eye),
    ]
}

fn project(m: &Matrix, x: f32, y: f32) -> (f32, f32) {
    let v: [f32; 3] = std::array::from_fn(|c| x * m[0][c] + y * m[1][c] + m[2][c]);
    (v[0] / v[2], v[1] / v[2])
}

/// Is this point of the screen on a card of this size?
fn touches(m: &Matrix, (w, h): (f32, f32), at: (f32, f32)) -> bool {
    let (w, h) = (w / 2.0, h / 2.0);
    let corners = [(-w, -h), (w, -h), (w, h), (-w, h)].map(|(x, y)| project(m, x, y));
    // On the same side of the four edges.
    (0..4).all(|i| {
        let (a, b) = (corners[i], corners[(i + 1) % 4]);
        (b.0 - a.0) * (at.1 - a.1) - (b.1 - a.1) * (at.0 - a.0) >= 0.0
    })
}

/// A window as large as the box allows, never larger than it is.
fn card_size((w, h): (f32, f32), (max_w, max_h): (f32, f32)) -> (f32, f32) {
    let (w, h) = (w.max(1.0), h.max(1.0));
    let s = (max_w / w).min(max_h / h).min(1.0);
    // A tiny window still leaves room for its icon.
    ((w * s).max(max_w * 0.2), (h * s).max(max_h * 0.2))
}

/// What decides whether a window is in the list of Windows.
#[derive(Clone, Copy, Debug, Default)]
struct Facts {
    visible: bool,
    /// The window to come back to among itself and its dialogs.
    main: bool,
    tool: bool,
    app: bool,
    no_activate: bool,
    cloaked: bool,
    /// On another virtual desktop, when Windows is set to show those too.
    elsewhere: bool,
}

fn listed(f: Facts) -> bool {
    f.visible && (!f.cloaked || f.elsewhere) && (f.app || f.main && !f.tool && !f.no_activate)
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Rank {
    id: isize,
    topmost: bool,
    minimized: bool,
}

/// From the last one used to the oldest. Windows gives them from top to bottom, which is the same
/// but for those that stay on top; `recent` has the last ones used.
fn order(windows: &mut [Rank], recent: &[isize]) {
    windows.sort_by_key(|w| {
        let used = recent.iter().position(|r| *r == w.id);
        (w.minimized, used.unwrap_or(usize::MAX), w.topmost)
    });
}

/// Puts a window that was just used first.
fn used(recent: &mut Vec<isize>, id: isize) {
    recent.retain(|r| *r != id);
    recent.insert(0, id);
    recent.truncate(64);
}

fn step(index: usize, by: i32, n: usize) -> usize {
    (index as i64 + by as i64).rem_euclid(n.max(1) as i64) as usize
}

/// The only keys that are looked at.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Key {
    Alt,
    Tab,
    Back,
    Next,
    Escape,
    Enter,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Command {
    /// `true` starts from the oldest window.
    Open(bool),
    Step(i32),
    Choose,
    Cancel,
}

#[derive(Clone, Copy, Debug, Default)]
struct Held {
    alt: bool,
    shift: bool,
    /// Control or a Windows key: another shortcut.
    other: bool,
}

/// Decides for each key whether other apps get it. Alt always goes through, both ways, so it can
/// never stay down for them.
#[derive(Debug, Default)]
struct Keyboard {
    open: bool,
    /// Keys down whose press was kept, or that other apps saw: their release goes the same way.
    kept: u8,
    seen: u8,
}

impl Keyboard {
    /// `held` and `allowed` are only asked when needed. `true` keeps the key from other apps.
    fn key(
        &mut self,
        key: Key,
        down: bool,
        held: impl FnOnce() -> Held,
        allowed: impl FnOnce() -> bool,
    ) -> (bool, Option<Command>) {
        if key == Key::Alt {
            let chosen = !down && std::mem::take(&mut self.open);
            return (false, chosen.then_some(Command::Choose));
        }
        let bit = 1 << key as u8;
        if !down {
            let kept = self.kept & bit != 0 && self.seen & bit == 0;
            self.kept &= !bit;
            self.seen &= !bit;
            return (kept, None);
        }
        if !self.open && self.kept & bit != 0 {
            // Held since a choice that is over: it would type in the window just chosen.
            return (true, None);
        }
        let command = if self.open {
            match key {
                Key::Tab => Command::Step(if held().shift { -1 } else { 1 }),
                Key::Back => Command::Step(-1),
                Key::Next => Command::Step(1),
                Key::Escape => Command::Cancel,
                Key::Enter | Key::Alt => Command::Choose,
            }
        } else {
            let held = if key == Key::Tab {
                held()
            } else {
                Held::default()
            };
            if !held.alt || held.other || !allowed() {
                self.seen |= bit;
                return (false, None);
            }
            Command::Open(held.shift)
        };
        self.open = !matches!(command, Command::Cancel | Command::Choose);
        self.kept |= bit;
        (true, Some(command))
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Spring;
    use crate::panel::{self, Waker, color};
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::Foundation::TypedEventHandler;
    use windows::Graphics::Capture::*;
    use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
    use windows::Graphics::DirectX::DirectXPixelFormat;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::DirectComposition::*;
    use windows::Win32::Graphics::DirectWrite::*;
    use windows::Win32::Graphics::Dwm::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::Security::*;
    use windows::Win32::Storage::EnhancedStorage::PKEY_AppUserModel_ID;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::System::WinRT::Direct3D11::*;
    use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::PropertiesSystem::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, HSTRING, Interface, Result, factory, w};
    use windows_numerics::Matrix4x4;

    /// A quick Alt+Tab switches without showing anything.
    const DELAY: Duration = Duration::from_millis(100);
    // shortcut: later windows only show their icon, raise it if someone keeps more of them open and
    // the graphics card follows
    const LIVE: usize = 16;

    /// Marks the keys this app sends.
    const MARK: usize = 0x11_07;

    struct Shared {
        /// The hook and the pictures agree on whether a choice is going on.
        open: AtomicBool,
        stop: AtomicBool,
        style: AtomicU32,
    }

    pub struct Switcher {
        shared: Arc<Shared>,
        waker: Option<Waker>,
        hook: Option<u32>,
        threads: Vec<JoinHandle<()>>,
    }

    impl Switcher {
        pub fn start(style: Style) -> Switcher {
            Switcher::with(style, false)
        }

        /// `probe` only shows the windows of this app, and leaves the keyboard alone.
        fn with(style: Style, probe: bool) -> Switcher {
            let shared = Arc::new(Shared {
                open: AtomicBool::new(false),
                stop: AtomicBool::new(false),
                style: AtomicU32::new(style as u32),
            });
            let (commands, inbox) = channel();
            let (ready, waker) = channel();
            let mine = shared.clone();
            let mut threads = vec![std::thread::spawn(move || {
                let _ = ready.send(Waker::here());
                if let Err(e) = run(&mine, inbox, probe) {
                    crate::log(&format!("switcher: {e}"));
                }
                mine.stop.store(true, Relaxed);
            })];
            let waker = waker.recv().ok();
            let mut hook = None;
            if let (Some(waker), false) = (waker, probe) {
                let (ready, id) = channel();
                let hooked = Hooked {
                    keyboard: Keyboard::default(),
                    shared: shared.clone(),
                    commands,
                    waker,
                };
                threads.push(std::thread::spawn(move || listen(hooked, ready)));
                hook = id.recv().ok();
            } else {
                threads.push(std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(500));
                    // Once around, then back.
                    for c in [Command::Open(false)]
                        .into_iter()
                        .chain([Command::Step(1); 5])
                        .chain([Command::Step(-1); 3])
                    {
                        let _ = commands.send(c);
                        if let Some(w) = waker {
                            w.wake();
                        }
                        std::thread::sleep(Duration::from_millis(500));
                    }
                }));
            }
            Switcher {
                shared,
                waker,
                hook,
                threads,
            }
        }

        /// From the next Alt+Tab.
        pub fn set(&self, style: Style) {
            self.shared.style.store(style as u32, Relaxed);
        }
    }

    impl Drop for Switcher {
        fn drop(&mut self) {
            self.shared.stop.store(true, Relaxed);
            if let Some(id) = self.hook {
                let _ = unsafe { PostThreadMessageW(id, WM_QUIT, WPARAM(0), LPARAM(0)) };
            }
            if let Some(w) = self.waker {
                w.wake();
            }
            for t in self.threads.drain(..) {
                let _ = t.join();
            }
        }
    }

    // ---- The keyboard, on its own thread: Windows waits for it at each key.

    struct Hooked {
        keyboard: Keyboard,
        shared: Arc<Shared>,
        commands: Sender<Command>,
        waker: Waker,
    }

    thread_local! {
        static HOOKED: RefCell<Option<Hooked>> = const { RefCell::new(None) };
    }

    /// The hook lives as long as this loop, and dies with the app if it crashes.
    fn listen(hooked: Hooked, ready: Sender<u32>) {
        HOOKED.set(Some(hooked));
        unsafe {
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_HIGHEST);
            let mut msg = MSG::default();
            // Creates the queue: the order to stop would be lost before.
            let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
            let _ = ready.send(GetCurrentThreadId());
            let module = GetModuleHandleW(None).ok().map(Into::into);
            let hook = match SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), module, 0) {
                Ok(h) => h,
                Err(e) => return crate::log(&format!("switcher: {e}")),
            };
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {}
            let _ = UnhookWindowsHookEx(hook);
        }
    }

    extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let pass = || unsafe { CallNextHookEx(None, code, wp, lp) };
        if code != HC_ACTION as i32 {
            return pass();
        }
        // SAFETY: Windows gives a KBDLLHOOKSTRUCT with this code.
        let info = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
        let key = match VIRTUAL_KEY(info.vkCode as u16) {
            VK_LMENU | VK_RMENU | VK_MENU => Key::Alt,
            VK_TAB => Key::Tab,
            VK_LEFT | VK_UP => Key::Back,
            VK_RIGHT | VK_DOWN => Key::Next,
            VK_ESCAPE => Key::Escape,
            VK_RETURN => Key::Enter,
            // All other keys go on at once, unread.
            _ => return pass(),
        };
        if info.dwExtraInfo == MARK {
            return pass();
        }
        let down = !info.flags.contains(LLKHF_UP);
        let held = || Held {
            alt: info.flags.contains(LLKHF_ALTDOWN),
            shift: pressed(VK_SHIFT),
            other: pressed(VK_CONTROL) || pressed(VK_LWIN) || pressed(VK_RWIN),
        };
        let keep = HOOKED.with(|h| {
            // Sending a key below may call this again.
            let Ok(mut h) = h.try_borrow_mut() else {
                return false;
            };
            let Some(h) = h.as_mut() else {
                return false;
            };
            // Without the thread that draws, a key kept would be a key lost.
            let ready = || !h.shared.stop.load(Relaxed) && allowed();
            h.keyboard.open &= h.shared.open.load(Relaxed);
            let (keep, command) = h.keyboard.key(key, down, held, ready);
            if let Some(c) = command {
                h.shared.open.store(h.keyboard.open, Relaxed);
                let _ = h.commands.send(c);
                h.waker.wake();
                if let Command::Open(_) = c {
                    // The app in front saw Alt go down: with nothing before its release, it would
                    // open its menu. This key means nothing to any app.
                    let key = |flags| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: VIRTUAL_KEY(0xE8),
                                dwFlags: flags,
                                dwExtraInfo: MARK,
                                ..Default::default()
                            },
                        },
                    };
                    let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
                    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
                }
            }
            keep
        });
        if keep { LRESULT(1) } else { pass() }
    }

    fn pressed(key: VIRTUAL_KEY) -> bool {
        unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
    }

    /// Not over a full screen app nor an elevated window. Asks nothing to other apps, which could
    /// be slow to answer.
    fn allowed() -> bool {
        let window = unsafe { GetForegroundWindow() };
        window.is_invalid() || !(full_screen(window) || elevated(window))
    }

    fn full_screen(window: HWND) -> bool {
        let mut r = RECT::default();
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut class = [0; 16];
        unsafe {
            let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
            if GetWindowRect(window, &mut r).is_err()
                || !GetMonitorInfoW(monitor, &mut info).as_bool()
            {
                return false;
            }
            let m = info.rcMonitor;
            let covers =
                r.left <= m.left && r.top <= m.top && r.right >= m.right && r.bottom >= m.bottom;
            let n = GetClassNameW(window, &mut class) as usize;
            let class = String::from_utf16_lossy(&class[..n]);
            let style = WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32);
            // The desktop, or a maximised window with a taskbar that hides itself.
            let plain = matches!(class.as_str(), "Progman" | "WorkerW")
                || IsZoomed(window).as_bool() && style.contains(WS_CAPTION);
            covers && !plain
        }
    }

    /// Or closed to this app, which is as good a reason.
    pub fn elevated(window: HWND) -> bool {
        let mut id = 0;
        let mut token = HANDLE::default();
        let mut answer = TOKEN_ELEVATION::default();
        let mut size = 0;
        unsafe {
            GetWindowThreadProcessId(window, Some(&mut id));
            let Ok(process) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id) else {
                return true;
            };
            let known = OpenProcessToken(process, TOKEN_QUERY, &mut token).and_then(|()| {
                let done = GetTokenInformation(
                    token,
                    TokenElevation,
                    Some((&raw mut answer).cast()),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut size,
                );
                let _ = CloseHandle(token);
                done
            });
            let _ = CloseHandle(process);
            known.is_err() || answer.TokenIsElevated != 0
        }
    }

    // ---- The list of windows.

    struct Entry {
        window: HWND,
        title: String,
        size: (f32, f32),
        minimized: bool,
    }

    fn root(window: HWND) -> HWND {
        unsafe { GetAncestor(window, GA_ROOTOWNER) }
    }

    /// The window Windows would come back to: the last dialog used, or the window itself.
    fn main_window(owner: HWND) -> HWND {
        let mut w = owner;
        loop {
            let popup = unsafe { GetLastActivePopup(w) };
            if popup == w || unsafe { IsWindowVisible(popup) }.as_bool() {
                return popup;
            }
            w = popup;
        }
    }

    /// Alt+Tab shows the windows of all virtual desktops, or only of this one (by default).
    fn all_desktops() -> bool {
        let (mut value, mut size) = (1u32, size_of::<u32>() as u32);
        let key = w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced");
        let name = w!("VirtualDesktopAltTabFilter");
        let to = Some((&raw mut value).cast());
        let kind = RRF_RT_REG_DWORD;
        let r = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                key,
                name,
                kind,
                None,
                to,
                Some(&mut size),
            )
        };
        r.is_ok() && value == 0
    }

    fn windows(recent: &[isize], probe: bool) -> Vec<Entry> {
        extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
            // SAFETY: `data` is the list below, alive during the call.
            unsafe { (*(data.0 as *mut Vec<HWND>)).push(window) };
            true.into()
        }
        let mut all: Vec<HWND> = vec![];
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
        let desktops: Option<IVirtualDesktopManager> = all_desktops()
            .then(|| unsafe { CoCreateInstance(&VirtualDesktopManager, None, CLSCTX_ALL) }.ok())
            .flatten();
        let mut ranks = vec![];
        for w in all {
            let mut process = 0;
            let mut cloaked = 0u32;
            let style = unsafe {
                GetWindowThreadProcessId(w, Some(&mut process));
                let size = size_of::<u32>() as u32;
                let _ = DwmGetWindowAttribute(w, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
                WINDOW_EX_STYLE(GetWindowLongW(w, GWL_EXSTYLE) as u32)
            };
            let facts = Facts {
                visible: unsafe { IsWindowVisible(w) }.as_bool(),
                main: main_window(root(w)) == w,
                tool: style.contains(WS_EX_TOOLWINDOW),
                app: style.contains(WS_EX_APPWINDOW),
                no_activate: style.contains(WS_EX_NOACTIVATE),
                cloaked: cloaked != 0,
                elsewhere: cloaked == DWM_CLOAKED_SHELL
                    && desktops.as_ref().is_some_and(|d| {
                        unsafe { d.GetWindowDesktopId(w) }.is_ok_and(|id| !id.to_u128().eq(&0))
                    }),
            };
            if listed(facts) && (process == std::process::id()) == probe {
                ranks.push(Rank {
                    id: w.0 as isize,
                    topmost: style.contains(WS_EX_TOPMOST),
                    minimized: unsafe { IsIconic(w) }.as_bool(),
                });
            }
        }
        // `recent` has main windows, the list may have one of their dialogs.
        let recent: Vec<isize> = recent
            .iter()
            .map(|r| main_window(HWND(*r as *mut _)).0 as isize)
            .collect();
        order(&mut ranks, &recent);
        ranks
            .into_iter()
            .map(|r| entry(HWND(r.id as *mut _), r.minimized))
            .collect()
    }

    fn entry(window: HWND, minimized: bool) -> Entry {
        let mut title = [0; 256];
        let mut r = RECT::default();
        unsafe {
            let n = GetWindowTextW(window, &mut title) as usize;
            if minimized {
                let mut place = WINDOWPLACEMENT {
                    length: size_of::<WINDOWPLACEMENT>() as u32,
                    ..Default::default()
                };
                let _ = GetWindowPlacement(window, &mut place);
                r = place.rcNormalPosition;
            } else {
                let _ = GetWindowRect(window, &mut r);
            }
            Entry {
                window,
                title: String::from_utf16_lossy(&title[..n]),
                size: ((r.right - r.left) as f32, (r.bottom - r.top) as f32),
                minimized,
            }
        }
    }

    fn activate(window: HWND) {
        unsafe {
            if !IsWindow(Some(window)).as_bool() {
                return;
            }
            if IsIconic(window).as_bool() {
                crate::taskbar::shell::restore(window);
            }
            // Windows only lets the app that had the last input choose the window in front: a
            // movement of nothing makes it this one.
            let nothing = INPUT {
                r#type: INPUT_MOUSE,
                ..Default::default()
            };
            SendInput(&[nothing], size_of::<INPUT>() as i32);
            if !SetForegroundWindow(window).as_bool() {
                SwitchToThisWindow(window, true);
            }
        }
    }

    // ---- The pictures.

    /// What takes long to make. No picture of a window in here.
    struct Graphics {
        d3d: ID3D11Device,
        dxgi: IDXGIDevice,
        winrt: IDirect3DDevice,
        ctx: ID2D1DeviceContext,
        composition: IDCompositionDevice,
        write: IDWriteFactory,
        wic: IWICImagingFactory,
        /// One pixel each, to be stretched: behind a window with no picture, and around the
        /// chosen one.
        dark: ID2D1Bitmap1,
        light: ID2D1Bitmap1,
    }

    fn pixels(options: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: options,
            ..Default::default()
        }
    }

    impl Graphics {
        fn new() -> Result<Graphics> {
            unsafe {
                let mut d3d = None;
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut d3d),
                    None,
                    None,
                )?;
                let d3d = d3d.ok_or(E_FAIL)?;
                // The captures write with it from other threads.
                let _ = d3d
                    .cast::<ID3D11Multithread>()?
                    .SetMultithreadProtected(true);
                let dxgi: IDXGIDevice = d3d.cast()?;
                let ctx = D2D1CreateDevice(&dxgi, None)?
                    .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
                let pixel = |bgra: u32| {
                    let size = D2D_SIZE_U {
                        width: 1,
                        height: 1,
                    };
                    let from = Some((&raw const bgra).cast());
                    ctx.CreateBitmap(size, from, 4, &pixels(D2D1_BITMAP_OPTIONS_NONE))
                };
                // Without its permission, Windows draws a yellow frame around each window.
                let _ = GraphicsCaptureAccess::RequestAccessAsync(
                    GraphicsCaptureAccessKind::Borderless,
                );
                Ok(Graphics {
                    winrt: CreateDirect3D11DeviceFromDXGIDevice(&dxgi)?.cast()?,
                    composition: DCompositionCreateDevice(&dxgi)?,
                    write: DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)?,
                    wic: CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?,
                    dark: pixel(0xff26_262c)?,
                    light: pixel(0xffff_ffff)?,
                    d3d,
                    dxgi,
                    ctx,
                })
            }
        }

        fn bitmap(&self, from: &IWICBitmap) -> Result<ID2D1Bitmap1> {
            unsafe {
                let converted = self.wic.CreateFormatConverter()?;
                converted.Initialize(
                    from,
                    &GUID_WICPixelFormat32bppPBGRA,
                    WICBitmapDitherTypeNone,
                    None,
                    0.0,
                    WICBitmapPaletteTypeCustom,
                )?;
                self.ctx.CreateBitmapFromWicBitmap(&converted, None)
            }
        }

        fn icon(&self, window: HWND, size: i32) -> Option<ID2D1Bitmap1> {
            unsafe {
                let mut icon = 0;
                for kind in [ICON_BIG, ICON_SMALL2] {
                    if icon == 0 {
                        let (kind, flags) = (WPARAM(kind as usize), SMTO_ABORTIFHUNG);
                        let to = Some(&raw mut icon);
                        SendMessageTimeoutW(window, WM_GETICON, kind, LPARAM(0), flags, 20, to);
                    }
                }
                if icon == 0 {
                    icon = GetClassLongPtrW(window, GCLP_HICON);
                }
                if icon != 0 {
                    // It belongs to the other app.
                    let icon = self.wic.CreateBitmapFromHICON(HICON(icon as *mut _));
                    return self.bitmap(&icon.ok()?).ok();
                }
                // Apps of the Store have no icon on their window, only a name.
                let store: IPropertyStore = SHGetPropertyStoreForWindow(window).ok()?;
                let id = store.GetValue(&PKEY_AppUserModel_ID).ok()?.to_string();
                if id.is_empty() {
                    return None;
                }
                let path = HSTRING::from(format!(r"shell:AppsFolder\{id}"));
                let item: IShellItemImageFactory = SHCreateItemFromParsingName(&path, None).ok()?;
                let size = SIZE { cx: size, cy: size };
                let picture = item.GetImage(size, SIIGBF_ICONONLY).ok()?;
                let made = self.wic.CreateBitmapFromHBITMAP(
                    picture,
                    HPALETTE::default(),
                    WICBitmapUsePremultipliedAlpha,
                );
                let _ = DeleteObject(picture.into());
                self.bitmap(&made.ok()?).ok()
            }
        }

        /// Icon and title on one line, ready to be turned with the card.
        fn label(
            &self,
            title: &str,
            icon: Option<&ID2D1Bitmap1>,
            w: f32,
            h: f32,
        ) -> Result<ID2D1Bitmap1> {
            let size = D2D_SIZE_U {
                width: w.ceil() as u32,
                height: h.ceil() as u32,
            };
            unsafe {
                let line =
                    self.ctx
                        .CreateBitmap(size, None, 0, &pixels(D2D1_BITMAP_OPTIONS_TARGET))?;
                let brush = self
                    .ctx
                    .CreateSolidColorBrush(&color(0xffffff, 1.0), None)?;
                let font = crate::fonts::format(
                    &self.write,
                    crate::fonts::Font::Text,
                    DWRITE_FONT_WEIGHT_SEMI_BOLD,
                    h * 0.52,
                )?;
                font.SetWordWrapping(DWRITE_WORD_WRAPPING_NO_WRAP)?;
                font.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_CENTER)?;
                let dots = self.write.CreateEllipsisTrimmingSign(&font)?;
                let cut = DWRITE_TRIMMING {
                    granularity: DWRITE_TRIMMING_GRANULARITY_CHARACTER,
                    ..Default::default()
                };
                font.SetTrimming(&cut, &dots)?;
                let text: Vec<u16> = title.encode_utf16().collect();
                let left = if icon.is_some() { h } else { 0.0 };
                self.ctx.SetTarget(&line);
                self.ctx.BeginDraw();
                self.ctx.Clear(Some(&color(0, 0.0)));
                // The background is see-through, where the finer kind leaves coloured edges.
                self.ctx
                    .SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
                if let Some(i) = icon {
                    let edge = h * 0.12;
                    self.ctx.DrawBitmap(
                        i,
                        Some(&D2D_RECT_F {
                            left: 0.0,
                            top: edge,
                            right: h - 2.0 * edge,
                            bottom: h - edge,
                        }),
                        1.0,
                        D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
                        None,
                        None,
                    );
                }
                self.ctx.DrawText(
                    &text,
                    &font,
                    &D2D_RECT_F {
                        left,
                        top: 0.0,
                        right: w.max(left),
                        bottom: h,
                    },
                    &brush,
                    D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT,
                    DWRITE_MEASURING_MODE_NATURAL,
                );
                let done = self.ctx.EndDraw(None, None);
                self.ctx.SetTarget(None);
                done.map(|()| line)
            }
        }
    }

    /// A window as it is now, for as long as this lives.
    struct Capture {
        pool: Direct3D11CaptureFramePool,
        session: GraphicsCaptureSession,
        /// The picture belongs to the frame.
        last: Option<(Direct3D11CaptureFrame, ID2D1Bitmap1, D2D_RECT_F)>,
    }

    impl Capture {
        fn start(g: &Graphics, window: HWND, waker: Waker) -> Result<Capture> {
            let make = factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()?;
            let item: GraphicsCaptureItem = unsafe { make.CreateForWindow(window)? };
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
                &g.winrt,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                item.Size()?,
            )?;
            let session = pool.CreateCaptureSession(&item)?;
            let capture = Capture {
                pool,
                session,
                last: None,
            };
            capture
                .pool
                .FrameArrived(&TypedEventHandler::new(move |_, _| {
                    waker.wake();
                    Ok(())
                }))?;
            // Older versions of Windows do not have these.
            let _ = capture.session.SetIsCursorCaptureEnabled(false);
            let _ = capture.session.SetIsBorderRequired(false);
            capture.session.StartCapture()?;
            Ok(capture)
        }

        fn update(&mut self, g: &Graphics) -> Result<()> {
            while let Ok(frame) = self.pool.TryGetNextFrame() {
                let access: IDirect3DDxgiInterfaceAccess = frame.Surface()?.cast()?;
                let size = frame.ContentSize()?;
                unsafe {
                    let surface: IDXGISurface = access.GetInterface()?;
                    let options = pixels(D2D1_BITMAP_OPTIONS_NONE);
                    let picture = g
                        .ctx
                        .CreateBitmapFromDxgiSurface(&surface, Some(&options))?;
                    let whole = picture.GetPixelSize();
                    // The window may have changed its size since.
                    let part = D2D_RECT_F {
                        left: 0.0,
                        top: 0.0,
                        right: size.Width.clamp(1, whole.width.max(1) as i32) as f32,
                        bottom: size.Height.clamp(1, whole.height.max(1) as i32) as f32,
                    };
                    self.last = Some((frame, picture, part));
                }
            }
            Ok(())
        }
    }

    impl Drop for Capture {
        fn drop(&mut self) {
            self.last = None;
            let _ = self.session.Close();
            let _ = self.pool.Close();
        }
    }

    struct Card {
        size: (f32, f32),
        icon: Option<ID2D1Bitmap1>,
        label: Option<ID2D1Bitmap1>,
        capture: Option<Capture>,
    }

    /// The window that covers the screen while choosing.
    struct View {
        window: HWND,
        swap: IDXGISwapChain1,
        back: ID2D1Bitmap1,
        size: (f32, f32),
        /// Height of a label.
        line: f32,
        cards: Vec<Card>,
        _composition: (IDCompositionTarget, IDCompositionVisual),
    }

    enum Pointer {
        Click(f32, f32),
        Wheel(i32),
    }

    thread_local! {
        static POINTER: RefCell<Vec<Pointer>> = const { RefCell::new(vec![]) };
        /// Windows that came to the front.
        static FRONT: RefCell<Vec<isize>> = const { RefCell::new(vec![]) };
    }

    extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let event = match msg {
            WM_LBUTTONUP => {
                let (x, y) = (lp.0 as i16, (lp.0 >> 16) as i16);
                Pointer::Click(x as f32, y as f32)
            }
            WM_MOUSEWHEEL => Pointer::Wheel((wp.0 >> 16) as i16 as i32),
            WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
            _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
        };
        POINTER.with_borrow_mut(|p| p.push(event));
        Waker::here().wake();
        LRESULT(0)
    }

    extern "system" fn on_front(
        _: HWINEVENTHOOK,
        _: u32,
        window: HWND,
        _: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        FRONT.with_borrow_mut(|f| f.push(root(window).0 as isize));
        Waker::here().wake();
    }

    fn rect(r: (f32, f32, f32, f32)) -> D2D_RECT_F {
        D2D_RECT_F {
            left: r.0,
            top: r.1,
            right: r.2,
            bottom: r.3,
        }
    }

    impl View {
        fn new(g: &Graphics, list: &[Entry], waker: Waker) -> Result<View> {
            let class = w!("orbit-switcher");
            unsafe {
                let module: HINSTANCE = GetModuleHandleW(None)?.into();
                // Fails when already done, which is fine.
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(wndproc),
                    hInstance: module,
                    hCursor: LoadCursorW(None, IDC_ARROW).unwrap_or_default(),
                    lpszClassName: class,
                    ..Default::default()
                });
                let front = GetForegroundWindow();
                let monitor = MonitorFromWindow(front, MONITOR_DEFAULTTOPRIMARY);
                let mut info = MONITORINFO {
                    cbSize: size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                let _ = GetMonitorInfoW(monitor, &mut info);
                let m = info.rcMonitor;
                let (w, h) = ((m.right - m.left).max(1), (m.bottom - m.top).max(1));
                let window = CreateWindowExW(
                    WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                    class,
                    w!("Alt+Tab"),
                    WS_POPUP,
                    m.left,
                    m.top,
                    w,
                    h,
                    None,
                    None,
                    Some(module),
                    None,
                )?;
                let parts = || -> Result<_> {
                    let swap = g
                        .dxgi
                        .GetAdapter()?
                        .GetParent::<IDXGIFactory2>()?
                        .CreateSwapChainForComposition(
                            &g.d3d,
                            &DXGI_SWAP_CHAIN_DESC1 {
                                Width: w as u32,
                                Height: h as u32,
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                SampleDesc: DXGI_SAMPLE_DESC {
                                    Count: 1,
                                    Quality: 0,
                                },
                                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                                BufferCount: 2,
                                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                                AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
                                ..Default::default()
                            },
                            None,
                        )?;
                    let options = D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW;
                    let back = g.ctx.CreateBitmapFromDxgiSurface(
                        &swap.GetBuffer::<IDXGISurface>(0)?,
                        Some(&pixels(options)),
                    )?;
                    let target = g.composition.CreateTargetForHwnd(window, true)?;
                    let visual = g.composition.CreateVisual()?;
                    visual.SetContent(&swap)?;
                    target.SetRoot(&visual)?;
                    g.composition.Commit()?;
                    Ok((swap, back, (target, visual)))
                }();
                let (swap, back, composition) = parts.inspect_err(|_| {
                    let _ = DestroyWindow(window);
                })?;
                let size = (w as f32, h as f32);
                let line = 30.0 * GetDpiForWindow(window) as f32 / 96.0;
                let cards = list
                    .iter()
                    .enumerate()
                    .map(|(i, e)| {
                        let card = card_size(e.size, (size.0 * 0.46, size.1 * 0.46));
                        let icon = g.icon(e.window, (line * 2.0) as i32);
                        // A minimised window has no picture to give.
                        let live = i < LIVE && !e.minimized;
                        Card {
                            size: card,
                            label: g.label(&e.title, icon.as_ref(), card.0, line).ok(),
                            icon,
                            capture: live
                                .then(|| Capture::start(g, e.window, waker).ok())
                                .flatten(),
                        }
                    })
                    .collect();
                Ok(View {
                    window,
                    swap,
                    back,
                    size,
                    line,
                    cards,
                    _composition: composition,
                })
            }
        }

        /// From back to front: card and place.
        fn arrange(&self, style: Style, at: f32) -> Vec<(usize, Pose)> {
            let n = self.cards.len();
            let mut all: Vec<_> = (0..n)
                .flat_map(|i| {
                    poses(style, i, n, at, self.size)
                        .into_iter()
                        .map(move |p| (i, p))
                })
                .filter(|(_, p)| p.alpha > 0.0)
                .collect();
            all.sort_by(|a, b| b.1.z.total_cmp(&a.1.z));
            all
        }

        fn at(&self, style: Style, at: f32, point: (f32, f32)) -> Option<usize> {
            self.arrange(style, at)
                .into_iter()
                .rev()
                .find(|(i, p)| {
                    let m = matrix(p, self.size);
                    p.alpha > 0.5 && touches(&m, self.cards[*i].size, point)
                })
                .map(|(i, _)| i)
        }

        fn draw(
            &mut self,
            g: &Graphics,
            style: Style,
            at: f32,
            chosen: usize,
            fade: f32,
        ) -> Result<()> {
            for card in &mut self.cards {
                if let Some(c) = &mut card.capture
                    && c.update(g).is_err()
                {
                    card.capture = None;
                }
            }
            unsafe {
                g.ctx.SetTarget(&self.back);
                g.ctx.BeginDraw();
                g.ctx.Clear(Some(&color(0x08080c, 0.62 * fade)));
                for (i, pose) in self.arrange(style, at) {
                    let card = &self.cards[i];
                    let m = matrix(&pose, self.size);
                    let m = Matrix4x4 {
                        m11: m[0][0],
                        m12: m[0][1],
                        m14: m[0][2],
                        m21: m[1][0],
                        m22: m[1][1],
                        m24: m[1][2],
                        m33: 1.0,
                        m41: m[2][0],
                        m42: m[2][1],
                        m44: m[2][2],
                        ..Default::default()
                    };
                    let draw = |b: &ID2D1Bitmap1, to: D2D_RECT_F, from: Option<&D2D_RECT_F>, a| {
                        // Smooth for a picture made much smaller, and light enough for many.
                        let mode = D2D1_INTERPOLATION_MODE_MULTI_SAMPLE_LINEAR;
                        let from = from.map(|r| r as *const _);
                        let alpha = a * pose.alpha * fade;
                        g.ctx.DrawBitmap(b, Some(&to), alpha, mode, from, Some(&m));
                    };
                    let (w, h) = (card.size.0 / 2.0, card.size.1 / 2.0);
                    if i == chosen {
                        let e = self.line * 0.1;
                        draw(&g.light, rect((-w - e, -h - e, w + e, h + e)), None, 0.9);
                    }
                    match card.capture.as_ref().and_then(|c| c.last.as_ref()) {
                        Some((_, picture, part)) => {
                            draw(picture, rect((-w, -h, w, h)), Some(part), 1.0)
                        }
                        None => {
                            draw(&g.dark, rect((-w, -h, w, h)), None, 1.0);
                            if let Some(icon) = &card.icon {
                                let s = self.line.min(w).min(h);
                                draw(icon, rect((-s, -s, s, s)), None, 1.0);
                            }
                        }
                    }
                    if let Some(label) = &card.label {
                        let top = -h - self.line * 1.2;
                        draw(label, rect((-w, top, w, top + self.line)), None, 1.0);
                    }
                }
                let done = g.ctx.EndDraw(None, None);
                g.ctx.SetTarget(None);
                done?;
                // Waits for the screen, which sets the pace of the animation.
                self.swap.Present(1, DXGI_PRESENT(0)).ok()?;
                if !IsWindowVisible(self.window).as_bool() {
                    let _ = ShowWindow(self.window, SW_SHOWNOACTIVATE);
                }
            }
            Ok(())
        }
    }

    impl Drop for View {
        fn drop(&mut self) {
            let _ = unsafe { DestroyWindow(self.window) };
        }
    }

    /// A choice going on. All pictures of windows go away with it.
    struct Choice {
        list: Vec<Entry>,
        style: Style,
        chosen: usize,
        spring: Spring,
        fade: f32,
        /// When to show it, then the time of the last picture.
        time: Instant,
        view: Option<View>,
        wheel: i32,
        /// Windows is set to show animations.
        moves: bool,
    }

    impl Choice {
        fn open(style: Style, back: bool, recent: &[isize], probe: bool) -> Option<Choice> {
            let list = windows(recent, probe);
            if list.is_empty() {
                return None;
            }
            let front = root(unsafe { GetForegroundWindow() });
            // From the desktop, the first window is the one to come back to.
            let chosen = if back {
                list.len() - 1
            } else if root(list[0].window) == front {
                1 % list.len()
            } else {
                0
            };
            let mut moves = BOOL(1);
            let _ = unsafe {
                SystemParametersInfoW(
                    SPI_GETCLIENTAREAANIMATION,
                    0,
                    Some((&raw mut moves).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            };
            let mut spring = Spring::default();
            spring.target = chosen as f32;
            Some(Choice {
                list,
                style,
                chosen,
                spring,
                fade: 0.0,
                time: Instant::now() + DELAY,
                view: None,
                wheel: 0,
                moves: moves.as_bool(),
            })
        }

        fn step(&mut self, by: i32) {
            self.chosen = step(self.chosen, by, self.list.len());
            match self.style {
                // An open row: from the last one, it comes back to the first.
                Style::Fan => self.spring.target = self.chosen as f32,
                Style::Ring | Style::Stack => self.spring.target += by as f32,
            }
        }

        fn moving(&self) -> bool {
            self.fade < 1.0 || self.spring.moving()
        }

        fn draw(&mut self, g: &Graphics, waker: Waker) -> Result<()> {
            let now = Instant::now();
            let view = match &mut self.view {
                Some(v) => v,
                None => {
                    // Opens on its choice: only later moves are shown.
                    self.spring.snap();
                    self.view.insert(View::new(g, &self.list, waker)?)
                }
            };
            let dt = now.saturating_duration_since(self.time).as_secs_f32();
            self.time = now;
            if self.moves {
                self.fade = (self.fade + dt.min(0.05) / 0.12).min(1.0);
                self.spring.step(dt);
            } else {
                self.fade = 1.0;
                self.spring.snap();
            }
            view.draw(g, self.style, self.spring.pos, self.chosen, self.fade)
        }
    }

    struct Events(HWINEVENTHOOK);

    impl Drop for Events {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }

    fn run(shared: &Shared, inbox: Receiver<Command>, probe: bool) -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let waker = Waker::here();
        let mut recent: Vec<isize> = vec![];
        let _front = Events(unsafe {
            SetWinEventHook(
                EVENT_SYSTEM_FOREGROUND,
                EVENT_SYSTEM_FOREGROUND,
                None,
                Some(on_front),
                0,
                0,
                WINEVENT_OUTOFCONTEXT,
            )
        });
        // Made in advance: it takes longer than a key press.
        let mut graphics = Graphics::new().ok();
        let mut choice: Option<Choice> = None;
        while !shared.stop.load(Relaxed) {
            let timeout = choice.as_ref().map(|c| match &c.view {
                None => c.time.saturating_duration_since(Instant::now()),
                Some(_) if c.moving() => Duration::ZERO,
                // shortcut: looks at Alt four times a second, only while choosing, in case its
                // release went to an elevated window that hides it from the hook
                Some(_) => Duration::from_millis(250),
            });
            if panel::wait(timeout).is_none() {
                break;
            }
            for id in FRONT.take() {
                used(&mut recent, id);
            }
            let mut end = None;
            for command in inbox.try_iter() {
                match command {
                    Command::Open(back) => {
                        let style = Style::ALL[shared.style.load(Relaxed) as usize % 3];
                        choice = Choice::open(style, back, &recent, probe);
                        end = None;
                    }
                    Command::Step(by) => {
                        if let Some(c) = &mut choice {
                            c.step(by);
                        }
                    }
                    // Done now: the same keys may already have opened the next choice.
                    Command::Choose => {
                        if let Some(c) = choice.take() {
                            activate(main_window(root(c.list[c.chosen].window)));
                        }
                    }
                    Command::Cancel => choice = None,
                }
            }
            if let Some(c) = &mut choice {
                for event in POINTER.take() {
                    match event {
                        Pointer::Wheel(delta) => {
                            let by = crate::logic::notches(&mut c.wheel, -delta);
                            c.step(by);
                        }
                        Pointer::Click(x, y) => {
                            let hit = c
                                .view
                                .as_ref()
                                .and_then(|v| v.at(c.style, c.spring.pos, (x, y)));
                            if let Some(i) = hit {
                                c.chosen = i;
                            }
                            // Beside the cards, it gives up.
                            end = Some(hit.is_some());
                        }
                    }
                }
                if !probe && end.is_none() {
                    if !allowed() {
                        end = Some(false);
                    } else if !pressed(VK_MENU) {
                        end = Some(true);
                    }
                }
                if end.is_none() && (c.view.is_some() || c.time <= Instant::now()) {
                    if graphics.is_none() {
                        graphics = Graphics::new().ok();
                    }
                    let drawn = match &graphics {
                        Some(g) => c.draw(g, waker),
                        None => Err(E_FAIL.into()),
                    };
                    if let Err(e) = drawn {
                        crate::log(&format!("switcher: {e}"));
                        end = Some(false);
                        // The graphics card may have started again.
                        graphics = None;
                    }
                }
            } else {
                POINTER.take();
            }
            if let (Some(chosen), Some(c)) = (end, choice.take_if(|_| end.is_some())) {
                shared.open.store(false, Relaxed);
                if chosen && !probe {
                    activate(main_window(root(c.list[c.chosen].window)));
                }
            }
        }
        if let (true, Some(c)) = (probe, &choice) {
            report(c);
        }
        Ok(())
    }

    /// For the probe: counts only, no title.
    fn report(c: &Choice) {
        let live = c.view.as_ref().map_or(0, |v| {
            let live = |c: &&Card| c.capture.as_ref().is_some_and(|c| c.last.is_some());
            v.cards.iter().filter(live).count()
        });
        crate::log(&format!(
            "switcher: {:?}, {} windows, {live} live, choice {}, animations {}",
            c.style,
            c.list.len(),
            c.chosen,
            c.moves
        ));
    }

    /// `--probe-switcher`: turns each style for 5 seconds with six windows of its own.
    /// `--probe-switcher live`: replaces Alt+Tab for 60 seconds, all styles in turn.
    pub fn probe() {
        if std::env::args().any(|a| a == "live") {
            let s = Switcher::start(Style::Ring);
            for style in Style::ALL {
                s.set(style);
                std::thread::sleep(Duration::from_secs(20));
            }
            return crate::log("switcher: live probe done");
        }
        let class = w!("orbit-probe");
        extern "system" fn plain(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
            unsafe { DefWindowProcW(h, m, w, l) }
        }
        let mut windows = vec![];
        for (i, rgb) in [
            0x5050d0u32,
            0x50b050,
            0xd08040,
            0x40b0d0,
            0xb050b0,
            0x808080,
        ]
        .into_iter()
        .enumerate()
        {
            unsafe {
                let name =
                    HSTRING::from(format!("{} {}", class.to_string().unwrap_or_default(), i));
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(plain),
                    hbrBackground: CreateSolidBrush(COLORREF(rgb)),
                    lpszClassName: windows::core::PCWSTR(name.as_ptr()),
                    ..Default::default()
                });
                let (x, y) = (100 + 60 * i as i32, 100 + 40 * i as i32);
                if let Ok(w) = CreateWindowExW(
                    WS_EX_LEFT,
                    &name,
                    &name,
                    WS_OVERLAPPEDWINDOW | WS_VISIBLE,
                    x,
                    y,
                    600 + 80 * i as i32,
                    500,
                    None,
                    None,
                    None,
                    None,
                ) {
                    windows.push(w);
                }
            }
        }
        for style in Style::ALL {
            let s = Switcher::with(style, true);
            // The messages of the windows above.
            let end = Instant::now() + Duration::from_millis(5500);
            while Instant::now() < end {
                let left = end.saturating_duration_since(Instant::now());
                if panel::wait(Some(left)).is_none() {
                    break;
                }
            }
            drop(s);
        }
        for w in windows {
            let _ = unsafe { DestroyWindow(w) };
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const VIEW: (f32, f32) = (1920.0, 1080.0);
    const CARD: (f32, f32) = (880.0, 495.0);

    fn all(style: Style, n: usize, at: f32) -> Vec<(usize, Pose)> {
        (0..n)
            .flat_map(|i| {
                poses(style, i, n, at, VIEW)
                    .into_iter()
                    .map(move |p| (i, p))
            })
            .collect()
    }

    #[test]
    fn the_chosen_card_is_in_front_and_whole() {
        for style in Style::ALL {
            for n in [1, 2, 3, 7, 40] {
                for chosen in 0..n {
                    let cards = all(style, n, chosen as f32);
                    let front = cards.iter().filter(|c| c.1.alpha > 0.0);
                    let front = front.min_by(|a, b| a.1.z.total_cmp(&b.1.z)).unwrap();
                    assert_eq!(front.0, chosen, "{style:?} {n}");
                    assert_eq!(front.1.alpha, 1.0);
                    let m = matrix(&front.1, VIEW);
                    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                        let (x, y) = project(&m, x * CARD.0 / 2.0, y * CARD.1 / 2.0);
                        assert!((0.0..VIEW.0).contains(&x), "{style:?} x {x}");
                        assert!((0.0..VIEW.1).contains(&y), "{style:?} y {y}");
                    }
                }
            }
        }
    }

    #[test]
    fn no_card_goes_behind_the_eye() {
        for style in Style::ALL {
            for n in [1, 2, 5, 60] {
                for at in 0..200 {
                    for (_, p) in all(style, n, at as f32 * 0.37 - 20.0) {
                        let m = matrix(&p, VIEW);
                        for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
                            let depth = x * CARD.0 * m[0][2] + y * CARD.1 * m[1][2] + m[2][2];
                            assert!(depth > 0.1 || p.alpha == 0.0, "{style:?} {n} {p:?}");
                        }
                    }
                }
            }
        }
    }

    /// What is seen does not jump, even when the ring closes or a card goes to the back.
    #[test]
    fn moves_are_smooth() {
        for style in Style::ALL {
            for n in [2, 3, 6] {
                for t in 0..(n * 100) {
                    let at = t as f32 / 100.0;
                    let (a, b) = (all(style, n, at), all(style, n, at + 0.01));
                    for (i, p) in a.iter().filter(|c| c.1.alpha > 0.05) {
                        let near = b.iter().any(|(j, q)| {
                            i == j
                                && (p.x - q.x).abs() + (p.y - q.y).abs() + (p.z - q.z).abs() < 60.0
                                && (p.alpha - q.alpha).abs() < 0.05
                        });
                        assert!(near, "{style:?} {n} at {at}: {p:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn two_windows_both_show_in_a_ring() {
        let back = poses(Style::Ring, 1, 2, 0.0, VIEW)[0];
        let (_, top) = project(&matrix(&back, VIEW), 0.0, -CARD.1 / 2.0);
        assert!(top > 0.0 && top < (VIEW.1 - CARD.1) / 2.0 - 50.0, "{top}");
    }

    #[test]
    fn clicks_find_the_card() {
        let flat = Pose {
            x: 100.0,
            y: 0.0,
            z: 0.0,
            yaw: 0.0,
            roll: 0.0,
            alpha: 1.0,
        };
        let m = matrix(&flat, VIEW);
        assert_eq!(project(&m, 0.0, 0.0), (1060.0, 540.0));
        assert!(touches(&m, (200.0, 100.0), (961.0, 491.0)));
        assert!(!touches(&m, (200.0, 100.0), (959.0, 540.0)));
        let turned = matrix(&Pose { yaw: 0.6, ..flat }, VIEW);
        let (right, _) = project(&turned, 100.0, 0.0);
        assert!(right < 1150.0, "a turned card is narrower");
        assert!(!touches(&turned, (200.0, 100.0), (1158.0, 540.0)));
    }

    #[test]
    fn cards_keep_the_shape_of_the_window() {
        assert_eq!(card_size((1600.0, 900.0), (800.0, 800.0)), (800.0, 450.0));
        assert_eq!(card_size((300.0, 400.0), (800.0, 800.0)), (300.0, 400.0));
        assert_eq!(card_size((0.0, -5.0), (800.0, 500.0)), (160.0, 100.0));
    }

    #[test]
    fn the_list_is_the_one_of_windows() {
        let plain = Facts {
            visible: true,
            main: true,
            ..Default::default()
        };
        assert!(listed(plain));
        let no = [
            Facts {
                visible: false,
                ..plain
            },
            Facts {
                main: false,
                ..plain
            },
            Facts {
                tool: true,
                ..plain
            },
            Facts {
                no_activate: true,
                ..plain
            },
            Facts {
                cloaked: true,
                ..plain
            },
            Facts {
                cloaked: true,
                app: true,
                ..plain
            },
        ];
        assert!(no.into_iter().all(|f| !listed(f)));
        // Asked for by the app itself.
        assert!(listed(Facts {
            app: true,
            main: false,
            no_activate: true,
            ..plain
        }));
        assert!(listed(Facts {
            cloaked: true,
            elsewhere: true,
            ..plain
        }));
    }

    #[test]
    fn the_last_one_used_comes_first() {
        let w = |id, topmost, minimized| Rank {
            id,
            topmost,
            minimized,
        };
        let ids = |list: &[Rank]| list.iter().map(|w| w.id).collect::<Vec<_>>();
        // 9 stays on top of all, but was not used.
        let mut list = [
            w(9, true, false),
            w(1, false, false),
            w(2, false, false),
            w(3, false, true),
        ];
        order(&mut list, &[]);
        assert_eq!(ids(&list), [1, 2, 9, 3]);
        let mut recent = vec![];
        for id in [2, 9, 3, 9, 77] {
            used(&mut recent, id);
        }
        assert_eq!(recent, [77, 9, 3, 2]);
        order(&mut list, &recent);
        assert_eq!(ids(&list), [9, 2, 1, 3]);
        (0..200).for_each(|i| used(&mut recent, i));
        assert_eq!(recent.len(), 64);
    }

    #[test]
    fn the_choice_goes_around() {
        assert_eq!(step(2, 1, 3), 0);
        assert_eq!(step(0, -1, 3), 2);
        assert_eq!(step(0, -7, 3), 2);
        assert_eq!(step(0, 1, 0), 0);
    }

    struct Fingers(Keyboard, Held);

    impl Fingers {
        fn new() -> Fingers {
            Fingers(Keyboard::default(), Held::default())
        }

        fn press(&mut self, key: Key, down: bool) -> (bool, Option<Command>) {
            if key == Key::Alt {
                self.1.alt = down;
            }
            let held = self.1;
            self.0.key(key, down, || held, || true)
        }
    }

    #[test]
    fn alt_tab_opens_steps_and_chooses() {
        let mut f = Fingers::new();
        assert_eq!(f.press(Key::Alt, true), (false, None));
        assert_eq!(f.press(Key::Tab, true), (true, Some(Command::Open(false))));
        assert_eq!(f.press(Key::Tab, false), (true, None));
        assert_eq!(f.press(Key::Tab, true), (true, Some(Command::Step(1))));
        f.1.shift = true;
        assert_eq!(f.press(Key::Tab, true), (true, Some(Command::Step(-1))));
        assert_eq!(f.press(Key::Next, true), (true, Some(Command::Step(1))));
        assert_eq!(f.press(Key::Alt, false), (false, Some(Command::Choose)));
        // Released after Alt: the press was kept, so other apps must not see this alone.
        assert_eq!(f.press(Key::Tab, false), (true, None));
        assert_eq!(f.press(Key::Next, false), (true, None));
        assert_eq!(
            f.press(Key::Tab, true),
            (false, None),
            "Tab alone is not ours"
        );
        assert_eq!(f.press(Key::Tab, false), (false, None));
    }

    #[test]
    fn escape_gives_up_and_alt_tab_opens_again() {
        let mut f = Fingers::new();
        f.1.shift = true;
        f.press(Key::Alt, true);
        assert_eq!(f.press(Key::Tab, true), (true, Some(Command::Open(true))));
        assert_eq!(f.press(Key::Escape, true), (true, Some(Command::Cancel)));
        assert_eq!(f.press(Key::Escape, false), (true, None));
        assert_eq!(f.press(Key::Tab, true), (true, None), "still held");
        assert_eq!(f.press(Key::Tab, false), (true, None));
        assert_eq!(
            f.press(Key::Escape, true),
            (false, None),
            "Alt+Esc is of Windows"
        );
        assert_eq!(f.press(Key::Tab, true), (true, Some(Command::Open(true))));
    }

    #[test]
    fn other_shortcuts_are_left_alone() {
        let alt = Held {
            alt: true,
            ..Default::default()
        };
        let mut k = Keyboard::default();
        let ctrl = Held { other: true, ..alt };
        assert_eq!(k.key(Key::Tab, true, || ctrl, || true), (false, None));
        assert_eq!(
            k.key(Key::Tab, true, || alt, || false),
            (false, None),
            "in a game"
        );
        assert_eq!(k.key(Key::Tab, false, || alt, || false), (false, None));
        for key in [Key::Back, Key::Next, Key::Escape, Key::Enter] {
            assert_eq!(k.key(key, true, || alt, || true), (false, None));
        }
    }

    /// Any sequence: Alt always goes through, and each app sees whole presses.
    #[test]
    fn no_key_stays_stuck() {
        let keys = [
            Key::Alt,
            Key::Tab,
            Key::Back,
            Key::Next,
            Key::Escape,
            Key::Enter,
        ];
        let mut f = Fingers::new();
        let mut seen = [false; 6];
        let mut down = [false; 6];
        let mut seed = 7u32;
        for _ in 0..20_000 {
            seed = seed.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let i = (seed >> 16) as usize % 6;
            // The screen side may close it at any time.
            if (seed >> 24).is_multiple_of(9) {
                f.0.open = false;
            }
            // A key held down repeats its press.
            down[i] = !down[i] || (seed >> 20).is_multiple_of(5);
            let (kept, _) = f.press(keys[i], down[i]);
            assert!(!(kept && keys[i] == Key::Alt));
            if !kept {
                assert!(seen[i] || down[i], "a release alone of {:?}", keys[i]);
                seen[i] = down[i];
            }
            assert!(down[i] || !seen[i], "{:?} stays down", keys[i]);
        }
    }
}
