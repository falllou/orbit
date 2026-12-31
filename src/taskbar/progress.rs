//! The work in progress of other apps, under their icon. Windows lets nobody but its own taskbar
//! read what an app tells `ITaskbarList3`, so this shows what can be known without it: a
//! percentage that a window has in its title, as Microsoft asks of progress windows, the copies
//! of Explorer, and the files that a browser is writing in the Downloads folder. A percentage is
//! only shown when an app says it.

use super::apps::App;
use std::collections::HashMap;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Progress {
    /// Something goes on, nobody says how far it is.
    Busy,
    Percent(u8),
}

/// The window of Explorer for copies, moves and deletions.
const COPY: &str = "OperationStatusWindow";

/// The first percentage in a title, and where it starts. Some languages put the sign first.
fn percent(title: &str) -> Option<(u8, usize)> {
    let sign = title.find('%')?;
    let before = title[..sign].trim_end();
    let number = |c: char| c.is_ascii_digit() || c == '.' || c == ',';
    let start = before.trim_end_matches(number).len();
    let after = title[sign + 1..].trim_start();
    let (text, start) = if start < before.len() {
        (&before[start..], start)
    } else {
        (after, sign)
    };
    let whole = text.split(|c: char| !c.is_ascii_digit()).next()?;
    let value = whole.parse().ok().filter(|v| *v <= 100)?;
    Some((value, start))
}

#[derive(Default)]
struct Seen {
    value: u8,
    /// The title without its numbers.
    words: String,
    shown: Option<Progress>,
}

/// What the titles of the windows say.
#[derive(Default)]
pub struct Titles(HashMap<isize, Seen>);

impl Titles {
    /// True when what is shown for this window changes.
    pub fn read(&mut self, window: isize, class: &str, title: &str) -> bool {
        let found = percent(title);
        let copy = class == COPY;
        let before = self.0.get(&window);
        let was = before.and_then(|s| s.shown);
        if !copy && found.is_none_or(|(value, start)| start > 0 || value == 100) {
            self.0.remove(&window);
            return was.is_some();
        }
        let value = found.map_or(0, |f| f.0);
        let words: String = title.chars().filter(|c| !c.is_ascii_digit()).collect();
        let shown = if copy {
            Some(found.map_or(Progress::Busy, |f| Progress::Percent(f.0)))
        } else {
            // "50% off today" is a page, not some work: only a number that rises counts.
            before
                .filter(|s| s.words == words && value >= s.value)
                .filter(|s| s.shown.is_some() || value > s.value)
                .map(|_| Progress::Percent(value))
        };
        let seen = Seen {
            value,
            words,
            shown,
        };
        self.0.insert(window, seen);
        shown != was
    }

    /// Forgets the windows that are gone.
    pub fn keep(&mut self, open: impl Fn(isize) -> bool) {
        self.0.retain(|window, _| open(*window));
    }

    /// `downloads` are the programs that are writing a download.
    pub fn of(&self, app: &App, downloads: &[String]) -> Option<Progress> {
        let shown = |w: &super::apps::Window| self.0.get(&w.handle)?.shown;
        let all = || app.windows.iter().filter_map(shown);
        let percents = all().filter_map(|p| match p {
            Progress::Percent(value) => Some(value),
            Progress::Busy => None,
        });
        // The one that ends last.
        if let Some(value) = percents.min() {
            return Some(Progress::Percent(value));
        }
        let writes = |w: &super::apps::Window| {
            let exe = w.app.exe.as_deref();
            exe.is_some_and(|exe| downloads.iter().any(|d| d.eq_ignore_ascii_case(exe)))
        };
        (all().next().is_some() || app.windows.iter().any(writes)).then_some(Progress::Busy)
    }
}

/// Does a browser give this name to a file it has not finished? Chromium, Firefox and Opera.
fn unfinished(name: &str) -> bool {
    let end = name.rsplit_once('.').map_or("", |n| n.1);
    ["crdownload", "part", "opdownload"]
        .iter()
        .any(|e| end.eq_ignore_ascii_case(e))
}

#[cfg(windows)]
pub use win::{Downloads, follow, heard, look, of, probe};

#[cfg(windows)]
mod win {
    use super::super::apps::Window;
    use super::super::{Settings, Taskbar, shell, shrink};
    use super::*;
    use std::cell::RefCell;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::{Path, PathBuf};
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::*;
    use windows::Win32::System::RestartManager::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{HSTRING, Interface, PCSTR, PCWSTR, PWSTR, Result, s, w};

    thread_local! {
        /// `None` while this is off.
        static TITLES: RefCell<Option<Titles>> = const { RefCell::new(None) };
    }
    /// How many times the titles changed something, for the probe.
    static CHANGES: AtomicU32 = AtomicU32::new(0);

    /// From now on, for the bar of this thread.
    pub fn follow() {
        TITLES.set(Some(Titles::default()));
    }

    /// Windows says that this title changed. True when there is something new to draw.
    pub fn heard(window: isize) -> bool {
        if TITLES.with_borrow(Option::is_none) {
            return false;
        }
        let window_ = shell::handle(window);
        let (class, title) = (shell::class(window_), shell::title(window_));
        let changed =
            TITLES.with_borrow_mut(|t| t.as_mut().is_some_and(|t| t.read(window, &class, &title)));
        CHANGES.fetch_add(changed as u32, Ordering::Relaxed);
        changed
    }

    /// The windows as they are now: those that opened before the bar did, and those that closed.
    pub fn look(windows: &[Window]) {
        if TITLES.with_borrow(Option::is_none) {
            return;
        }
        for window in windows {
            heard(window.handle);
        }
        TITLES.with_borrow_mut(|t| {
            if let Some(titles) = t {
                titles.keep(|w| windows.iter().any(|o| o.handle == w));
            }
        });
    }

    pub fn of(app: &App, downloads: &[String]) -> Option<Progress> {
        TITLES.with_borrow(|t| t.as_ref()?.of(app, downloads))
    }

    /// Watches the Downloads folder until this is dropped.
    // shortcut: a browser that saves elsewhere is not seen, until the folder can be chosen
    pub struct Downloads(OwnedHandle);

    impl Downloads {
        /// `tell` gets the programs that are writing a download, at each change.
        pub fn start(tell: impl Fn(Vec<String>) + Send + 'static) -> Result<Downloads> {
            let stop = unsafe { CreateEventW(None, true, false, None)? };
            // SAFETY: the event was just made, and nobody else closes it.
            let stop = unsafe { OwnedHandle::from_raw_handle(stop.0) };
            let theirs = stop.try_clone()?;
            std::thread::spawn(move || {
                let done = folder().and_then(|f| watch(&f, HANDLE(theirs.as_raw_handle()), tell));
                if let Err(e) = done {
                    crate::log(&format!("taskbar, downloads: {}", e.code()));
                }
            });
            Ok(Downloads(stop))
        }
    }

    impl Drop for Downloads {
        fn drop(&mut self) {
            // Not waited for: a folder on a network that hangs would keep the taskbar of Windows away.
            let _ = unsafe { SetEvent(HANDLE(self.0.as_raw_handle())) };
        }
    }

    fn folder() -> Result<PathBuf> {
        unsafe {
            let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None)?;
            let folder = HSTRING::from_wide(path.as_wide());
            CoTaskMemFree(Some(path.0.cast()));
            Ok(PathBuf::from(folder.to_os_string()))
        }
    }

    fn watch(folder: &Path, stop: HANDLE, tell: impl Fn(Vec<String>)) -> Result<()> {
        /// A browser closes its file, renames it and opens it again.
        const SETTLE_MS: u32 = 1000;
        /// Only during a download: one that fails leaves its file, and Windows says nothing.
        const AGAIN_MS: u32 = 10_000;
        let name = HSTRING::from(folder);
        // Names only: Windows does not wake this for each piece that is written.
        let filter = FILE_NOTIFY_CHANGE_FILE_NAME;
        let change = unsafe { FindFirstChangeNotificationW(&name, false, filter)? };
        let mut told = Vec::new();
        let result = loop {
            let now = writers(folder);
            if now != told {
                told = now;
                tell(told.clone());
            }
            let wait = if told.is_empty() { INFINITE } else { AGAIN_MS };
            let woken = unsafe { WaitForMultipleObjects(&[stop, change], false, wait) };
            if woken == WAIT_OBJECT_0 {
                break Ok(());
            } else if woken.0 == WAIT_OBJECT_0.0 + 1 {
                if unsafe { WaitForSingleObject(stop, SETTLE_MS) } == WAIT_OBJECT_0 {
                    break Ok(());
                }
                // Before the folder is read: what changes meanwhile is told again.
                if let Err(e) = unsafe { FindNextChangeNotification(change) } {
                    break Err(e);
                }
            } else if woken != WAIT_TIMEOUT {
                break Err(windows::core::Error::from_thread());
            }
        };
        let _ = unsafe { FindCloseChangeNotification(change) };
        result
    }

    /// The programs that hold an unfinished download. One left by a browser that failed has none.
    fn writers(folder: &Path) -> Vec<String> {
        const MOST: usize = 16;
        let files: Vec<HSTRING> = std::fs::read_dir(folder)
            .into_iter()
            .flatten()
            .flatten()
            .filter(|f| f.file_name().to_str().is_some_and(unfinished))
            .take(MOST)
            .map(|f| HSTRING::from(f.path().as_path()))
            .collect();
        if files.is_empty() {
            return Vec::new();
        }
        let mut all: Vec<String> = holders(&files)
            .into_iter()
            .filter_map(|process| shell::program(process, false))
            .collect();
        all.sort();
        all.dedup();
        all
    }

    /// Asks Windows which processes have these files open. Opening them here to find out could
    /// get in the way of the browser.
    fn holders(files: &[HSTRING]) -> Vec<u32> {
        type Start = unsafe extern "system" fn(*mut u32, u32, PWSTR) -> u32;
        type Register = unsafe extern "system" fn(
            u32,
            u32,
            *const PCWSTR,
            u32,
            *const RM_UNIQUE_PROCESS,
            u32,
            *const PCWSTR,
        ) -> u32;
        type List = unsafe extern "system" fn(
            u32,
            *mut u32,
            *mut u32,
            *mut RM_PROCESS_INFO,
            *mut u32,
        ) -> u32;
        type End = unsafe extern "system" fn(u32) -> u32;
        const MOST: usize = 16;
        unsafe {
            // Loaded for this only: linked, it would be in memory with the bar off too.
            let from = LOAD_LIBRARY_SEARCH_SYSTEM32;
            let Ok(library) = LoadLibraryExW(w!("rstrtmgr.dll"), None, from) else {
                return Vec::new();
            };
            let find = |name: PCSTR| GetProcAddress(library, name);
            let mut found = Vec::new();
            if let (Some(start), Some(register), Some(list), Some(end)) = (
                find(s!("RmStartSession")),
                find(s!("RmRegisterResources")),
                find(s!("RmGetList")),
                find(s!("RmEndSession")),
            ) {
                // SAFETY: the types of the public RestartManager.h.
                let start: Start = std::mem::transmute(start);
                let register: Register = std::mem::transmute(register);
                let list: List = std::mem::transmute(list);
                let end: End = std::mem::transmute(end);
                let mut session = 0;
                let mut key = [0u16; CCH_RM_SESSION_KEY as usize + 1];
                if start(&mut session, 0, PWSTR(key.as_mut_ptr())) == 0 {
                    let names: Vec<PCWSTR> = files.iter().map(|f| PCWSTR(f.as_ptr())).collect();
                    let (none, no_name) = (std::ptr::null(), std::ptr::null());
                    let count = names.len() as u32;
                    let done = register(session, count, names.as_ptr(), 0, none, 0, no_name);
                    let mut all: Vec<RM_PROCESS_INFO> = vec![std::mem::zeroed(); MOST];
                    let (mut needed, mut n, mut reboot) = (0, MOST as u32, 0);
                    if done == 0
                        && list(session, &mut needed, &mut n, all.as_mut_ptr(), &mut reboot) == 0
                    {
                        let all = all.iter().take(n as usize);
                        found.extend(all.map(|p| p.Process.dwProcessId));
                    }
                    end(session);
                }
            }
            let _ = FreeLibrary(library);
            found
        }
    }

    // ---- The probe ----

    /// How many progress bars a screen reader finds in the taskbar of Windows, and those at 40 %.
    fn seen_by_reader() -> Result<(i32, usize)> {
        unsafe {
            let reader: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let trays = super::super::guard::trays();
            let tray = reader.ElementFromHandle(*trays.first().ok_or(E_FAIL)?)?;
            let cache = reader.CreateCacheRequest()?;
            cache.SetTreeFilter(&reader.RawViewCondition()?)?;
            let all = reader.CreateTrueCondition()?;
            let all = tray.FindAllBuildCache(TreeScope_Descendants, &all, &cache)?;
            let (mut bars, mut ours) = (0, 0);
            for i in 0..all.Length()? {
                let element = all.GetElement(i)?;
                if element.CurrentControlType()? != UIA_ProgressBarControlTypeId {
                    continue;
                }
                bars += 1;
                let value = element
                    .GetCurrentPattern(UIA_RangeValuePatternId)
                    .and_then(|p| p.cast::<IUIAutomationRangeValuePattern>())
                    .and_then(|p| p.CurrentValue());
                ours +=
                    value.is_ok_and(|v| (v - 40.0).abs() < 0.5 || (v - 0.4).abs() < 0.005) as usize;
            }
            Ok((bars, ours))
        }
    }

    extern "system" fn on_message(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        unsafe { DefWindowProcW(window, msg, wp, lp) }
    }

    fn pump(time: Duration) {
        let end = Instant::now() + time;
        while Instant::now() < end {
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                unsafe { DispatchMessageW(&msg) };
            }
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    /// `--probe-progress`: a window of our own says it is at 40 %, to know whether this Windows
    /// lets a screen reader find it; then the bar for some seconds, with a title that counts and a
    /// window that goes to its icon and back three times. To be looked at. The settings of the user
    /// are neither read nor changed, and the log has only counts.
    pub fn probe() {
        let log = |line: String| crate::log(&format!("progress probe: {line}"));
        if super::super::guard::shown() != Some(true) {
            return log("the taskbar of Windows is not there, or already replaced".into());
        }
        if let Err(e) = try_probe(log) {
            log(format!("{e}"));
        }
    }

    fn try_probe(log: impl Fn(String)) -> Result<()> {
        let second = Duration::from_secs(1);
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            let class = w!("orbit-probe");
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(on_message),
                hInstance: module,
                hbrBackground: windows::Win32::Graphics::Gdi::HBRUSH(6 as _),
                lpszClassName: class,
                ..Default::default()
            });
            let style = WS_OVERLAPPEDWINDOW | WS_VISIBLE;
            let ex = WINDOW_EX_STYLE(0);
            let title = w!("ORBIT");
            let window = CreateWindowExW(
                ex,
                class,
                title,
                style,
                200,
                200,
                900,
                600,
                None,
                None,
                Some(module),
                None,
            )?;
            pump(second);
            let list: ITaskbarList3 = CoCreateInstance(&TaskbarList, None, CLSCTX_INPROC_SERVER)?;
            list.HrInit()?;
            list.SetProgressValue(window, 40, 100)?;
            pump(2 * second);
            log(format!(
                "taskbar shown, progress bars and ours: {:?}",
                seen_by_reader()
            ));

            let settings = Settings {
                on: true,
                hide: false,
                win_key: false,
                progress: true,
                shrink: true,
                ..Default::default()
            };
            let bar = Taskbar::start_with(settings, false)?;
            pump(3 * second);
            log(format!("taskbar hidden, the same: {:?}", seen_by_reader()));
            for value in (10..=90).step_by(20) {
                SetWindowTextW(window, &HSTRING::from(format!("{value}% Test")))?;
                pump(second);
            }
            // The first title only gives the number to start from.
            let changes = CHANGES.load(Ordering::Relaxed);
            log(format!("titles: {changes} changes, 4 expected"));
            for _ in 0..3 {
                let _ = ShowWindowAsync(window, SW_MINIMIZE);
                pump(second);
                let _ = ShowWindowAsync(window, SW_RESTORE);
                pump(second);
            }
            log(format!(
                "places given to Windows: {}, 3 or more expected",
                shrink::answered()
            ));
            drop(bar);

            let folder = std::env::temp_dir().join(format!("orbit-probe-{}", std::process::id()));
            std::fs::create_dir_all(&folder)?;
            let file = std::fs::File::create(folder.join("test.part"));
            let during = writers(&folder).len();
            drop(file);
            let after = writers(&folder).len();
            let _ = std::fs::remove_dir_all(&folder);
            log(format!(
                "a file being written, then left: {during} and {after}, 1 and 0 expected"
            ));
            let _ = DestroyWindow(window);
        }
        let done = super::super::guard::finished(10 * second);
        log(format!(
            "guard ended {done}, taskbar shown {:?}",
            super::super::guard::shown()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::super::apps::{Identity, Window};
    use super::*;

    #[test]
    fn percentages() {
        assert_eq!(percent("66% Complete"), Some((66, 0)));
        assert_eq!(percent("45\u{a0}% terminé"), Some((45, 0)));
        assert_eq!(percent("66,7 % x"), Some((66, 0)));
        assert_eq!(percent("En pause - 12% x"), Some((12, 11)));
        assert_eq!(percent("%37 tamam"), Some((37, 0)));
        for none in ["", "%", "x %", "é%é", "900% x", "99999999999% x", ".% x"] {
            assert_eq!(percent(none), None, "{none}");
        }
    }

    #[test]
    fn only_work_that_goes_on_is_shown() {
        let mut titles = Titles::default();
        // A page, a zoom, and a value that falls.
        assert!(!titles.read(1, "x", "50% off today"));
        assert!(!titles.read(1, "x", "50% off today"));
        assert!(!titles.read(2, "x", "photo.png 50%"));
        assert!(!titles.read(2, "x", "photo.png 67%"));
        assert!(!titles.read(3, "x", "50% left"));
        assert!(!titles.read(3, "x", "49% left"));
        assert!(titles.0.values().all(|s| s.shown.is_none()));

        assert!(!titles.read(4, "x", "8% Extracting 00:12"));
        assert!(titles.read(4, "x", "9% Extracting 00:11"));
        assert!(!titles.read(4, "x", "9% Extracting 00:10"));
        assert_eq!(titles.0[&4].shown, Some(Progress::Percent(9)));
        assert!(titles.read(4, "x", "100% Extracting 00:00"));

        assert!(titles.read(5, COPY, "Preparing"));
        assert_eq!(titles.0[&5].shown, Some(Progress::Busy));
        assert!(titles.read(5, COPY, "Paused - 3% complete"));
        assert_eq!(titles.0[&5].shown, Some(Progress::Percent(3)));
        titles.keep(|w| w != 5);
        assert!(!titles.0.contains_key(&5));
    }

    #[test]
    fn an_app_shows_the_slowest_of_its_windows() {
        let window = |handle| Window {
            handle,
            title: String::new(),
            app: Identity {
                id: None,
                exe: Some(r"C:\Web.exe".into()),
            },
            minimized: false,
        };
        let app = App {
            key: "web".into(),
            pin: None,
            windows: vec![window(1), window(2)],
        };
        let mut titles = Titles::default();
        let writes = [r"c:\web.exe".to_string()];
        assert_eq!(titles.of(&app, &[]), None);
        assert_eq!(titles.of(&app, &writes), Some(Progress::Busy));
        titles.read(1, COPY, "70% complete");
        titles.read(2, COPY, "20% complete");
        assert_eq!(titles.of(&app, &writes), Some(Progress::Percent(20)));
    }

    #[test]
    fn unfinished_files() {
        assert!(unfinished("a.zip.crdownload") && unfinished("b.PART"));
        assert!(!unfinished("part") && !unfinished("a.part.rar") && !unfinished(""));
    }
}
