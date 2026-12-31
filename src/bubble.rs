//! Hides the volume bubble of Windows while the island shows the volume itself. Off by default.
//!
//! Windows has no setting for this. On Windows 11 the bubble is a window of Explorer, which this
//! module gives an empty shape for a few seconds: Explorer goes on showing and hiding it, but
//! nothing is seen. Nothing runs inside Explorer, and no right is asked for.
//!
//! Limits:
//! - The bubbles of the brightness, the airplane mode, the microphone and the camera share the
//!   window: one that comes in these few seconds is not seen either.
//! - Windows makes the window the first time it is needed: that once, the bubble may be seen for
//!   an instant.
//! - At 0 % and 100 %, a volume key changes nothing: the island hears nothing, the bubble shows.
//! - The window is not documented and changed in 22H2 and in 26H2. When it is not recognised, the
//!   bubble stays, which is the only consequence. Windows 10 and 11 21H2 have another one, left
//!   alone.
//!
//! The empty shape outlives the process that set it. So it is only there for a few seconds, a
//! second process of the island (`--guard-bubble`) removes it when the island ends for any
//! reason, and the next start removes what is left if both were killed.

const CLASS: &str = "XamlExplorerHostIslandWindow";
/// Layer of the windows shown above the lock screen (`ZBID_ABOVELOCK_UX`).
const LAYER: u32 = 18;

/// Among the windows of Explorer. The same class also serves larger or empty windows.
fn is_bubble(class: &str, w: i32, h: i32, layer: Option<u32>) -> bool {
    class == CLASS
        && (1..1400).contains(&w)
        && (1..500).contains(&h)
        && layer.is_none_or(|l| l == LAYER)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::cell::RefCell;
    use std::io::Read;
    use std::process::{Child, Command, Stdio};
    use std::sync::mpsc::channel;
    use std::time::Duration;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, s, w};

    const ARGUMENT: &str = "--guard-bubble";
    const COVER: u32 = WM_APP + 1;
    /// How often to look whether the bubble is gone, only while it is covered.
    const LOOK: u32 = 1000;
    /// Looks before it is given back even if it is still there.
    const MOST: u32 = 12;

    thread_local! {
        /// Windows with an empty shape set by this thread.
        static COVERED: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
    }

    fn process(window: HWND) -> u32 {
        let mut id = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
        id
    }

    fn explorer() -> u32 {
        process(unsafe { GetShellWindow() })
    }

    /// Not documented: `None` when this Windows does not have it.
    fn layer(window: HWND) -> Option<u32> {
        type GetWindowBand = unsafe extern "system" fn(HWND, *mut u32) -> BOOL;
        let mut layer = 0;
        unsafe {
            let user = GetModuleHandleW(w!("user32.dll")).ok()?;
            let get = GetProcAddress(user, s!("GetWindowBand"))?;
            let get: GetWindowBand = std::mem::transmute(get);
            get(window, &mut layer).as_bool().then_some(layer)
        }
    }

    fn recognised(window: HWND) -> bool {
        let mut class = [0; 64];
        let mut r = RECT::default();
        unsafe {
            let n = GetClassNameW(window, &mut class) as usize;
            let _ = GetWindowRect(window, &mut r);
            let class = String::from_utf16_lossy(&class[..n]);
            let explorer = explorer();
            explorer != 0
                && process(window) == explorer
                && is_bubble(&class, r.right - r.left, r.bottom - r.top, layer(window))
        }
    }

    fn find() -> Vec<HWND> {
        let (mut all, mut last) = (vec![], None);
        while let Ok(window) =
            unsafe { FindWindowExW(None, last, w!("XamlExplorerHostIslandWindow"), None) }
        {
            if recognised(window) {
                all.push(window);
            }
            last = Some(window);
        }
        all
    }

    fn empty(window: HWND) -> bool {
        unsafe { GetWindowRgnBox(window, &mut RECT::default()) == NULLREGION }
    }

    fn cover(window: HWND) {
        // Noted first: whatever happens next, it is given back. Not borrowed during the calls,
        // which may run `on_show`.
        COVERED.with_borrow_mut(|c| {
            if !c.contains(&window) {
                c.push(window);
            }
        });
        if !empty(window) {
            unsafe {
                let none = CreateRectRgn(0, 0, 0, 0);
                // Windows owns the shape only once it took it.
                if SetWindowRgn(window, Some(none), true) == 0 {
                    let _ = DeleteObject(none.into());
                }
            }
        }
    }

    fn uncover() {
        for window in COVERED.take() {
            // The handle may belong to another window since.
            if empty(window) && process(window) == explorer() {
                unsafe { SetWindowRgn(window, None, true) };
            }
        }
    }

    /// Gives back a bubble left empty by an island that was killed.
    pub fn restore() {
        for window in find() {
            if empty(window) {
                unsafe { SetWindowRgn(window, None, true) };
            }
        }
    }

    /// Explorer makes the window, or gives it its shape again, when it shows it.
    extern "system" fn on_show(
        _: HWINEVENTHOOK,
        _: u32,
        window: HWND,
        object: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        if object == OBJID_WINDOW.0 && recognised(window) {
            cover(window);
        }
    }

    pub struct Bubble(u32);

    impl Bubble {
        pub fn start() -> std::io::Result<Bubble> {
            // Its input closes with this process, however it ends.
            let guard = Command::new(std::env::current_exe()?)
                .arg(ARGUMENT)
                .stdin(Stdio::piped())
                .spawn()?;
            let (tx, rx) = channel();
            std::thread::spawn(move || {
                let mut msg = MSG::default();
                unsafe {
                    // Makes the queue, so that no message is lost.
                    let _ = PeekMessageW(&mut msg, None, WM_USER, WM_USER, PM_NOREMOVE);
                    let _ = tx.send(GetCurrentThreadId());
                }
                run(guard);
            });
            rx.recv().map(Bubble).map_err(std::io::Error::other)
        }

        /// The island shows the volume now: the bubble must not.
        pub fn cover(&self) {
            let _ = unsafe { PostThreadMessageW(self.0, COVER, WPARAM(0), LPARAM(0)) };
        }
    }

    impl Drop for Bubble {
        fn drop(&mut self) {
            let _ = unsafe { PostThreadMessageW(self.0, WM_QUIT, WPARAM(0), LPARAM(0)) };
        }
    }

    fn run(mut guard: Child) {
        // Only while the bubble is covered.
        let mut hook = None;
        let (mut timer, mut looks) = (0, 0);
        let mut msg = MSG::default();
        while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
            match msg.message {
                COVER => {
                    // Without its guard, a crash would leave the bubble hidden.
                    if !matches!(guard.try_wait(), Ok(None)) {
                        crate::log("volume bubble: the guard ended, left alone");
                        break;
                    }
                    if hook.is_none() {
                        hook = Some(unsafe {
                            SetWinEventHook(
                                EVENT_OBJECT_SHOW,
                                EVENT_OBJECT_SHOW,
                                None,
                                Some(on_show),
                                explorer(),
                                0,
                                WINEVENT_OUTOFCONTEXT,
                            )
                        });
                    }
                    find().into_iter().for_each(cover);
                    looks = 0;
                    timer = unsafe { SetTimer(None, timer, LOOK, None) };
                }
                WM_TIMER => {
                    looks += 1;
                    let seen = |w: &HWND| unsafe { IsWindowVisible(*w) }.as_bool();
                    let there = COVERED.with_borrow(|c| c.iter().any(seen));
                    if !there || looks >= MOST {
                        let _ = unsafe { KillTimer(None, timer) };
                        timer = 0;
                        if let Some(hook) = hook.take() {
                            let _ = unsafe { UnhookWinEvent(hook) };
                        }
                        uncover();
                    }
                }
                _ => {
                    unsafe { DispatchMessageW(&msg) };
                }
            }
        }
        if let Some(hook) = hook {
            let _ = unsafe { UnhookWinEvent(hook) };
        }
        uncover();
        // Closes its input: it checks once more, then ends.
        drop(guard.stdin.take());
        let _ = guard.wait();
    }

    /// The work of `orbit.exe --guard-bubble`.
    pub fn command_line() -> Option<i32> {
        if std::env::args_os().nth(1)? != ARGUMENT {
            return None;
        }
        let _ = std::io::stdin().read_to_end(&mut Vec::new());
        restore();
        Some(0)
    }

    /// `--probe-bubble`: mutes and unmutes the sound with the key, and logs whether the bubble
    /// was found, empty while it showed, and whole again after.
    pub fn probe() {
        use windows::Win32::UI::Input::KeyboardAndMouse::*;
        let log = |line: String| crate::log(&format!("bubble probe: {line}"));
        let state = |step: &str| {
            let all = find().into_iter();
            let all = all.map(|w| (unsafe { IsWindowVisible(w) }.as_bool(), empty(w), layer(w)));
            log(format!(
                "{step}, (visible, empty, layer): {:?}",
                all.collect::<Vec<_>>()
            ));
        };
        let press = || unsafe {
            keybd_event(VK_VOLUME_MUTE.0 as u8, 0, KEYEVENTF_EXTENDEDKEY, 0);
            keybd_event(
                VK_VOLUME_MUTE.0 as u8,
                0,
                KEYEVENTF_EXTENDEDKEY | KEYEVENTF_KEYUP,
                0,
            );
        };
        let wait = |ms| std::thread::sleep(Duration::from_millis(ms));
        state("before");
        let bubble = match Bubble::start() {
            Ok(b) => b,
            Err(e) => return log(format!("not started: {e}")),
        };
        for n in 1..=2 {
            bubble.cover();
            press();
            wait(500);
            // Twice, so that the sound is as before.
            press();
            wait(300);
            state(&format!("showing {n}"));
            wait(7000);
            state(&format!("gone {n}"));
        }
        bubble.cover();
        wait(300);
        state("covered, then stopped");
        drop(bubble);
        wait(1500);
        state("end");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_small_window_of_its_layer_is_the_bubble() {
        assert!(is_bubble(CLASS, 169, 61, Some(LAYER)));
        // At 300 %, and on a Windows that does not tell the layer.
        assert!(is_bubble(CLASS, 702, 186, None));
        assert!(!is_bubble(CLASS, 169, 61, Some(1)));
        assert!(!is_bubble(CLASS, 0, 0, Some(LAYER)));
        assert!(!is_bubble(CLASS, 1920, 1080, Some(LAYER)));
        assert!(!is_bubble("Shell_TrayWnd", 169, 61, Some(LAYER)));
    }
}
