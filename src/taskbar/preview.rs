//! What the windows of an app show right now, above its button.

use super::apps::{App, Window};
use super::layout::{self, Area, Side};
use super::quick::{self, CARD, FAINT, SOFT, TEXT, back, icon, style};
use super::shell;
use crate::icons;
use crate::logic::Rect;
use crate::panel::{Input, Options, Panel, Text};
use std::sync::Once;
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Dwm::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Result, w};

const PAD: f32 = 14.0;
/// The title, above each picture.
const TITLE: f32 = 30.0;
/// More would be too small to tell apart.
const MOST: usize = 12;

/// A window with nothing of its own, for Windows to draw the picture of another one on. The bars
/// are drawn with an alpha channel, which this cannot be mixed with.
struct Stage {
    window: HWND,
    picture: isize,
}

impl Stage {
    fn new(source: HWND) -> Result<Stage> {
        static CLASS: Once = Once::new();
        let class = w!("orbit-preview");
        unsafe {
            let module: HINSTANCE = GetModuleHandleW(None)?.into();
            CLASS.call_once(|| {
                RegisterClassW(&WNDCLASSW {
                    lpfnWndProc: Some(on_message),
                    hInstance: module,
                    lpszClassName: class,
                    ..Default::default()
                });
            });
            let window = CreateWindowExW(
                WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
                class,
                None,
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                Some(module),
                None,
            )?;
            match DwmRegisterThumbnail(window, source) {
                Ok(picture) => Ok(Stage { window, picture }),
                Err(e) => {
                    let _ = DestroyWindow(window);
                    Err(e)
                }
            }
        }
    }

    fn source(&self) -> Option<(i32, i32)> {
        let size = unsafe { DwmQueryThumbnailSourceSize(self.picture) }.ok()?;
        Some((size.cx, size.cy))
    }

    fn show(&self, x: i32, y: i32, w: i32, h: i32) -> Result<()> {
        let all = RECT {
            left: 0,
            top: 0,
            right: w,
            bottom: h,
        };
        unsafe {
            DwmUpdateThumbnailProperties(
                self.picture,
                &DWM_THUMBNAIL_PROPERTIES {
                    dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE,
                    rcDestination: all,
                    fVisible: true.into(),
                    ..Default::default()
                },
            )?;
            let flags = SWP_NOACTIVATE | SWP_SHOWWINDOW;
            SetWindowPos(self.window, Some(HWND_TOPMOST), x, y, w, h, flags)
        }
    }
}

impl Drop for Stage {
    fn drop(&mut self) {
        unsafe {
            let _ = DwmUnregisterThumbnail(self.picture);
            let _ = DestroyWindow(self.window);
        }
    }
}

extern "system" fn on_message(window: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    match msg {
        // The pointer is for the panel behind, which is of the same thread.
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        _ => unsafe { DefWindowProcW(window, msg, wp, lp) },
    }
}

struct Card {
    window: Window,
    place: Rect,
    stage: Option<Stage>,
}

impl Card {
    fn cross(&self) -> Rect {
        Rect {
            x: self.place.x + self.place.w - 24.0,
            y: self.place.y,
            w: 24.0,
            h: TITLE,
        }
    }
}

pub struct Preview {
    pub panel: Panel,
    pub bar: usize,
    pub key: String,
    cards: Vec<Card>,
    over: Option<usize>,
}

impl Preview {
    /// `name` is for an app that is not open. `at` is the pixel of the middle of its button.
    pub fn open(
        bar: usize,
        app: &App,
        name: &str,
        (side, screen, scale): (Side, Area, f32),
        at: i32,
    ) -> Result<Preview> {
        let mut panel = Panel::new(Options {
            look: quick::look(),
            ..Default::default()
        })?;
        let windows: Vec<Window> = app.windows.iter().take(MOST).cloned().collect();
        let mut cards = Vec::new();
        let (w, h);
        if windows.is_empty() {
            let mut width = 0.0;
            // Its size is known only once it is drawn: first where nobody sees it.
            panel.place(screen[0], screen[1], 1.0, 1.0)?;
            panel.draw(|c| width = c.measure(name, 300.0, &style(13.0, TEXT)).0)?;
            (w, h) = (width.min(300.0) + 2.0 * PAD + 2.0, 38.0);
        } else {
            // A minimized window has nothing to show.
            let stages: Vec<Option<Stage>> = windows
                .iter()
                .map(|w| (!w.minimized).then(|| Stage::new(shell::handle(w.handle)).ok())?)
                .collect();
            let sizes: Vec<(i32, i32)> = stages
                .iter()
                .map(|s| s.as_ref().and_then(Stage::source).unwrap_or((16, 10)))
                .collect();
            let room = (screen[2] - screen[0]) as f32 / scale - 40.0;
            let room = room - (windows.len() + 1) as f32 * PAD;
            let sizes = layout::previews(&sizes, room.max(100.0));
            let mut x = PAD;
            let mut most = 0f32;
            for ((window, stage), (w, h)) in windows.into_iter().zip(stages).zip(sizes) {
                cards.push(Card {
                    window,
                    place: Rect {
                        x,
                        y: PAD,
                        w,
                        h: TITLE + h,
                    },
                    stage,
                });
                x += w + PAD;
                most = most.max(h);
            }
            (w, h) = (x, TITLE + most + 2.0 * PAD);
        }
        let (x, y) = layout::flyout(side, screen, scale, at, w, h);
        panel.place(x, y, w, h)?;
        let mut preview = Preview {
            panel,
            bar,
            key: app.key.clone(),
            cards,
            over: None,
        };
        preview.draw(name)?;
        for card in &preview.cards {
            let px = |v: f32| (v * scale).round() as i32;
            let r = card.place;
            if let Some(stage) = &card.stage {
                let _ = stage.show(x + px(r.x), y + px(r.y + TITLE), px(r.w), px(r.h - TITLE));
            }
        }
        Ok(preview)
    }

    fn draw(&mut self, name: &str) -> Result<()> {
        let (cards, over) = (&self.cards, self.over);
        self.panel.draw(|c| {
            let all = Rect {
                x: 0.0,
                y: 0.0,
                w: c.w,
                h: c.h,
            };
            back(c, all, if cards.is_empty() { 12.0 } else { 18.0 });
            if cards.is_empty() {
                let text = Rect {
                    x: PAD,
                    w: c.w - PAD,
                    ..all
                };
                c.text(name, text, &style(13.0, TEXT));
            }
            for (i, card) in cards.iter().enumerate() {
                let r = card.place;
                if over == Some(i) {
                    let around = Rect {
                        x: r.x - 7.0,
                        y: r.y - 7.0,
                        w: r.w + 14.0,
                        h: r.h + 14.0,
                    };
                    c.fill(around, 12.0, FAINT);
                }
                let title = Rect {
                    x: r.x + 2.0,
                    w: (r.w - 28.0).max(0.0),
                    h: TITLE,
                    ..r
                };
                let bold = Text {
                    bold: true,
                    ..style(12.5, TEXT)
                };
                c.text(&card.window.title, title, &bold);
                let line = if over == Some(i) { TEXT } else { SOFT };
                icon(c, icons::X, card.cross(), 15.0, line);
                if card.stage.is_none() {
                    let empty = Rect {
                        y: r.y + TITLE,
                        h: r.h - TITLE,
                        ..r
                    };
                    c.fill(empty, 10.0, CARD);
                    icon(c, icons::APP_WINDOW, empty, 28.0, SOFT);
                }
            }
        })
    }

    pub fn input(&mut self, input: &Input) -> Option<Do> {
        let at = |x: f32, y: f32| self.cards.iter().position(|c| c.place.contains(x, y));
        match *input {
            Input::Move(x, y) => {
                let over = at(x, y);
                if over != self.over {
                    self.over = over;
                    let _ = self.draw("");
                }
            }
            Input::Up(x, y) => {
                let card = &self.cards[at(x, y)?];
                let window = card.window.handle;
                return Some(if card.cross().contains(x, y) {
                    Do::Close(window)
                } else {
                    Do::Activate(window)
                });
            }
            _ => {}
        }
        None
    }

    /// Still the same windows?
    pub fn matches(&self, app: &App) -> bool {
        let shown = self.cards.iter().map(|c| c.window.handle);
        app.windows.iter().take(MOST).map(|w| w.handle).eq(shown)
    }
}

pub enum Do {
    Activate(isize),
    Close(isize),
}
