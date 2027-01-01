//! The panel over the arrow of the bar, with the notification icons of the programs that run.

use super::layout::{self, Area, Side};
use super::quick::{self, FAINT, SOFT, TEXT, accent, back, shift, style};
use super::shell;
use super::tray::{self, CELL, Click, Entry, Key};
use super::tray_host::{Icon, Shared, window};
use crate::logic::Rect;
use crate::look::Look;
use crate::panel::{Canvas, Input, Options, Panel, Text};
use crate::picture;
use crate::widgets::t;
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::Result;

const PICTURE: f32 = 20.0;
/// The bar and some air, which the panel leaves free.
const REST: f32 = 120.0;
/// Without any icon.
const EMPTY: (f32, f32) = (230.0, 48.0);
const TIP: f32 = 280.0;

struct Item {
    entry: Entry<Arc<Icon>>,
    picture: Option<ID2D1Bitmap>,
}

pub struct Icons {
    pub panel: Panel,
    pub bar: usize,
    /// When it closes, unless a second click comes before.
    pub close_at: Option<Instant>,
    shared: Arc<Shared>,
    items: Vec<Item>,
    from: (Side, Area, f32, i32),
    /// The icon that is lit, and whether the keyboard chose it.
    on: Option<Key>,
    keys: bool,
    clicked: Option<Key>,
    tip: Option<Panel>,
    fr: bool,
}

/// Most icons are drawn for a dark bar, as that of Windows often is: no pale panel under them.
fn ground() -> Option<Look> {
    quick::look().filter(|l| !l.pale())
}

fn whole(c: &Canvas) -> Rect {
    Rect {
        x: 0.0,
        y: 0.0,
        w: c.w,
        h: c.h,
    }
}

impl Icons {
    pub fn open(
        bar: usize,
        from: (Side, Area, f32, i32),
        fr: bool,
        shared: Arc<Shared>,
    ) -> Result<Icons> {
        let panel = Panel::new(Options {
            keyboard: true,
            look: ground(),
            ..Default::default()
        })?;
        let mut icons = Icons {
            panel,
            bar,
            close_at: None,
            shared,
            items: Vec::new(),
            from,
            on: None,
            keys: false,
            clicked: None,
            tip: None,
            fr,
        };
        icons.refresh()?;
        Ok(icons)
    }

    /// Reads the icons again, and draws.
    pub fn refresh(&mut self) -> Result<()> {
        let (side, screen, scale, at) = self.from;
        let mut entries = self.shared.icons();
        let room = (screen[3] - screen[1]) as f32 / scale - REST;
        entries.truncate(tray::fit(entries.len(), room));
        let mut old = std::mem::take(&mut self.items);
        for entry in entries {
            let same = |i: &Item| match (&i.entry.icon, &entry.icon) {
                (Some(a), Some(b)) => Arc::ptr_eq(a, b),
                _ => false,
            };
            let known = old.iter().position(same);
            let picture = match known {
                Some(i) => old.swap_remove(i).picture,
                None => entry.icon.as_ref().and_then(|icon| {
                    let png = picture::of_icon(icon.handle()).ok()?;
                    self.panel.load(&png).ok()
                }),
            };
            self.items.push(Item { entry, picture });
        }
        let n = self.items.len();
        let (w, h) = if n == 0 { EMPTY } else { tray::size(n) };
        let (x, y) = layout::flyout(side, screen, scale, at, w, h);
        self.panel.place(x, y, w, h)?;
        let places = self.items.iter().enumerate();
        let places = places.map(|(i, item)| (item.entry.key, self.pixels(i)));
        self.shared.place(places.collect());
        self.draw()
    }

    /// The place of an icon on the desktop.
    fn pixels(&self, i: usize) -> Area {
        let mut corner = RECT::default();
        let _ = unsafe { GetWindowRect(self.panel.window, &mut corner) };
        let (r, scale) = (tray::cell(i), self.panel.scale());
        let px = |from: i32, at: f32| from + (at * scale).round() as i32;
        [
            px(corner.left, r.x),
            px(corner.top, r.y),
            px(corner.left, r.x + r.w),
            px(corner.top, r.y + r.h),
        ]
    }

    fn lit(&self) -> Option<usize> {
        let on = self.on?;
        self.items.iter().position(|i| i.entry.key.same(&on))
    }

    fn draw(&mut self) -> Result<()> {
        let (items, lit, keys, fr) = (&self.items, self.lit(), self.keys, self.fr);
        let look = Text {
            wrap: true,
            ..style(12.5, TEXT)
        };
        let text = lit.map_or("", |i| items[i].entry.tip.as_str());
        let mut room = (0.0, 0.0);
        self.panel.draw(|c| {
            back(c, whole(c), 14.0);
            if items.is_empty() {
                let r = Rect {
                    x: 16.0,
                    w: c.w - 32.0,
                    ..whole(c)
                };
                let none = t(fr, "Aucune icône pour l'instant.", "No icons for now.");
                c.text(none, r, &style(13.0, SOFT));
            }
            for (i, item) in items.iter().enumerate() {
                let r = tray::cell(i);
                if lit == Some(i) {
                    let around = Rect {
                        x: r.x + 4.0,
                        y: r.y + 4.0,
                        w: r.w - 8.0,
                        h: r.h - 8.0,
                    };
                    c.fill(around, 9.0, FAINT);
                    if keys {
                        c.outline(around, 9.0, 1.5, accent());
                    }
                }
                let place = Rect {
                    x: r.x + (CELL - PICTURE) / 2.0,
                    y: r.y + (CELL - PICTURE) / 2.0,
                    w: PICTURE,
                    h: PICTURE,
                };
                match &item.picture {
                    Some(picture) => c.picture(picture, place, 1.0),
                    None => c.fill(place, 5.0, SOFT),
                }
            }
            room = c.measure(text, TIP, &look);
        })?;
        let Some(i) = lit.filter(|_| !text.is_empty()) else {
            if let Some(tip) = &self.tip {
                tip.hide();
            }
            return Ok(());
        };
        let (w, h) = (room.0.ceil() + 21.0, room.1.ceil() + 13.0);
        let ([left, top, right, _], scale) = (self.pixels(i), self.panel.scale());
        let ([from, high, to, _], px) = (self.from.1, |v: f32| (v * scale).round() as i32);
        let x = (left + right - px(w)) / 2;
        let x = x.min(to - px(w + 4.0)).max(from + px(4.0));
        let y = (top - px(h)).max(high);
        if self.tip.is_none() {
            self.tip = Some(Panel::new(Options {
                click_through: true,
                look: ground(),
                ..Default::default()
            })?);
        }
        let Some(tip) = &mut self.tip else {
            return Ok(());
        };
        tip.place(x, y, w, h)?;
        tip.draw(|c| {
            back(c, whole(c), 8.0);
            let r = Rect {
                x: 10.0,
                y: 6.0,
                w: c.w - 20.0,
                h: c.h - 12.0,
            };
            c.text(text, r, &look);
        })
    }

    /// Whether the panel has to close.
    pub fn input(&mut self, input: Input) -> bool {
        let at = |x, y| tray::at(self.items.len(), x, y);
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let pointer = (p.x, p.y);
        match input {
            Input::Blur | Input::Close | Input::Key(VK_ESCAPE) => return true,
            Input::Move(x, y) => {
                let over = at(x, y);
                if over != self.lit() || self.keys {
                    self.light(over, false);
                    if let Some(i) = over {
                        self.send(i, Click::Hover, pointer);
                    }
                }
            }
            Input::Leave if !self.keys => self.light(None, false),
            Input::Up(x, y) => {
                let Some(i) = at(x, y) else { return false };
                let key = self.items[i].entry.key;
                if self.close_at.is_some() && self.clicked == Some(key) {
                    self.send(i, Click::Double, pointer);
                    return true;
                }
                self.send(i, Click::Left, pointer);
                let wait = Duration::from_millis(unsafe { GetDoubleClickTime() } as u64);
                self.close_at = Some(Instant::now() + wait);
            }
            Input::RightUp(x, y) | Input::MiddleUp(x, y) => {
                let Some(i) = at(x, y) else { return false };
                let right = matches!(input, Input::RightUp(..));
                let click = if right { Click::Right } else { Click::Middle };
                self.send(i, click, pointer);
                return true;
            }
            Input::Key(key @ (VK_RETURN | VK_SPACE | VK_APPS)) => {
                let Some(i) = self.lit() else { return false };
                let menu = key == VK_APPS;
                let click = if menu { Click::Menu } else { Click::Choose };
                let [left, top, ..] = self.pixels(i);
                self.send(i, click, (left, top));
                return true;
            }
            Input::Key(key) => {
                let (by, down) = match key {
                    VK_LEFT => (-1, 0),
                    VK_TAB if shift() => (-1, 0),
                    VK_RIGHT | VK_TAB => (1, 0),
                    VK_UP => (0, -1),
                    VK_DOWN => (0, 1),
                    _ => return false,
                };
                let to = tray::step(self.lit(), self.items.len(), by, down);
                self.light(to, true);
            }
            _ => {}
        }
        false
    }

    fn light(&mut self, i: Option<usize>, keys: bool) {
        self.on = i.map(|i| self.items[i].entry.key);
        self.keys = keys;
        if let Err(e) = self.draw() {
            crate::log(&format!("notification icons, panel: {e}"));
        }
    }

    // shortcut: Windows keeps our messages from programs that run as administrator, so clicks on
    // their icons do nothing; the right click on the arrow shows the taskbar of Windows for them.
    fn send(&mut self, i: usize, click: Click, at: (i32, i32)) {
        let entry = &self.items[i].entry;
        let to = window(entry.key.window);
        // Windows Security does not tell its callback again when asked for its icon.
        if entry.callback == 0 && !matches!(click, Click::Hover | Click::Double | Click::Middle) {
            let mut process = 0;
            unsafe { GetWindowThreadProcessId(to, Some(&mut process)) };
            let program = shell::program(process, false).unwrap_or_default();
            if program
                .to_lowercase()
                .ends_with("\\securityhealthsystray.exe")
            {
                shell::open_page("windowsdefender:");
            }
            return;
        }
        // Below are the messages of Windows itself, that no icon has a reason to ask for.
        if entry.callback < WM_USER {
            return;
        }
        if click != Click::Hover {
            self.clicked = Some(entry.key);
            let mut process = 0;
            unsafe {
                GetWindowThreadProcessId(to, Some(&mut process));
                // Its menu or its window may come to the front.
                let _ = AllowSetForegroundWindow(process);
            }
        }
        for (wp, lp) in tray::messages(click, entry.version, entry.key.id, at) {
            let _ = unsafe { PostMessageW(Some(to), entry.callback, WPARAM(wp), LPARAM(lp)) };
        }
    }
}

impl Drop for Icons {
    fn drop(&mut self) {
        self.shared.close(self.clicked);
    }
}
