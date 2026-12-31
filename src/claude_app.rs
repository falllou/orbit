//! The cloud sessions of Claude, as the sidebar of Claude Desktop shows them: which project or
//! session works, waits for the user or is done.
//!
//! Their hooks run elsewhere, and nothing documented lists them on the PC. What the app shows on
//! the screen is read through UI Automation, as a screen reader does: no key, no account, no
//! network. Only the names, links and states of the sidebar are kept, never a discussion.
//!
//! Nothing is read while Claude Desktop has no window: Windows tells when one comes to the front.
// shortcut: only the states of the sidebar in French and in English are known, add the words of
// other languages when someone uses them

use crate::agents::State;

const LINK: &str = "https://claude.ai/code/";
/// Names and links read in a window, and sessions kept.
const MOST: usize = 600;
const MOST_SESSIONS: usize = 40;

#[derive(Clone, Debug, PartialEq)]
pub struct Session {
    /// The end of its link, after `LINK`.
    pub id: String,
    pub title: String,
    /// `None` when the app says nothing: it is not at work.
    pub state: Option<State>,
    /// The words of the app for this state.
    pub says: String,
}

/// The page of a session, by its id.
pub fn link(id: &str) -> String {
    format!("{LINK}{id}")
}

/// What the sidebar adds after the name of a session.
fn state(words: &str) -> Option<State> {
    let words = words.to_lowercase();
    let has = |all: &[&str]| all.iter().any(|w| words.contains(w));
    if has(&[
        "attente",
        "attend",
        "waiting",
        "needs",
        "besoin",
        "your input",
    ]) {
        Some(State::Waiting)
    } else if has(&["échec", "échou", "erreur", "failed", "error"]) {
        Some(State::Failed)
    } else if has(&["en cours", "running", "working", "in progress"]) {
        Some(State::Running)
    } else {
        None
    }
}

/// A part of the window: an element of a list, which has the name alone, or a link, which has the
/// name, the state and an address.
pub enum Part {
    Item(String),
    Link(String, String),
}

/// In the order of the window: a link comes after the element of the list that holds it.
fn sessions(parts: impl IntoIterator<Item = Part>) -> Vec<Session> {
    let mut found: Vec<Session> = vec![];
    let mut item = String::new();
    for part in parts {
        let (name, address) = match part {
            Part::Item(name) => {
                item = name;
                continue;
            }
            Part::Link(name, address) => (name, address),
        };
        let Some(id) = address.strip_prefix(LINK) else {
            continue;
        };
        let id = id.split(['?', '#']).next().unwrap_or_default();
        let plain = |b: u8| b.is_ascii_alphanumeric() || b"-_/".contains(&b);
        // Only the link of an element of a list, and not one written in a discussion.
        let Some(words) = name.strip_prefix(&item).filter(|_| !item.is_empty()) else {
            continue;
        };
        if id.is_empty() || id.len() > 64 || !id.bytes().all(plain) {
            continue;
        }
        if found.len() < MOST_SESSIONS && found.iter().all(|s| s.id != id) {
            let says = words.trim_start_matches([',', ' ']);
            found.push(Session {
                id: id.into(),
                title: item.clone(),
                state: state(says),
                says: says.into(),
            });
        }
    }
    found
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::agents::Agents;
    use crate::panel::{self, Waker};
    use crate::scripts::clean;
    use crate::taskbar::shell;
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Interface, Result};

    /// Between two readings, while Claude Desktop has a window. It tells nothing of its changes
    /// without telling every word it writes.
    const READ: Duration = Duration::from_secs(5);
    /// How long the app may take to answer, in ms.
    const TIMEOUT: u32 = 1000;

    pub struct ClaudeApp {
        stop: Arc<AtomicBool>,
        waker: Option<Waker>,
    }

    impl ClaudeApp {
        /// `notify` runs on the thread of the module.
        pub fn start(agents: Arc<Mutex<Agents>>, notify: impl Fn() + Send + 'static) -> ClaudeApp {
            let stop = Arc::new(AtomicBool::new(false));
            let (ready, wait) = std::sync::mpsc::channel();
            let stopped = stop.clone();
            std::thread::spawn(move || {
                let _ = ready.send(Waker::here());
                run(&stopped, &agents, &notify);
            });
            ClaudeApp {
                stop,
                waker: wait.recv().ok(),
            }
        }
    }

    impl Drop for ClaudeApp {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(waker) = self.waker {
                waker.wake();
            }
        }
    }

    thread_local! {
        static FRONT: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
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
        if is_claude(window) {
            FRONT.with_borrow_mut(|f| f.push(window));
            // Otherwise the wait of the thread would go on.
            Waker::here().wake();
        }
    }

    fn is_claude(window: HWND) -> bool {
        let mut class = [0; 32];
        let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
        if String::from_utf16_lossy(&class[..n]) != "Chrome_WidgetWin_1" {
            return false;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        let path = shell::program(process, false).unwrap_or_default();
        path.to_lowercase().ends_with(r"\claude.exe")
    }

    fn windows() -> Vec<HWND> {
        extern "system" fn each(window: HWND, list: LPARAM) -> windows::core::BOOL {
            // SAFETY: the list below, for the time of the call.
            let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
            if unsafe { IsWindowVisible(window) }.as_bool() && is_claude(window) {
                list.push(window);
            }
            true.into()
        }
        let mut all: Vec<HWND> = vec![];
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
        all
    }

    struct Reader {
        client: IUIAutomation,
        cache: IUIAutomationCacheRequest,
        wanted: IUIAutomationCondition,
    }

    impl Reader {
        fn new() -> Result<Reader> {
            unsafe {
                let client: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                let limits: IUIAutomation2 = client.cast()?;
                limits.SetConnectionTimeout(TIMEOUT)?;
                limits.SetTransactionTimeout(TIMEOUT)?;
                let cache = client.CreateCacheRequest()?;
                for property in [
                    UIA_NamePropertyId,
                    UIA_ControlTypePropertyId,
                    UIA_ValueValuePropertyId,
                ] {
                    cache.AddProperty(property)?;
                }
                let kind = |kind: UIA_CONTROLTYPE_ID| {
                    client
                        .CreatePropertyCondition(UIA_ControlTypePropertyId, &VARIANT::from(kind.0))
                };
                let wanted = client.CreateOrCondition(
                    &kind(UIA_ListItemControlTypeId)?,
                    &kind(UIA_HyperlinkControlTypeId)?,
                )?;
                Ok(Reader {
                    client,
                    cache,
                    wanted,
                })
            }
        }

        fn read(&self, window: HWND) -> Result<Vec<Session>> {
            let found = unsafe {
                let root = self.client.ElementFromHandle(window)?;
                root.FindAllBuildCache(TreeScope_Descendants, &self.wanted, &self.cache)?
            };
            let count = unsafe { found.Length()? }.min(MOST as i32);
            let parts = (0..count).filter_map(|i| unsafe {
                let e = found.GetElement(i).ok()?;
                let name = clean(&String::from_utf16_lossy(&e.CachedName().ok()?), 200);
                if e.CachedControlType().ok()? == UIA_ListItemControlTypeId {
                    return Some(Part::Item(name));
                }
                let address = e.GetCachedPropertyValue(UIA_ValueValuePropertyId).ok()?;
                let address = windows::core::BSTR::try_from(&address).ok()?;
                Some(Part::Link(name, String::from_utf16_lossy(&address)))
            });
            Ok(sessions(parts))
        }
    }

    fn run(stop: &AtomicBool, agents: &Mutex<Agents>, notify: &dyn Fn()) {
        // Fails only if the thread already has COM, and this thread is ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let event = EVENT_SYSTEM_FOREGROUND;
        let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
        let hook = unsafe { SetWinEventHook(event, event, None, Some(on_front), 0, 0, flags) };
        let mut known = windows();
        // Only made for the first window to read.
        let mut reader: Option<Reader> = None;
        let mut at = Instant::now();
        let mut read = false;
        loop {
            let left = at.saturating_duration_since(Instant::now());
            if panel::wait((!known.is_empty() || read).then_some(left)).is_none()
                || stop.load(Ordering::Relaxed)
            {
                break;
            }
            for window in FRONT.take() {
                if !known.contains(&window) {
                    known.push(window);
                }
            }
            if Instant::now() < at {
                continue;
            }
            at = Instant::now() + READ;
            known.retain(|w| unsafe { IsWindow(Some(*w)) }.as_bool());
            if reader.is_none() && !known.is_empty() {
                reader = Reader::new()
                    .inspect_err(|e| crate::log(&format!("claude desktop: {e}")))
                    .ok();
            }
            let Some(reader) = &reader else {
                continue;
            };
            let all: Vec<_> = known.iter().map(|w| reader.read(*w)).collect();
            // An app that is busy says nothing for now.
            if !all.is_empty() && all.iter().all(|r| r.is_err()) {
                continue;
            }
            read = !known.is_empty();
            let all: Vec<_> = all.into_iter().flatten().flatten().collect();
            if !stop.load(Ordering::Relaxed)
                && agents.lock().unwrap().follow_cloud(&all, Instant::now())
            {
                notify();
            }
        }
        let _ = unsafe { UnhookWinEvent(hook) };
    }

    /// `orbit.exe --probe-claude-app`: what is read in Claude Desktop for 30 s, without the names.
    pub fn probe() {
        let log = |line: String| crate::log(&format!("claude desktop probe: {line}"));
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let known = windows();
        log(format!("{} windows", known.len()));
        let reader = match Reader::new() {
            Ok(reader) => reader,
            Err(e) => return log(format!("no reader: {e}")),
        };
        for _ in 0..7 {
            for window in &known {
                let start = Instant::now();
                let small = unsafe { IsIconic(*window) }.as_bool();
                let all = reader.read(*window);
                let ms = start.elapsed().as_millis();
                match all {
                    Ok(all) => {
                        let states: Vec<_> = all.iter().filter_map(|s| s.state).collect();
                        let count = all.len();
                        log(format!(
                            "small {small}, {ms} ms: {count} sessions, {states:?}"
                        ));
                    }
                    Err(e) => log(format!("small {small}, {ms} ms: {e}")),
                }
            }
            std::thread::sleep(READ);
        }
        log("done".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_sidebar() {
        let item = |name: &str| Part::Item(name.into());
        let link =
            |name: &str, end: &str| Part::Link(name.into(), format!("https://claude.ai/{end}"));
        let all = sessions([
            link("Projets", "projects"),
            item("Site, version 2"),
            link("Site, version 2, En cours", "code/project/chan_1"),
            item("Examen"),
            link(
                "Examen, 1 fil de discussion en attente de votre action",
                "code/session_2?x=1",
            ),
            item("Repos"),
            link("Repos", "code/project/chan_3"),
            item("Recette"),
            link("Recette Contient un artéfact", "chat/4"),
            // Written in a discussion.
            item("Regarde ici"),
            link("ce lien, En cours", "code/session_5"),
            item("Piège"),
            link("Piège, En cours", "code/a b&c"),
        ]);
        let short: Vec<_> = (all.iter().map(|s| (&*s.id, &*s.title, s.state))).collect();
        assert_eq!(
            short,
            [
                ("project/chan_1", "Site, version 2", Some(State::Running)),
                ("session_2", "Examen", Some(State::Waiting)),
                ("project/chan_3", "Repos", None),
            ]
        );
        assert_eq!(
            all[1].says,
            "1 fil de discussion en attente de votre action"
        );
    }
}
