//! The box to type in, over a widget: the text control of Windows, which brings the caret, the
//! selection, copy and paste, undo, and the input of every language.

use crate::logic::Rect;
use crate::panel::Waker;
use std::cell::Cell;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETSEL};
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{DefSubclassProc, SetWindowSubclass};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Result, w};

thread_local! {
    /// How the typing ended: true to keep the text.
    static ENDED: Cell<Option<bool>> = const { Cell::new(None) };
}

pub struct Editor {
    window: HWND,
    font: HFONT,
}

impl Editor {
    /// `r` is in pixels of the desktop. The thread is woken when the user is done.
    pub fn open(r: Rect, scale: f32, text: &str, lines: bool) -> Result<Editor> {
        let mut style = WS_POPUP | WS_BORDER;
        style |= WINDOW_STYLE(if lines {
            ES_MULTILINE | ES_AUTOVSCROLL | ES_WANTRETURN
        } else {
            ES_AUTOHSCROLL
        } as u32);
        if lines {
            style |= WS_VSCROLL;
        }
        ENDED.set(None);
        unsafe {
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW,
                w!("EDIT"),
                &HSTRING::from(text.replace('\n', "\r\n")),
                style,
                r.x as i32,
                r.y as i32,
                r.w as i32,
                r.h as i32,
                None,
                None,
                None,
                None,
            )?;
            let font = CreateFontW(
                -(14.0 * scale) as i32,
                0,
                0,
                0,
                FW_NORMAL.0 as i32,
                0,
                0,
                0,
                DEFAULT_CHARSET,
                OUT_DEFAULT_PRECIS,
                CLIP_DEFAULT_PRECIS,
                CLEARTYPE_QUALITY,
                0,
                w!("Segoe UI"),
            );
            let send = |msg, wp, lp| SendMessageW(window, msg, Some(WPARAM(wp)), Some(LPARAM(lp)));
            send(WM_SETFONT, font.0 as usize, 0);
            send(EM_SETLIMITTEXT, super::MAX_TEXT, 0);
            // A short text is there to be replaced, a long one to be continued.
            let end = text.len() + text.matches('\n').count();
            send(EM_SETSEL, if lines { end } else { 0 }, end as isize);
            let _ = SetWindowSubclass(window, Some(on_message), 1, lines as usize);
            let _ = ShowWindow(window, SW_SHOWNORMAL);
            let _ = SetForegroundWindow(window);
            let _ = SetFocus(Some(window));
            Ok(Editor { window, font })
        }
    }

    /// Has the user finished? True to keep what was typed.
    pub fn ended(&self) -> Option<bool> {
        ENDED.get()
    }

    pub fn text(&self) -> String {
        unsafe {
            let mut text = vec![0; GetWindowTextLengthW(self.window).max(0) as usize + 1];
            let n = GetWindowTextW(self.window, &mut text) as usize;
            String::from_utf16_lossy(&text[..n]).replace("\r\n", "\n")
        }
    }
}

impl Drop for Editor {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.window);
            let _ = DeleteObject(self.font.into());
        }
    }
}

fn end(keep: bool) {
    if ENDED.get().is_none() {
        ENDED.set(Some(keep));
        Waker::here().wake();
    }
}

unsafe extern "system" fn on_message(
    window: HWND,
    msg: u32,
    wp: WPARAM,
    lp: LPARAM,
    _: usize,
    lines: usize,
) -> LRESULT {
    let (enter, escape) = (VK_RETURN.0 as usize, VK_ESCAPE.0 as usize);
    match msg {
        WM_KEYDOWN if wp.0 == enter && lines == 0 => end(true),
        // A long note is not lost for one key.
        WM_KEYDOWN if wp.0 == escape => end(lines != 0),
        // Their characters would beep.
        WM_CHAR if wp.0 == escape || wp.0 == enter && lines == 0 => {}
        WM_KILLFOCUS => {
            end(true);
            return unsafe { DefSubclassProc(window, msg, wp, lp) };
        }
        _ => return unsafe { DefSubclassProc(window, msg, wp, lp) },
    }
    LRESULT(0)
}
