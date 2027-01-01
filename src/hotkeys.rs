//! Global shortcuts, on their own thread. Each action has a stable name, and any shortcut can be
//! changed or removed. Only the changes are saved, in %APPDATA%\ilot\hotkeys.json.

use crate::json::{Json, parse_json};
use std::fmt::{Display, Formatter};

/// Name, default shortcut, then what the settings call it in French and in English.
// Ctrl+Alt+digit is AltGr+digit: it types # and @ on French and Belgian keyboards, thus the Shift.
pub const ACTIONS: [(&str, &str, [&str; 2]); 12] = [
    ("mute-mic", "Ctrl+Alt+M", ["Couper le micro", "Mute mic"]),
    ("pick-color", "Ctrl+Alt+C", ["Pipette", "Colour picker"]),
    (
        "screenshot",
        "Ctrl+Alt+S",
        ["Capture d'écran", "Screenshot"],
    ),
    ("snip", "Ctrl+Alt+X", ["Découpe d'écran", "Screen snip"]),
    ("record", "Ctrl+Alt+R", ["Filmer l'écran", "Record screen"]),
    ("paste", WIN_V, ["Coller une copie", "Paste a copy"]),
    ("app-1", "Ctrl+Alt+Shift+1", ["Application 1", "App 1"]),
    ("app-2", "Ctrl+Alt+Shift+2", ["Application 2", "App 2"]),
    ("app-3", "Ctrl+Alt+Shift+3", ["Application 3", "App 3"]),
    ("app-4", "Ctrl+Alt+Shift+4", ["Application 4", "App 4"]),
    ("app-5", "Ctrl+Alt+Shift+5", ["Application 5", "App 5"]),
    ("app-6", "Ctrl+Alt+Shift+6", ["Application 6", "App 6"]),
];

/// Windows keeps it for its own history and refuses it to apps: see `Hook`.
const WIN_V: &str = "Win+V";

/// Named keys and their virtual key codes. Letters, digits and F1 to F24 are not listed.
const KEYS: [(&str, u16); 16] = [
    ("Backspace", 0x08),
    ("Tab", 0x09),
    ("Enter", 0x0D),
    ("Pause", 0x13),
    ("Space", 0x20),
    ("PageUp", 0x21),
    ("PageDown", 0x22),
    ("End", 0x23),
    ("Home", 0x24),
    ("Left", 0x25),
    ("Up", 0x26),
    ("Right", 0x27),
    ("Down", 0x28),
    ("PrintScreen", 0x2C),
    ("Insert", 0x2D),
    ("Delete", 0x2E),
];
const F1: u16 = 0x70;
const F12: u16 = 0x7B;
const F24: u16 = 0x87;

/// Written like `Ctrl+Alt+M`. A key without a name is written by its code, like `Ctrl+0xBA`.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shortcut {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub win: bool,
    /// A Windows virtual key code.
    pub key: u16,
}

impl Shortcut {
    /// `None` for what is not a shortcut, or would take a key away from normal typing.
    pub fn parse(text: &str) -> Option<Shortcut> {
        let mut s = Shortcut::default();
        let (modifiers, key) = match text.rsplit_once('+') {
            Some((modifiers, key)) => (Some(modifiers), key),
            None => (None, text),
        };
        for word in modifiers.into_iter().flat_map(|m| m.split('+')) {
            let slot = match word.trim().to_ascii_lowercase().as_str() {
                "ctrl" => &mut s.ctrl,
                "alt" => &mut s.alt,
                "shift" | "maj" => &mut s.shift,
                "win" => &mut s.win,
                _ => return None,
            };
            if std::mem::replace(slot, true) {
                return None;
            }
        }
        s.key = key_code(key.trim())?;
        s.usable().then_some(s)
    }

    fn usable(self) -> bool {
        let modifier = matches!(self.key, 0x10..=0x12 | 0x5B | 0x5C | 0xA0..=0xA5);
        // Safe alone: these keys type nothing.
        let quiet = (F1..=F24).contains(&self.key) || matches!(self.key, 0x13 | 0x2C);
        // 0x01 to 0x06 are mouse buttons. Windows keeps F12 for debuggers.
        (7..0xFF).contains(&self.key)
            && !modifier
            && self.key != F12
            && (quiet || self.ctrl || self.alt || self.win)
    }
}

fn key_code(name: &str) -> Option<u16> {
    let upper = name.to_ascii_uppercase();
    if let [c @ (b'A'..=b'Z' | b'0'..=b'9')] = upper.as_bytes() {
        return Some(*c as u16);
    }
    if let Some(hex) = upper.strip_prefix("0X") {
        return u8::from_str_radix(hex, 16).ok().map(u16::from);
    }
    if let Some(n) = upper.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()) {
        return (1..=24).contains(&n).then(|| F1 + n - 1);
    }
    let found = KEYS.iter().find(|(k, _)| k.eq_ignore_ascii_case(name));
    found.map(|(_, code)| *code)
}

impl Display for Shortcut {
    fn fmt(&self, f: &mut Formatter) -> std::fmt::Result {
        for (on, name) in [
            (self.ctrl, "Ctrl+"),
            (self.alt, "Alt+"),
            (self.shift, "Shift+"),
            (self.win, "Win+"),
        ] {
            f.write_str(if on { name } else { "" })?;
        }
        match self.key {
            k @ (0x30..=0x39 | 0x41..=0x5A) => write!(f, "{}", k as u8 as char),
            k @ F1..=F24 => write!(f, "F{}", k - F1 + 1),
            k => match KEYS.iter().find(|(_, code)| *code == k) {
                Some((name, _)) => f.write_str(name),
                None => write!(f, "0x{k:02X}"),
            },
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Problem {
    /// Another app has it.
    Taken,
    /// This action of ours has it.
    Used(&'static str),
    /// It works, but the change could not be saved.
    NotSaved,
    /// No action has that name, or the shortcut thread is gone.
    Unavailable,
}

impl Problem {
    pub fn text(&self, french: bool) -> String {
        let lang = usize::from(!french);
        match self {
            Problem::Taken => [
                "Déjà pris par une autre application",
                "Taken by another app",
            ][lang]
                .into(),
            Problem::Used(name) => {
                let label = ACTIONS
                    .iter()
                    .find(|a| a.0 == *name)
                    .map_or("", |a| a.2[lang]);
                format!("{}{label}", ["Déjà utilisé : ", "Already used: "][lang])
            }
            Problem::NotSaved => ["Réglage non enregistré", "Setting not saved"][lang].into(),
            Problem::Unavailable => {
                ["Raccourcis indisponibles", "Shortcuts unavailable"][lang].into()
            }
        }
    }
}

/// One line of the settings.
#[derive(Clone, Debug, PartialEq)]
pub struct Binding {
    pub action: &'static str,
    /// `None` when the user removed it.
    pub shortcut: Option<Shortcut>,
    pub problem: Option<Problem>,
}

/// Defaults, with the changes of the file. Whatever is wrong in the file falls back to the default.
fn read(file: &[u8]) -> Vec<Binding> {
    let json = parse_json(file).unwrap_or(Json::Null);
    let bind = |(action, default, _): &(&'static str, &str, _)| {
        let default = Shortcut::parse(default);
        let shortcut = match json.get(action) {
            Some(Json::Null) => None,
            Some(Json::String(s)) => Shortcut::parse(s).or(default),
            _ => default,
        };
        Binding {
            action,
            shortcut,
            problem: None,
        }
    };
    ACTIONS.iter().map(bind).collect()
}

/// Those of a first start.
pub fn defaults() -> Vec<Binding> {
    read(&[])
}

fn write(bindings: &[Binding]) -> String {
    let changed = bindings.iter().zip(&ACTIONS);
    let changed = changed.filter(|(b, a)| b.shortcut != Shortcut::parse(a.1));
    let value = |b: &Binding| {
        b.shortcut
            .map_or(Json::Null, |s| Json::String(s.to_string()))
    };
    Json::Object(changed.map(|(b, _)| (b.action.into(), value(b))).collect()).to_string()
}

/// The action, other than `i`, that already has this shortcut.
fn owner(bindings: &[Binding], i: usize, s: Shortcut) -> Option<&'static str> {
    let same = |(j, b): &(usize, &Binding)| *j != i && b.shortcut == Some(s) && b.problem.is_none();
    bindings
        .iter()
        .enumerate()
        .find(same)
        .map(|(_, b)| b.action)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::panel::{Input, Waker, wait};
    use crate::store;
    use std::cell::RefCell;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    struct Change {
        action: String,
        shortcut: Option<Shortcut>,
        answer: Sender<Result<(), Problem>>,
    }

    pub struct Hotkeys {
        bindings: Arc<Mutex<Vec<Binding>>>,
        tx: Sender<Change>,
        waker: Waker,
    }

    impl Hotkeys {
        /// Returns once every shortcut was asked for: `bindings` tells those another app has.
        /// `pressed` gets the name of the action, on the shortcut thread. `None`: no thread.
        pub fn start(pressed: impl Fn(&'static str) + Send + 'static) -> Option<Hotkeys> {
            let (tx, rx) = channel();
            let (ready, started) = channel();
            let bindings = Arc::new(Mutex::new(Vec::new()));
            let shared = bindings.clone();
            std::thread::spawn(move || run(&shared, &rx, &ready, pressed));
            let waker = started.recv().ok()?;
            Some(Hotkeys {
                bindings,
                tx,
                waker,
            })
        }

        /// In the order of `ACTIONS`.
        pub fn bindings(&self) -> Vec<Binding> {
            self.bindings.lock().unwrap().clone()
        }

        /// `None` removes the shortcut. When it is taken, the previous one stays.
        pub fn set(&self, action: &str, shortcut: Option<Shortcut>) -> Result<(), Problem> {
            let (answer, result) = channel();
            let change = Change {
                action: action.into(),
                shortcut,
                answer,
            };
            self.tx.send(change).map_err(|_| Problem::Unavailable)?;
            self.waker.wake();
            result.recv().unwrap_or(Err(Problem::Unavailable))
        }
    }

    impl Drop for Hotkeys {
        fn drop(&mut self) {
            // The thread ends when it finds the channel closed.
            self.tx = channel().0;
            self.waker.wake();
        }
    }

    fn register(id: i32, s: Shortcut) -> bool {
        let mut modifiers = MOD_NOREPEAT;
        for (on, flag) in [
            (s.ctrl, MOD_CONTROL),
            (s.alt, MOD_ALT),
            (s.shift, MOD_SHIFT),
            (s.win, MOD_WIN),
        ] {
            if on {
                modifiers |= flag;
            }
        }
        unsafe { RegisterHotKey(None, id, modifiers, s.key as u32) }.is_ok()
            || Shortcut::parse(WIN_V) == Some(s) && hook(id)
    }

    fn unregister(id: i32) {
        if HOOK
            .with_borrow_mut(|h| h.take_if(|h| h.id == id))
            .is_none()
        {
            // Fails when it was never ours, which is what we want.
            let _ = unsafe { UnregisterHotKey(None, id) };
        }
    }

    /// Takes Win+V before Windows does, while it lives. No other key is looked at, and none is kept.
    struct Hook {
        handle: HHOOK,
        id: i32,
        /// V went down for us: its release is ours too.
        down: bool,
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWindowsHookEx(self.handle) };
        }
    }

    thread_local! {
        static HOOK: RefCell<Option<Hook>> = const { RefCell::new(None) };
    }

    fn hook(id: i32) -> bool {
        // Windows drops a hook that is late, and every key of the PC waits for it.
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
        let handle = unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) };
        let down = false;
        let new = handle.ok().map(|handle| Hook { handle, id, down });
        let done = new.is_some();
        HOOK.set(new);
        done
    }

    unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: Windows gives this structure with this code.
        let v = code == HC_ACTION as i32
            && unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) }.vkCode == VK_V.0 as u32;
        if v && on_v(matches!(wp.0 as u32, WM_KEYDOWN | WM_SYSKEYDOWN)) {
            return LRESULT(1);
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }

    /// True when Windows must not see this V.
    fn on_v(down: bool) -> bool {
        let held = |keys: &[VIRTUAL_KEY]| {
            (keys.iter()).any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
        };
        let ours = held(&[VK_LWIN, VK_RWIN]) && !held(&[VK_CONTROL, VK_MENU, VK_SHIFT]);
        let pressed = HOOK.with_borrow_mut(|h| {
            let h = h.as_mut()?;
            let before = h.down;
            h.down = down && (before || ours);
            (before || h.down).then_some((h.id, h.down && !before))
        });
        let Some((id, first)) = pressed else {
            return false;
        };
        if first {
            // A key that means nothing, or Windows takes the Windows key for pressed alone and
            // opens its menu. Not marked as ours: the hook of the taskbar has to see it too.
            let key = |flags| INPUT {
                r#type: INPUT_KEYBOARD,
                Anonymous: INPUT_0 {
                    ki: KEYBDINPUT {
                        wVk: VIRTUAL_KEY(0xe8),
                        dwFlags: flags,
                        ..Default::default()
                    },
                },
            };
            let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
            unsafe {
                SendInput(&keys, size_of::<INPUT>() as i32);
                // As Windows tells of the others.
                let thread = GetCurrentThreadId();
                let _ = PostThreadMessageW(thread, WM_HOTKEY, WPARAM(id as usize), LPARAM(0));
            }
        }
        true
    }

    fn run(
        shared: &Mutex<Vec<Binding>>,
        rx: &Receiver<Change>,
        ready: &Sender<Waker>,
        pressed: impl Fn(&'static str),
    ) {
        let path = store::path("hotkeys.json");
        let file = path.as_ref().and_then(|p| std::fs::read(p).ok());
        let mut bindings = read(&file.unwrap_or_default());
        // An action keeps its number as long as its shortcut does: a new one gets a new number.
        let mut ids: Vec<i32> = (1..=bindings.len() as i32).collect();
        let mut next = bindings.len() as i32 + 1;
        for i in 0..bindings.len() {
            if let Some(s) = bindings[i].shortcut {
                bindings[i].problem = match owner(&bindings[..i], i, s) {
                    Some(name) => Some(Problem::Used(name)),
                    None => (!register(ids[i], s)).then_some(Problem::Taken),
                };
            }
        }
        *shared.lock().unwrap() = bindings;
        let _ = ready.send(Waker::here());

        while let Some(events) = wait(None) {
            for (_, event) in events {
                match event {
                    Input::Hotkey(id) => {
                        if let Some(i) = ids.iter().position(|n| *n == id) {
                            pressed(ACTIONS[i].0);
                        }
                    }
                    Input::Wake => loop {
                        match rx.try_recv() {
                            Ok(change) => {
                                let mut bindings = shared.lock().unwrap();
                                let mut result = apply(&mut bindings, &mut ids, &mut next, &change);
                                let text = write(&bindings);
                                drop(bindings);
                                if result.is_ok() {
                                    let saved = path
                                        .as_ref()
                                        .map(|p| store::replace_file(p, text.as_bytes()));
                                    if !matches!(saved, Some(Ok(()))) {
                                        result = Err(Problem::NotSaved);
                                    }
                                }
                                let _ = change.answer.send(result);
                            }
                            Err(std::sync::mpsc::TryRecvError::Empty) => break,
                            // Windows frees the shortcuts with the thread.
                            Err(_) => return,
                        }
                    },
                    _ => {}
                }
            }
        }
    }

    fn apply(
        bindings: &mut [Binding],
        ids: &mut [i32],
        next: &mut i32,
        change: &Change,
    ) -> Result<(), Problem> {
        let i = bindings.iter().position(|b| b.action == change.action);
        let i = i.ok_or(Problem::Unavailable)?;
        let old = &bindings[i];
        if old.shortcut == change.shortcut && old.problem.is_none() {
            return Ok(());
        }
        if let Some(s) = change.shortcut {
            if let Some(name) = owner(bindings, i, s) {
                return Err(Problem::Used(name));
            }
            if !register(*next, s) {
                return Err(Problem::Taken);
            }
        }
        unregister(ids[i]);
        ids[i] = *next;
        *next += 1;
        bindings[i].shortcut = change.shortcut;
        bindings[i].problem = None;
        Ok(())
    }

    /// `--probe-hotkeys`: for 20 seconds, logs which shortcuts are free and which are pressed.
    /// Saves nothing.
    pub fn probe() {
        let pressed = |name: &'static str| crate::log(&format!("hotkey pressed: {name}"));
        let Some(hotkeys) = Hotkeys::start(pressed) else {
            return crate::log("hotkeys: no thread");
        };
        for b in hotkeys.bindings() {
            let shortcut = b.shortcut.map_or("-".into(), |s| s.to_string());
            let state = b.problem.map_or("ok".into(), |p| p.text(false));
            crate::log(&format!("hotkey {} {shortcut}: {state}", b.action));
        }
        std::thread::sleep(std::time::Duration::from_secs(20));
        crate::log("hotkeys: end of the probe");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_read_and_write() {
        let s = Shortcut::parse(" ctrl + ALT+m").unwrap();
        assert!(s.ctrl && s.alt && !s.shift && !s.win && s.key == b'M' as u16);
        assert_eq!(s.to_string(), "Ctrl+Alt+M");
        for text in [
            "Ctrl+Alt+Shift+Win+1",
            "F1",
            "Shift+F24",
            "PrintScreen",
            "Win+PageUp",
            "Ctrl+0xBA",
        ] {
            assert_eq!(Shortcut::parse(text).unwrap().to_string(), text);
        }
        for text in [
            "",
            "+",
            "M",
            "Shift+M",
            "Ctrl+",
            "Ctrl",
            "Ctrl+Ctrl+M",
            "Ctrl+Alt",
            "Hyper+M",
            "Ctrl+F25",
            "Ctrl+F0",
            "Ctrl+F12",
            "Ctrl+0x11",
            "Ctrl+0x01",
            "Ctrl+0xFFF",
            "Ctrl+é",
            "Ctrl+M+Alt",
            "Ctrl++",
        ] {
            assert_eq!(Shortcut::parse(text), None, "{text}");
        }
    }

    #[test]
    fn defaults_are_valid_and_distinct() {
        let all = read(b"");
        for (i, b) in all.iter().enumerate() {
            assert_eq!(b.shortcut.unwrap().to_string(), ACTIONS[i].1);
            assert_eq!(owner(&all, i, b.shortcut.unwrap()), None);
        }
        assert_eq!(write(&all), "{}");
    }

    #[test]
    fn only_changes_are_saved() {
        let mut all = read(br#"{"snip":"Win+J","record":null,"app-1":"nonsense","x":1}"#);
        assert_eq!(all[3].shortcut, Shortcut::parse("Win+J"));
        assert_eq!(all[4].shortcut, None);
        assert_eq!(all[6].shortcut, Shortcut::parse(ACTIONS[6].1));
        assert_eq!(write(&all), r#"{"snip":"Win+J","record":null}"#);
        assert_eq!(owner(&all, 0, all[3].shortcut.unwrap()), Some("snip"));
        // One that another app has does not count as ours.
        all[3].problem = Some(Problem::Taken);
        assert_eq!(owner(&all, 0, all[3].shortcut.unwrap()), None);
    }
}
