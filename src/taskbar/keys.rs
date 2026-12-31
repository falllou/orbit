//! Win + a digit, and the Windows key alone. The keyboard passes through `Keys`, which holds
//! nothing but whether the Windows key is down: no key is kept, written or sent anywhere.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Act {
    /// The app at this place, from 0.
    App(usize),
    Menu,
}

#[derive(Debug, Default, PartialEq)]
pub struct Verdict {
    /// Windows and the other apps do not see this key.
    pub swallow: bool,
    /// A key that means nothing has to be sent, or Windows takes the Windows key for alone and
    /// opens its menu.
    pub mask: bool,
    pub act: Option<Act>,
}

const L_WIN: u32 = 0x5b;
const R_WIN: u32 = 0x5c;

#[derive(Default)]
pub struct Keys {
    win: bool,
    /// Nothing else was pressed since.
    alone: bool,
    /// The digit whose release is ours too.
    digit: Option<u32>,
}

impl Keys {
    /// `other`: Ctrl, Alt or Shift is down, which makes it another shortcut. `menu`: the user
    /// chose our menu for the Windows key.
    pub fn step(&mut self, key: u32, down: bool, other: bool, menu: bool) -> Verdict {
        let mut verdict = Verdict::default();
        match (key, down) {
            (L_WIN | R_WIN, true) => {
                // Held down, it repeats.
                if !self.win {
                    self.alone = !other;
                    verdict.mask = self.alone && menu;
                }
                self.win = true;
            }
            (L_WIN | R_WIN, false) => {
                if self.win && self.alone && menu {
                    verdict = Verdict {
                        swallow: true,
                        mask: true,
                        act: Some(Act::Menu),
                    };
                }
                *self = Keys {
                    digit: self.digit,
                    ..Keys::default()
                };
            }
            (0x30..=0x39, true) if self.win && !other => {
                self.alone = false;
                verdict.swallow = true;
                if self.digit != Some(key) {
                    self.digit = Some(key);
                    verdict.mask = true;
                    verdict.act = Some(Act::App((key as usize - 0x30 + 9) % 10));
                }
            }
            (key, false) if self.digit == Some(key) => {
                self.digit = None;
                verdict.swallow = true;
            }
            (_, true) => {
                self.alone = false;
                // The PC locks: the release of the Windows key is never seen.
                if key == b'L' as u32 {
                    self.win = false;
                }
            }
            _ => {}
        }
        verdict
    }

    /// The Windows key went down alone, over a window that hides the keyboard.
    pub fn pressed(&mut self) {
        self.win = true;
        self.alone = true;
    }

    /// The Windows key is in fact up: its release went to a window that hides the keyboard.
    pub fn lost(&mut self) {
        self.win = false;
        self.alone = false;
    }

    pub fn win(&self) -> bool {
        self.win
    }
}

#[cfg(windows)]
pub use win::Hook;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::panel::{self, Input, Waker};
    use std::cell::RefCell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::w;

    /// Marks the keys sent from here.
    const OURS: usize = 0x494c_4f54;
    /// Given to no key: nothing reacts to it.
    const NO_KEY: VIRTUAL_KEY = VIRTUAL_KEY(0xe8);

    struct State {
        keys: Keys,
        menu: Arc<AtomicBool>,
        tell: Box<dyn Fn(Act)>,
        waker: Waker,
        /// The Windows key went down, and its mask goes after it, from the loop.
        due: bool,
        /// It is gone: the release can reach Windows, which does not open its menu.
        masked: bool,
        /// The hook saw the press that the hotkey is about to tell.
        seen: bool,
        /// Never shown. The keyboard comes to it when a window hides the keyboard from us.
        front: HWND,
        /// The window it took the keyboard from.
        over: Option<HWND>,
    }

    thread_local! {
        static STATE: RefCell<Option<State>> = const { RefCell::new(None) };
    }

    /// Listens while it lives, on a thread that does nothing else: a slow one would delay every
    /// key of the PC.
    pub struct Hook {
        stop: Arc<AtomicBool>,
        waker: Option<Waker>,
        pub menu: Arc<AtomicBool>,
        hidden: Arc<AtomicBool>,
    }

    impl Hook {
        /// `tell` runs on that thread and must return at once.
        pub fn start(menu: bool, tell: impl Fn(Act) + Send + 'static) -> Hook {
            let flag = |on| Arc::new(AtomicBool::new(on));
            let (stop, menu, hidden) = (flag(false), flag(menu), flag(false));
            let (ready, started) = std::sync::mpsc::channel();
            let (end, on, over_admin) = (stop.clone(), menu.clone(), hidden.clone());
            std::thread::spawn(move || {
                let waker = Waker::here();
                let _ = ready.send(waker);
                let front = unsafe {
                    let (class, style) = (w!("STATIC"), WS_POPUP);
                    let ex = WS_EX_TOOLWINDOW;
                    CreateWindowExW(ex, class, None, style, 0, 0, 0, 0, None, None, None, None)
                };
                STATE.set(Some(State {
                    keys: Keys::default(),
                    menu: on,
                    tell: Box::new(tell),
                    waker,
                    due: false,
                    masked: false,
                    seen: false,
                    front: front.unwrap_or_default(),
                    over: None,
                }));
                // Late once, a hook can be dropped by Windows, which says nothing.
                let _ =
                    unsafe { SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_TIME_CRITICAL) };
                let hook = || unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0) };
                let mut held = match hook() {
                    Ok(hook) => hook,
                    Err(e) => return crate::log(&format!("taskbar, keyboard: {e}")),
                };
                let mut listening = false;
                while !end.load(Ordering::Relaxed)
                    && let Some(events) = panel::wait(None)
                {
                    if over_admin.load(Ordering::Relaxed) != listening {
                        listening = !listening;
                        listen(listening);
                    }
                    if events.iter().any(|(_, i)| matches!(i, Input::Hotkey(_))) {
                        pressed_unseen();
                    }
                    if !mask() {
                        continue;
                    }
                    // And a new one is first in line, before those of other programs.
                    if let Ok(new) = hook() {
                        let _ = unsafe { UnhookWindowsHookEx(held) };
                        held = new;
                    }
                }
                let _ = unsafe { UnhookWindowsHookEx(held) };
            });
            Hook {
                stop,
                waker: started.recv().ok(),
                menu,
                hidden,
            }
        }

        /// The active window belongs to an administrator: Windows hides the keyboard from the
        /// hook, but still tells of a hotkey.
        pub fn hidden(&self, hidden: bool) {
            if self.hidden.swap(hidden, Ordering::Relaxed) != hidden
                && let Some(waker) = self.waker
            {
                waker.wake();
            }
        }
    }

    fn listen(on: bool) {
        for key in [VK_LWIN, VK_RWIN] {
            let id = key.0 as i32;
            unsafe {
                if !on {
                    let _ = UnregisterHotKey(None, id);
                } else if let Err(e) =
                    RegisterHotKey(None, id, MOD_WIN | MOD_NOREPEAT, key.0 as u32)
                {
                    crate::log(&format!("taskbar, Windows key: {e}"));
                }
            }
        }
        STATE.with_borrow_mut(|s| {
            if let Some(s) = s {
                s.seen = false;
            }
        });
    }

    fn held(key: VIRTUAL_KEY) -> bool {
        unsafe { GetAsyncKeyState(key.0 as i32) < 0 }
    }

    /// The hotkey comes when the key goes down: to know if it is pressed alone, the keyboard has
    /// to be ours for the time of the press.
    fn pressed_unseen() {
        let front = STATE.with_borrow_mut(|s| {
            let s = s.as_mut()?;
            let unseen = !std::mem::take(&mut s.seen) && s.menu.load(Ordering::Relaxed);
            unseen.then_some(s.front)
        });
        let Some(front) = front.filter(|f| !f.is_invalid()) else {
            return;
        };
        // The hook runs inside these calls: the state is free.
        let over = unsafe { GetForegroundWindow() };
        if !unsafe { SetForegroundWindow(front) }.as_bool() {
            return crate::log("taskbar, Windows key: the keyboard stays hidden");
        }
        let up = !held(VK_LWIN) && !held(VK_RWIN);
        STATE.with_borrow_mut(|s| {
            let Some(s) = s else { return };
            if up {
                // A press this short is over already.
                (s.tell)(Act::Menu);
            } else {
                s.keys.pressed();
                (s.over, s.masked) = (Some(over), false);
            }
        });
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(waker) = self.waker {
                waker.wake();
            }
        }
    }

    /// Sent as soon as the Windows key is down, so that its release opens nothing even if we are
    /// late for it. Whether there was one to send.
    fn mask() -> bool {
        let due = STATE.with_borrow_mut(|s| s.as_mut().is_some_and(|s| std::mem::take(&mut s.due)));
        if due {
            let keys = [input(NO_KEY, false), input(NO_KEY, true)];
            // The hook runs inside this call: the state is free again.
            let sent = unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
            STATE.with_borrow_mut(|s| {
                if let Some(s) = s {
                    s.masked = sent == 2 && s.keys.win();
                }
            });
        }
        due
    }

    unsafe extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        // SAFETY: Windows gives this structure with this code.
        let ours = code == HC_ACTION as i32
            && on_event(unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) }, wp.0 as u32);
        if ours {
            return LRESULT(1);
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }

    fn on_event(event: &KBDLLHOOKSTRUCT, msg: u32) -> bool {
        if event.dwExtraInfo == OURS {
            return false;
        }
        let key = event.vkCode;
        let win = [VK_LWIN, VK_RWIN];
        let windows = win.iter().any(|k| k.0 as u32 == key);
        let down = msg == WM_KEYDOWN || msg == WM_SYSKEYDOWN;
        // The Windows key goes up, or another one goes down.
        let done = windows != down;
        let over = STATE.with_borrow_mut(|s| s.as_mut()?.over.take_if(|_| done));
        if let Some(over) = over
            && !windows
        {
            // Another shortcut, which is for the window that was active.
            let _ = unsafe { SetForegroundWindow(over) };
        }
        STATE.with_borrow_mut(|state| {
            let Some(state) = state else { return false };
            if state.keys.win() && !win.iter().any(|k| k.0 as u32 == key || held(*k)) {
                state.keys.lost();
            }
            let other = held(VK_CONTROL) || held(VK_MENU) || held(VK_SHIFT);
            let menu = state.menu.load(Ordering::Relaxed);
            state.seen |= windows && down && !other && !state.keys.win();
            let verdict = state.keys.step(key, down, other, menu);
            if verdict.mask && verdict.act.is_none() {
                // From here it would reach Windows before the Windows key.
                (state.due, state.masked) = (true, false);
                state.waker.wake();
            } else if verdict.act == Some(Act::Menu) && std::mem::take(&mut state.masked) {
                (state.tell)(Act::Menu);
                return false;
            } else if verdict.mask {
                state.due = false;
                let mut keys = vec![input(NO_KEY, false), input(NO_KEY, true)];
                // The release we keep comes back after the mask, in this order.
                if verdict.act == Some(Act::Menu) {
                    keys.push(input(VIRTUAL_KEY(key as u16), true));
                }
                let sent = unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
                if sent as usize != keys.len() && verdict.act == Some(Act::Menu) {
                    // Better the menu of Windows than a key that stays down.
                    return false;
                }
            }
            if let Some(act) = verdict.act {
                (state.tell)(act);
            }
            verdict.swallow
        })
    }

    fn input(key: VIRTUAL_KEY, up: bool) -> INPUT {
        let mut flags = KEYBD_EVENT_FLAGS(0);
        if up {
            flags |= KEYEVENTF_KEYUP;
        }
        if key == VK_LWIN || key == VK_RWIN {
            flags |= KEYEVENTF_EXTENDEDKEY;
        }
        INPUT {
            r#type: INPUT_KEYBOARD,
            Anonymous: INPUT_0 {
                ki: KEYBDINPUT {
                    wVk: key,
                    dwFlags: flags,
                    dwExtraInfo: OURS,
                    ..Default::default()
                },
            },
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const D: u32 = b'D' as u32;
    const SHIFT: u32 = 0xa0;

    /// Each key with `true` when it goes down. Gives the acts, and the keys that were kept.
    fn run(keys: &mut Keys, menu: bool, events: &[(u32, bool)]) -> (Vec<Act>, Vec<(u32, bool)>) {
        let (mut acts, mut kept) = (Vec::new(), Vec::new());
        for (key, down) in events {
            let v = keys.step(*key, *down, false, menu);
            assert!(v.mask || v.act.is_none(), "Windows would open its menu");
            acts.extend(v.act);
            if v.swallow {
                kept.push((*key, *down));
            }
        }
        (acts, kept)
    }

    #[test]
    fn the_windows_key_alone_opens_the_menu_only_when_chosen() {
        let alone = [(L_WIN, true), (L_WIN, true), (L_WIN, false)];
        let (acts, kept) = run(&mut Keys::default(), true, &alone);
        assert_eq!((acts, kept.len()), (vec![Act::Menu], 1));
        assert_eq!(run(&mut Keys::default(), false, &alone), (vec![], vec![]));
        // Its mask goes with each first press, and never with a repeat.
        let mut keys = Keys::default();
        for _ in 0..2 {
            assert!(keys.step(L_WIN, true, false, true).mask);
            assert!(!keys.step(L_WIN, true, false, true).mask);
            assert_eq!(keys.step(L_WIN, false, false, true).act, Some(Act::Menu));
        }
        // Pressed with Ctrl, it is something else.
        keys.step(L_WIN, true, true, true);
        assert_eq!(keys.step(L_WIN, false, true, true), Verdict::default());
    }

    #[test]
    fn a_press_told_by_the_hotkey_counts_as_one() {
        let mut keys = Keys::default();
        keys.pressed();
        let (acts, _) = run(&mut keys, true, &[(L_WIN, false)]);
        assert_eq!(acts, [Act::Menu]);
        keys.pressed();
        let (acts, kept) = run(&mut keys, true, &[(D, true), (D, false), (L_WIN, false)]);
        assert_eq!((acts, kept), (vec![], vec![]));
    }

    #[test]
    fn other_shortcuts_reach_windows_whole() {
        for combo in [
            &[(L_WIN, true), (D, true), (D, false), (L_WIN, false)][..],
            &[(L_WIN, true), (D, true), (L_WIN, false), (D, false)],
            &[
                (L_WIN, true),
                (SHIFT, true),
                (b'S' as u32, true),
                (b'S' as u32, false),
                (SHIFT, false),
                (L_WIN, false),
            ],
            &[(0x31, true), (0x31, false), (D, true), (D, false)],
        ] {
            let got = run(&mut Keys::default(), true, combo);
            assert_eq!(got, (vec![], vec![]), "{combo:?}");
        }
    }

    #[test]
    fn digits_choose_an_app() {
        let mut keys = Keys::default();
        let events = [
            (R_WIN, true),
            (0x31, true),
            (0x31, true),
            (0x31, false),
            (0x30, true),
            (R_WIN, false),
            (0x30, false),
            (0x30, true),
        ];
        let (acts, kept) = run(&mut keys, true, &events);
        assert_eq!(acts, [Act::App(0), Act::App(9)]);
        // The release of a kept digit is kept too, and typing works again.
        assert_eq!(
            kept,
            events[1..5]
                .iter()
                .chain(&events[6..7])
                .copied()
                .collect::<Vec<_>>()
        );
        keys.step(L_WIN, true, false, true);
        assert_eq!(keys.step(0x31, true, true, true), Verdict::default());
    }

    #[test]
    fn a_lost_release_does_not_eat_digits() {
        let mut keys = Keys::default();
        run(&mut keys, true, &[(L_WIN, true), (b'L' as u32, true)]);
        assert_eq!(run(&mut keys, true, &[(0x31, true), (0x31, false)]).1, []);
        run(&mut keys, true, &[(L_WIN, true)]);
        keys.lost();
        assert_eq!(run(&mut keys, true, &[(0x32, true), (0x32, false)]).1, []);
    }
}
