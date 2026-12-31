//! Gives the taskbar of Windows back, whatever happens to the island.
//!
//! Before anything is hidden, the island starts a second process of itself, the guard, which
//! notes how things were in %APPDATA%\ilot\taskbar-before.json. The two are tied by pipes: when
//! the island ends, for any reason, Windows closes its end, and the guard puts everything back.
//! When the guard ends first, the island hears it the same way and gives the taskbar up.
//! If both are killed, the next start of either one, or `orbit.exe --restore-taskbar`, reads the
//! file. Nothing of Explorer is stopped or changed: its taskbar is hidden, and asked to hide
//! itself so that it reserves no room.

use crate::json::{Json, object, parse_json};

/// Left, top, right, bottom.
type Area = [i32; 4];

/// How the taskbar was before the island hid it.
#[derive(Clone, Debug, PartialEq)]
pub struct Before {
    /// Bits of `ABM_GETSTATE`: whether it hides itself.
    pub state: u32,
    /// Each screen, and the part of it that windows may fill.
    pub screens: Vec<(Area, Area)>,
}

impl Before {
    fn write(&self) -> String {
        let area = |a: &Area| Json::Array(a.iter().map(|n| Json::Number(*n as f64)).collect());
        let screens = self
            .screens
            .iter()
            .map(|(all, work)| object([("all", area(all)), ("work", area(work))]));
        object([
            ("state", Json::Number(self.state as f64)),
            ("screens", Json::Array(screens.collect())),
        ])
        .to_string()
    }

    fn read(bytes: &[u8]) -> Option<Before> {
        let json = parse_json(bytes)?;
        let area = |s: &Json, key| -> Option<Area> {
            let list = s.list(key).iter().map(|n| match n {
                Json::Number(n) if n.abs() < 1e6 => Some(*n as i32),
                _ => None,
            });
            list.collect::<Option<Vec<i32>>>()?.try_into().ok()
        };
        // Only the two bits that exist.
        let state = json.number("state")? as u32 & 3;
        let screens = json.list("screens").iter().take(16);
        Some(Before {
            state,
            screens: screens
                .filter_map(|s| Some((area(s, "all")?, area(s, "work")?)))
                .collect(),
        })
    }

    /// Screens that are still the same, but where windows may fill another part than before.
    fn work_to_fix(&self, now: &Before) -> Vec<Area> {
        let differs = |(all, work): &&(Area, Area)| {
            let mut same = now.screens.iter().filter(|s| s.0 == *all);
            same.any(|s| s.1 != *work)
        };
        self.screens.iter().filter(differs).map(|s| s.1).collect()
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::{store, windows_search, windows_start};
    use std::io::{BufRead, BufReader, Read, Write};
    use std::os::windows::process::CommandExt;
    use std::path::PathBuf;
    use std::process::{ChildStdin, Command, Stdio};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, PCWSTR, Result, w};

    const ARGUMENT: &str = "--guard-taskbar";
    const RESTORE: &str = "--restore-taskbar";
    /// The guard is no longer a child of the island: ending the tree of the island leaves it.
    const ALONE: &str = "alone";
    const FILE: &str = "taskbar-before.json";
    /// Said by the guard, one per line.
    const READY: &str = "ready";
    const ENDING: &str = "ending";
    const GOING_ON: &str = "going on";
    /// Said by the island before it closes its pipe, when it cleaned up behind itself.
    const CLEAN: u8 = b'.';

    fn file() -> Option<PathBuf> {
        store::path(FILE)
    }

    fn saved() -> Option<Before> {
        Before::read(&std::fs::read(file()?).ok()?)
    }

    fn save(before: &Before) -> std::io::Result<()> {
        let path = file().ok_or_else(|| std::io::Error::other("no APPDATA"))?;
        store::replace_file(&path, before.write().as_bytes())
    }

    fn forget() {
        if let Some(path) = file() {
            let _ = std::fs::remove_file(path);
        }
    }

    fn data() -> APPBARDATA {
        APPBARDATA {
            cbSize: size_of::<APPBARDATA>() as u32,
            hWnd: trays().first().copied().unwrap_or_default(),
            ..Default::default()
        }
    }

    fn state() -> u32 {
        let known = ABS_AUTOHIDE | ABS_ALWAYSONTOP;
        unsafe { SHAppBarMessage(ABM_GETSTATE, &mut data()) as u32 & known }
    }

    fn set_state(state: u32) {
        let mut data = APPBARDATA {
            lParam: LPARAM(state as isize),
            ..data()
        };
        unsafe { SHAppBarMessage(ABM_SETSTATE, &mut data) };
    }

    /// The taskbars of Explorer, one per screen. Other apps may use the same names.
    pub fn trays() -> Vec<HWND> {
        let owner = |window| {
            let mut process = 0;
            unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
            process
        };
        let explorer = owner(unsafe { GetShellWindow() });
        let mut all = Vec::new();
        for class in [w!("Shell_TrayWnd"), w!("Shell_SecondaryTrayWnd")] {
            let mut last = None;
            while let Ok(window) = unsafe { FindWindowExW(None, last, class, None) } {
                if explorer != 0 && owner(window) == explorer {
                    all.push(window);
                }
                last = Some(window);
            }
        }
        all
    }

    pub fn now() -> Before {
        extern "system" fn each(monitor: HMONITOR, _: HDC, _: *mut RECT, list: LPARAM) -> BOOL {
            // SAFETY: the list below, for the time of the call.
            let list = unsafe { &mut *(list.0 as *mut Vec<(Area, Area)>) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let area = |r: RECT| [r.left, r.top, r.right, r.bottom];
            if unsafe { GetMonitorInfoW(monitor, &mut info) }.as_bool() {
                list.push((area(info.rcMonitor), area(info.rcWork)));
            }
            true.into()
        }
        let mut screens: Vec<(Area, Area)> = Vec::new();
        let list = LPARAM(&raw mut screens as isize);
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), list) };
        Before {
            state: state(),
            screens,
        }
    }

    /// Are all the taskbars of Explorer on the screen? `None` when there is none.
    pub fn shown() -> Option<bool> {
        let trays = trays();
        let shown = |t: &HWND| unsafe { IsWindowVisible(*t) }.as_bool();
        (!trays.is_empty()).then(|| trays.iter().all(shown))
    }

    /// Hides the taskbars. Only while a `Guard` lives.
    pub fn hide() {
        let state = state();
        // Hidden but not hiding itself, it would still keep its room.
        if state & ABS_AUTOHIDE == 0 {
            set_state(state | ABS_AUTOHIDE);
        }
        show(false);
    }

    /// Explorer may be slow or stuck: nobody waits for it here.
    pub fn show(on: bool) {
        for tray in trays() {
            let _ = unsafe { ShowWindowAsync(tray, if on { SW_SHOWNA } else { SW_HIDE }) };
        }
    }

    /// False when Explorer has no taskbar now. `fix` also undoes the room a dead bar left.
    fn restore(before: Option<&Before>, fix: bool) -> bool {
        if trays().is_empty() {
            return false;
        }
        if let Some(before) = before
            && state() != before.state
        {
            set_state(before.state);
        }
        show(true);
        let Some(before) = before.filter(|_| fix) else {
            return true;
        };
        let settled = || {
            let end = Instant::now() + Duration::from_secs(2);
            while Instant::now() < end {
                if shown() == Some(true) && before.work_to_fix(&now()).is_empty() {
                    return true;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            false
        };
        if !settled() {
            for work in before.work_to_fix(&now()) {
                let [left, top, right, bottom] = work;
                let mut r = RECT {
                    left,
                    top,
                    right,
                    bottom,
                };
                // For this session only: nothing is written in the settings of the user.
                let _ = unsafe {
                    SystemParametersInfoW(
                        SPI_SETWORKAREA,
                        0,
                        Some((&raw mut r).cast()),
                        SPIF_SENDCHANGE,
                    )
                };
            }
        }
        true
    }

    /// Held by the one that may change the taskbar. Another guard may be about to end.
    fn alone(patience: Duration) -> bool {
        unsafe {
            let Ok(mutex) = CreateMutexW(None, false, w!("Local\\ilot-taskbar-guard")) else {
                return false;
            };
            let state = WaitForSingleObject(mutex, patience.as_millis() as u32);
            // Never closed: held until the process ends. Abandoned: the previous one was killed.
            state == WAIT_OBJECT_0 || state == WAIT_ABANDONED
        }
    }

    /// To be made before the taskbar is hidden, and kept as long as it is.
    pub struct Guard {
        pipe: Option<ChildStdin>,
        clean: bool,
    }

    #[derive(Clone, Copy, Debug, PartialEq)]
    pub enum Event {
        /// The session may end: the taskbar is back, leave it so.
        Ending,
        /// The session goes on.
        GoingOn,
        /// The guard is dead: nobody would give the taskbar back.
        Dead,
    }

    impl Guard {
        /// Returns once the guard has noted how things are. `tell` runs on another thread.
        pub fn start(tell: impl Fn(Event) + Send + 'static) -> std::io::Result<Guard> {
            let mut child = Command::new(std::env::current_exe()?)
                .arg(ARGUMENT)
                .stdin(Stdio::piped())
                .stdout(Stdio::piped())
                .spawn()?;
            let pipe = child.stdin.take();
            let answers = child.stdout.take().map(BufReader::new);
            // Only starts the guard, then ends.
            child.wait()?;
            let mut lines = answers.into_iter().flat_map(|a| a.lines());
            match lines.next() {
                Some(Ok(line)) if line == READY => {}
                Some(Ok(line)) => return Err(std::io::Error::other(line)),
                _ => return Err(std::io::Error::other("the guard did not start")),
            }
            std::thread::spawn(move || {
                for line in lines.map_while(std::result::Result::ok) {
                    match line.as_str() {
                        ENDING => tell(Event::Ending),
                        GOING_ON => tell(Event::GoingOn),
                        _ => {}
                    }
                }
                tell(Event::Dead);
            });
            Ok(Guard { pipe, clean: false })
        }

        /// The bars are gone and gave their room back. Dropping it then restores the taskbar.
        pub fn cleaned(&mut self) {
            self.clean = true;
        }
    }

    impl Drop for Guard {
        fn drop(&mut self) {
            if let Some(mut pipe) = self.pipe.take()
                && self.clean
            {
                let _ = pipe.write_all(&[CLEAN]);
            }
        }
    }

    /// Waits until no guard is at work. False when one still is after `patience`.
    pub fn finished(patience: Duration) -> bool {
        // On a thread that ends, which lets the mutex go.
        std::thread::spawn(move || alone(patience))
            .join()
            .unwrap_or(false)
    }

    /// To be called when the island starts, bar or not: puts back what a killed one left.
    pub fn recover() {
        if file().is_some_and(|f| f.exists()) {
            std::thread::spawn(|| {
                if alone(Duration::ZERO)
                    && let Some(before) = saved()
                    && restore(Some(&before), true)
                {
                    forget();
                }
                windows_start::bring_all_back();
            });
        }
    }

    /// The work of `orbit.exe --guard-taskbar` and `orbit.exe --restore-taskbar`.
    pub fn command_line() -> Option<i32> {
        let mut args = std::env::args_os().skip(1);
        let first = args.next()?;
        if first == RESTORE {
            return Some(restore_now());
        }
        if first != ARGUMENT {
            return None;
        }
        if args.next().is_some_and(|a| a == ALONE) {
            return Some(guard());
        }
        let start = |flags: PROCESS_CREATION_FLAGS| {
            let exe = std::env::current_exe()?;
            let mut command = Command::new(exe);
            command.args([ARGUMENT, ALONE]).creation_flags(flags.0);
            command.spawn()
        };
        // Outside of the job of the island, which may end with all it holds. Not always allowed.
        let started =
            start(CREATE_BREAKAWAY_FROM_JOB).or_else(|_| start(PROCESS_CREATION_FLAGS(0)));
        Some(started.is_err() as i32)
    }

    /// Posted when the island closed its pipe.
    const ISLAND_ENDED: u32 = WM_APP + 1;
    static CLEANED: AtomicBool = AtomicBool::new(false);
    /// The island ended, and the taskbar is not back yet.
    static WAITING: AtomicBool = AtomicBool::new(false);

    fn say(line: &str) {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }

    fn guard() -> i32 {
        // Told before other apps, Explorer included, that the session ends.
        const NO_RETRY: u32 = 1;
        let _ = unsafe { SetProcessShutdownParameters(0x3ff, NO_RETRY) };
        if !alone(Duration::from_secs(5)) {
            say("another taskbar is already on");
            return 1;
        }
        // What is there now is not how it was, if the last one was killed.
        let before = saved().unwrap_or_else(now);
        if let Err(e) = save(&before) {
            say(&format!("not saved: {e}"));
            return 1;
        }
        let window = match listener() {
            Ok(window) => window,
            Err(e) => {
                say(&format!("no window: {e}"));
                return 1;
            }
        };
        let target = window.0 as isize;
        std::thread::spawn(move || {
            let mut last = Vec::new();
            let _ = std::io::stdin().take(64).read_to_end(&mut last);
            CLEANED.store(last == [CLEAN], Ordering::Relaxed);
            let window = HWND(target as *mut _);
            let _ = unsafe { PostMessageW(Some(window), ISLAND_ENDED, WPARAM(0), LPARAM(0)) };
        });
        say(READY);
        turn_programs_off();
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            unsafe { DispatchMessageW(&msg) };
        }
        0
    }

    /// Done here and not by the island, so that nothing is under way when the island dies.
    fn turn_programs_off() {
        let settings = crate::taskbar::Settings::load();
        if settings.on && settings.win_key && settings.no_start {
            windows_start::START.turn_off();
        }
        windows_search::turn_off_again();
    }

    fn created() -> u32 {
        static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) })
    }

    /// Hears the end of the session, and Explorer starting again.
    fn listener() -> Result<HWND> {
        let class = w!("ilot-taskbar-guard");
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: module,
                lpszClassName: class,
                ..Default::default()
            });
            CreateWindowExW(
                WS_EX_TOOLWINDOW,
                class,
                PCWSTR::null(),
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

    extern "system" fn on_message(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            ISLAND_ENDED | WM_TIMER => unsafe {
                let _ = KillTimer(Some(window), 1);
                WAITING.store(true, Ordering::Relaxed);
                windows_start::bring_all_back();
                let before = saved();
                if restore(before.as_ref(), !CLEANED.load(Ordering::Relaxed)) {
                    forget();
                    PostQuitMessage(0);
                }
                // Otherwise Explorer is not there: it tells when it is.
            },
            WM_QUERYENDSESSION => {
                say(ENDING);
                restore(saved().as_ref(), false);
                return LRESULT(1);
            }
            WM_ENDSESSION if wp.0 != 0 => {
                if restore(saved().as_ref(), false) {
                    forget();
                }
                windows_start::bring_all_back();
            }
            WM_ENDSESSION => say(GOING_ON),
            // Its taskbar needs a moment to be whole.
            _ if msg == created() && WAITING.load(Ordering::Relaxed) => {
                unsafe { SetTimer(Some(window), 1, 1000, None) };
            }
            _ => return unsafe { DefWindowProcW(window, msg, wp, lp) },
        }
        LRESULT(0)
    }

    /// Asks a running island to give the taskbar up: see `restore_now`.
    pub fn give_up_message() -> u32 {
        static ID: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
        *ID.get_or_init(|| unsafe { RegisterWindowMessageW(w!("ilot-restore-taskbar")) })
    }

    /// By hand, when something went wrong: also turns the bar of the island off.
    fn restore_now() -> i32 {
        crate::taskbar::Settings::turn_off();
        let asked = give_up_message();
        let _ = unsafe { PostMessageW(Some(HWND_BROADCAST), asked, WPARAM(0), LPARAM(0)) };
        // An island that answers has the taskbar restored by its guard.
        std::thread::sleep(Duration::from_millis(300));
        alone(Duration::from_secs(5));
        windows_start::bring_all_back();
        let done = restore(saved().as_ref(), true);
        if done {
            forget();
        }
        let french = crate::taskbar::french();
        let text = match (done, french) {
            (true, true) => "La barre des tâches de Windows est de retour.",
            (true, false) => "The Windows taskbar is back.",
            (false, true) => {
                "L'Explorateur Windows ne tourne pas : relance explorer.exe, puis cette commande."
            }
            (false, false) => {
                "Windows Explorer is not running: start explorer.exe, then this command again."
            }
        };
        // An app with windows has no console of its own.
        let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
        let _ = writeln!(std::io::stderr(), "\n{text}");
        !done as i32
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Area = [0, 0, 1920, 1080];
    const LEFT: Area = [-1280, 0, 0, 1024];

    fn before() -> Before {
        Before {
            state: 2,
            screens: vec![(SCREEN, [0, 0, 1920, 1032]), (LEFT, [-1280, 0, 0, 976])],
        }
    }

    #[test]
    fn the_file_reads_back() {
        let b = before();
        assert_eq!(Before::read(b.write().as_bytes()), Some(b));
        assert_eq!(Before::read(b""), None);
        assert_eq!(Before::read(b"{}"), None, "nothing to restore from");
        let odd = br#"{"state":255,"screens":[{"all":[1,2,3],"work":[1,2,3,4]},{"all":[0,0,1e9,1],
            "work":[0,0,1,1]},{"all":[0,0,1,"1"],"work":[0,0,1,1]},4]}"#;
        let odd = Before::read(odd).unwrap();
        assert_eq!((odd.state, odd.screens.len()), (3, 0));
    }

    #[test]
    fn only_screens_still_there_are_fixed() {
        let b = before();
        assert!(b.work_to_fix(&b).is_empty());
        let mut now = b.clone();
        now.screens[0].1 = [0, 0, 1920, 984];
        assert_eq!(b.work_to_fix(&now), [[0, 0, 1920, 1032]]);
        // Another resolution since: the old room would be wrong.
        now.screens[0].0 = [0, 0, 1280, 720];
        assert!(b.work_to_fix(&now).is_empty());
        now.screens.clear();
        assert!(b.work_to_fix(&now).is_empty());
    }
}
