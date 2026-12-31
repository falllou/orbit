//! A window that is minimized goes to its icon in the bar, and comes back from it. The animation
//! is the one of Windows, which asks shells where to send each window: nothing is drawn here, no
//! setting of Windows changes, and nothing plays when Windows has its animations off.

use super::layout::Area;
use super::shell;
use std::cell::RefCell;
use std::sync::atomic::{AtomicU32, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;

/// What comes with HSHELL_GETMINRECT. `SHELLHOOKINFO` has a RECT of 32 bits there, but Windows
/// reads four numbers of 16 bits, as other shells found out.
#[repr(C)]
struct Asked {
    window: HWND,
    place: [i16; 4],
}

/// The place of the icon of a window, in pixels of the desktop.
pub struct Place {
    /// The screen of the bar.
    pub screen: Area,
    pub window: isize,
    pub icon: Area,
}

thread_local! {
    static PLACES: RefCell<Vec<Place>> = const { RefCell::new(Vec::new()) };
}
/// For the probe.
static ANSWERED: AtomicU32 = AtomicU32::new(0);

/// With none, Windows sends the windows where it did before.
pub fn set(places: Vec<Place>) {
    PLACES.set(places);
}

pub fn answered() -> u32 {
    ANSWERED.load(Ordering::Relaxed)
}

/// Answers Windows. False when this window has no icon in the bar.
pub fn answer(asked: LPARAM) -> bool {
    if asked.0 == 0 || PLACES.with_borrow(Vec::is_empty) {
        return false;
    }
    // SAFETY: Windows gives this with the message, for the time of the call.
    let asked = unsafe { &mut *(asked.0 as *mut Asked) };
    let screen = screen_of(asked.window);
    let icon = PLACES.with_borrow(|all| {
        let mine = || {
            all.iter()
                .filter(|p| shell::handle(p.window) == asked.window)
        };
        let near = mine().find(|p| Some(p.screen) == screen);
        near.or(mine().next()).map(|p| p.icon)
    });
    let Some(icon) = icon else { return false };
    asked.place = icon.map(|v| v.clamp(i16::MIN as i32, i16::MAX as i32) as i16);
    ANSWERED.fetch_add(1, Ordering::Relaxed);
    true
}

/// Of a minimized window: the screen where it comes back.
fn screen_of(window: HWND) -> Option<Area> {
    let mut info = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    unsafe {
        let monitor = MonitorFromWindow(window, MONITOR_DEFAULTTONEAREST);
        let r = GetMonitorInfoW(monitor, &mut info)
            .as_bool()
            .then_some(info.rcMonitor)?;
        Some([r.left, r.top, r.right, r.bottom])
    }
}
