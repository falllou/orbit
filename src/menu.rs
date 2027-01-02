//! The menus of ORBIT, in place of those of Windows: drawn like the bar, with pictures, submenus and
//! the keyboard.
//!
//! `popup` answers once the menu is closed, as `TrackPopupMenu` does: the caller waits, and its
//! windows go on receiving what is not for the menu. Nothing is left once it is closed.

use crate::logic::Rect;

const PAD: f32 = 6.0;
const ROW: f32 = 32.0;
const LINE: f32 = 9.0;
/// Between the menu and what it opens from.
const GAP: f32 = 8.0;
/// How far a submenu covers the menu it comes from.
const OVER: f32 = 4.0;

/// A line of a menu.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Item {
    /// What `popup` answers.
    id: usize,
    /// Empty for a line that separates.
    text: String,
    /// One of `icons`.
    icon: &'static str,
    /// A dot of this colour in place of the picture.
    dot: Option<u32>,
    on: bool,
    off: bool,
    sub: Option<Vec<Item>>,
}

impl Item {
    pub fn act(id: usize, text: impl Into<String>) -> Item {
        let text: String = text.into();
        // The titles of other apps can be long, and hold anything.
        let text = text.chars().take(120).map(|c| match c {
            c if c.is_control() => ' ',
            c => c,
        });
        let text = Some(text.collect::<String>()).filter(|t| !t.is_empty());
        Item {
            id,
            text: text.unwrap_or_else(|| "…".into()),
            ..Item::default()
        }
    }

    pub fn sub(text: impl Into<String>, items: Vec<Item>) -> Item {
        Item {
            sub: Some(items),
            ..Item::act(0, text)
        }
    }

    pub fn line() -> Item {
        Item::default()
    }

    pub fn icon(self, icon: &'static str) -> Item {
        Item { icon, ..self }
    }

    pub fn dot(self, rgb: u32) -> Item {
        let dot = Some(rgb);
        Item { dot, ..self }
    }

    /// With a check mark.
    pub fn on(self, on: bool) -> Item {
        Item { on, ..self }
    }

    /// Shown, but not to be chosen.
    pub fn off(self, off: bool) -> Item {
        Item { off, ..self }
    }

    fn height(&self) -> f32 {
        if self.text.is_empty() { LINE } else { ROW }
    }

    fn live(&self) -> bool {
        !self.text.is_empty() && !self.off
    }
}

/// The top of each line, then the bottom of the last one.
fn tops(items: &[Item]) -> Vec<f32> {
    let mut y = PAD;
    let mut all = vec![y];
    for item in items {
        y += item.height();
        all.push(y);
    }
    all
}

/// The line at this height.
fn at(tops: &[f32], y: f32) -> Option<usize> {
    let next = tops.iter().position(|t| *t > y)?;
    (next + 1 < tops.len() || y < *tops.last()?).then_some(next.checked_sub(1)?)
}

/// The next line that can be chosen, going round. From none, the first or the last one.
fn step(items: &[Item], from: Option<usize>, back: bool) -> Option<usize> {
    let n = items.len();
    let from = from.unwrap_or(if back { 0 } else { n.wrapping_sub(1) });
    let order = (1..=n).map(|k| if back { from + n - k } else { from.wrapping_add(k) } % n);
    order.into_iter().find(|i| items[*i].live())
}

/// The next line that begins with this letter.
fn letter(items: &[Item], from: Option<usize>, c: char) -> Option<usize> {
    let small = |c: char| c.to_lowercase().next();
    let n = items.len();
    let from = from.map_or(0, |f| f + 1);
    let mut order = (0..n).map(|k| (from + k) % n);
    order.find(|i| items[*i].live() && items[*i].text.chars().next().and_then(small) == small(c))
}

/// Where a menu opens from, in pixels.
#[derive(Clone, Copy, Debug)]
enum From {
    Pointer(f32, f32),
    /// Beside this, never over it, in front of the place given.
    Beside(Rect, (f32, f32)),
    /// The menu it comes from, and the top of its line.
    Sub(Rect, f32),
}

/// The corner of a menu of this size on this screen, and the point it grows from. In pixels.
fn place(from: From, (w, h): (f32, f32), screen: Rect, scale: f32) -> ((f32, f32), (f32, f32)) {
    let (right, bottom) = (screen.x + screen.w, screen.y + screen.h);
    let inside = |x: f32, y: f32| {
        (
            x.min(right - w).max(screen.x),
            y.min(bottom - h).max(screen.y),
        )
    };
    match from {
        From::Pointer(x, y) => {
            let left = if x + w > right { x - w } else { x };
            let top = if y + h > bottom { y - h } else { y };
            (inside(left, top), (x, y))
        }
        From::Beside(r, (x, y)) => {
            let gap = GAP * scale;
            let above = (x - w / 2.0, r.y - gap - h);
            let below = (above.0, r.y + r.h + gap);
            let after = (r.x + r.w + gap, y - h / 2.0);
            let before = (r.x - gap - w, after.1);
            let fits = |p: &(f32, f32), tall: bool| match tall {
                true => p.1 >= screen.y && p.1 + h <= bottom,
                false => p.0 >= screen.x && p.0 + w <= right,
            };
            let mut all = [
                (above, true),
                (below, true),
                (after, false),
                (before, false),
            ];
            if r.h > r.w {
                all.rotate_left(2);
            }
            let (p, tall) = *(all.iter().find(|(p, tall)| fits(p, *tall))).unwrap_or(&all[0]);
            let p = inside(p.0, p.1);
            let grows = match tall {
                true => (x, if p.1 < r.y { p.1 + h } else { p.1 }),
                false => (if p.0 < r.x { p.0 + w } else { p.0 }, y),
            };
            (p, grows)
        }
        From::Sub(r, y) => {
            let over = OVER * scale;
            let after = r.x + r.w - over;
            let left = after + w > right;
            let x = if left { r.x - w + over } else { after };
            let p = inside(x, y - PAD * scale);
            (p, (if left { p.0 + w } else { p.0 }, y))
        }
    }
}

#[cfg(windows)]
pub use win::{close, popup, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::icons;
    use crate::logic::{Spring, notches};
    use crate::panel::{self, Canvas, Input, Options, Panel, color};
    use crate::taskbar::quick::{self, EDGE, SOFT, TEXT, accent, icon, style};
    use crate::taskbar::shell;
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::Result;
    use windows_numerics::Matrix3x2;

    const FRAME: Duration = Duration::from_millis(8);
    /// Pace at which a click elsewhere is looked for: no event tells it for another program.
    const LOOK: Duration = Duration::from_millis(30);
    /// A pointer that only passes opens nothing.
    const REST: Duration = Duration::from_millis(110);
    /// Longer with a submenu open: the way to it goes over other lines.
    const CROSS: Duration = Duration::from_millis(280);
    const WIDE: (f32, f32) = (180.0, 340.0);
    const RADIUS: f32 = 13.0;

    /// Counts the calls of `close`.
    static CLOSED: AtomicU32 = AtomicU32::new(0);

    /// From any thread: closes the open menu, if any.
    pub fn close() {
        CLOSED.fetch_add(1, Ordering::Relaxed);
    }

    /// The menu at the pointer, or beside a place of the desktop. 0 when nothing was chosen.
    pub fn popup(owner: HWND, items: &[Item], beside: Option<RECT>) -> usize {
        // Without the foreground, the keyboard would go elsewhere.
        let (before, focus) = unsafe { (GetForegroundWindow(), GetFocus()) };
        shell::take_foreground(owner);
        let _ = unsafe { SetFocus(Some(owner)) };
        let mut aside = Vec::new();
        let choice = run(owner, items, beside, &mut aside).unwrap_or_else(|e| {
            crate::log(&format!("menu: {e}"));
            0
        });
        panel::again(aside);
        unsafe {
            // Unless a click elsewhere chose another window, typing goes on where it was.
            if GetForegroundWindow() == owner {
                if before != owner {
                    let _ = SetForegroundWindow(before);
                } else if !focus.is_invalid() {
                    let _ = SetFocus(Some(focus));
                }
            }
        }
        choice
    }

    struct Sheet<'a> {
        panel: Panel,
        items: &'a [Item],
        tops: Vec<f32>,
        /// In pixels.
        area: Rect,
        /// In the units of `Canvas`, as all that follows.
        size: (f32, f32),
        grows: (f32, f32),
        /// Room on the left for the pictures.
        left: f32,
        scroll: f32,
        hover: Option<usize>,
        glow: Spring,
        open: Spring,
        dirty: bool,
    }

    enum Done {
        No,
        Chosen(usize),
        Closed,
    }

    fn screen_at(x: f32, y: f32) -> Rect {
        let p = POINT {
            x: x as i32,
            y: y as i32,
        };
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        unsafe {
            let monitor = MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST);
            let _ = GetMonitorInfoW(monitor, &mut info);
        }
        rect(info.rcWork)
    }

    fn rect(r: RECT) -> Rect {
        Rect {
            x: r.left as f32,
            y: r.top as f32,
            w: (r.right - r.left) as f32,
            h: (r.bottom - r.top) as f32,
        }
    }

    fn pointer() -> POINT {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        p
    }

    impl<'a> Sheet<'a> {
        fn new(items: &'a [Item], from: From, calm: bool) -> Result<Sheet<'a>> {
            let (x, y) = match from {
                From::Pointer(x, y) | From::Beside(_, (x, y)) => (x, y),
                From::Sub(r, y) => (r.x, y),
            };
            let mut panel = Panel::new(Options {
                look: quick::look(),
                ..Default::default()
            })?;
            // On its screen, thus at its scale.
            panel.place(x as i32, y as i32, 1.0, 1.0)?;
            let scale = panel.scale();
            let screen = screen_at(x, y);
            let pictured = |i: &Item| !i.icon.is_empty() || i.dot.is_some();
            let left = if items.iter().any(pictured) {
                40.0
            } else {
                PAD + 12.0
            };
            let texts = items.iter().map(|i| panel.measure(&i.text, &TEXTS).0);
            let w = texts.fold(0.0, f32::max).ceil() + left + 40.0;
            let w = w.clamp(WIDE.0, WIDE.1);
            let tops = tops(items);
            let most = screen.h / scale - 2.0 * GAP;
            let h = (tops[items.len()] + PAD).min(most.max(ROW));
            let pixels = ((w * scale).round(), (h * scale).round());
            let (corner, grows) = place(from, pixels, screen, scale);
            panel.place(corner.0 as i32, corner.1 as i32, w, h)?;
            let mut open = Spring::default();
            open.target = 1.0;
            if calm {
                open.snap();
            }
            Ok(Sheet {
                panel,
                items,
                tops,
                area: Rect {
                    x: corner.0,
                    y: corner.1,
                    w: pixels.0,
                    h: pixels.1,
                },
                size: (w, h),
                grows: (
                    (grows.0 - corner.0).clamp(0.0, pixels.0) / scale,
                    (grows.1 - corner.1).clamp(0.0, pixels.1) / scale,
                ),
                left,
                scroll: 0.0,
                hover: None,
                glow: Spring::default(),
                open,
                dirty: true,
            })
        }

        fn at(&self, y: f32) -> Option<usize> {
            at(&self.tops, y + self.scroll).filter(|i| self.items[*i].live())
        }

        /// How far the list can go up.
        fn most(&self) -> f32 {
            (self.tops[self.items.len()] + PAD - self.size.1).max(0.0)
        }

        fn point(&mut self, line: Option<usize>, calm: bool) {
            if line == self.hover {
                return;
            }
            if let Some(i) = line {
                self.glow.target = self.tops[i];
                if self.hover.is_none() || calm {
                    self.glow.snap();
                }
            }
            self.hover = line;
            self.dirty = true;
        }

        /// To this line by the keyboard: it may be out of sight.
        fn go(&mut self, line: Option<usize>, calm: bool) {
            let Some(i) = line else { return };
            self.point(line, calm);
            let (top, end) = (self.tops[i] - PAD, self.tops[i + 1] + PAD);
            self.scroll = self.scroll.max(end - self.size.1).min(top);
        }

        fn draw(&mut self) -> Result<()> {
            let open = self.open.pos.clamp(0.0, 1.0);
            let s = 0.9 + 0.1 * open;
            let grow = Matrix3x2 {
                m11: s,
                m12: 0.0,
                m21: 0.0,
                m22: s,
                m31: self.grows.0 * (1.0 - s),
                m32: self.grows.1 * (1.0 - s),
            };
            self.panel.fade = open;
            let (items, tops, scroll) = (self.items, &self.tops, self.scroll);
            let (left, glow, most) = (self.left, self.glow.pos, self.most());
            let hover = self.hover;
            self.panel.draw(|c| {
                unsafe { c.target.SetTransform(&grow) };
                let all = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: c.w,
                    h: c.h,
                };
                quick::back(c, all, RADIUS);
                let inside = Rect {
                    y: 1.0,
                    h: c.h - 2.0,
                    ..all
                };
                c.clip(inside, || {
                    if hover.is_some() {
                        let r = Rect {
                            x: PAD,
                            y: glow - scroll,
                            w: c.w - 2.0 * PAD,
                            h: ROW,
                        };
                        c.fill(r, RADIUS - PAD + 1.0, color(0xffffff, 0.09));
                    }
                    for (i, item) in items.iter().enumerate() {
                        let r = Rect {
                            x: 0.0,
                            y: tops[i] - scroll,
                            w: c.w,
                            h: item.height(),
                        };
                        if r.y + r.h > 0.0 && r.y < c.h {
                            line(c, item, r, left, hover == Some(i));
                        }
                    }
                });
                if most > 0.0 {
                    let room = c.h - 2.0 * RADIUS;
                    let h = (room * c.h / (c.h + most)).max(16.0);
                    let bar = Rect {
                        x: c.w - 4.5,
                        y: RADIUS + (room - h) * scroll / most,
                        w: 2.5,
                        h,
                    };
                    c.fill(bar, 1.25, color(0xffffff, 0.25));
                }
                unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
            })?;
            self.dirty = false;
            Ok(())
        }
    }

    const TEXTS: panel::Text = panel::Text {
        font: crate::fonts::Font::Text,
        size: 13.0,
        bold: false,
        align: panel::Align::Left,
        color: TEXT,
        wrap: false,
    };

    fn line(c: &Canvas, item: &Item, r: Rect, left: f32, hover: bool) {
        if item.text.is_empty() {
            let r = Rect {
                x: PAD + 8.0,
                y: r.y + r.h / 2.0 - 0.5,
                w: r.w - 2.0 * PAD - 16.0,
                h: 1.0,
            };
            return c.fill(r, 0.0, EDGE);
        }
        let faint = |mut c: panel::Color| {
            if item.off {
                c.a *= 0.4;
            }
            c
        };
        let side = |x: f32| Rect { x, w: 24.0, ..r };
        let picture = side(PAD + 5.0);
        if let Some(rgb) = item.dot {
            let middle = (picture.x + 12.0, r.y + r.h / 2.0);
            // As it is, and seen on black too.
            let c = &Canvas { look: None, ..*c };
            c.circle(middle, 6.5, color(0xffffff, 0.22));
            c.circle(middle, 5.5, color(rgb, 1.0));
        } else if !item.icon.is_empty() {
            let ink = if hover || item.on { TEXT } else { SOFT };
            icon(c, item.icon, picture, 15.0, faint(ink));
        }
        let text = Rect {
            x: left,
            w: r.w - left - 36.0,
            ..r
        };
        c.text(&item.text, text, &style(13.0, faint(TEXT)));
        let end = side(r.w - PAD - 28.0);
        if item.sub.is_some() {
            icon(c, icons::CHEVRON_RIGHT, end, 14.0, faint(SOFT));
        } else if item.on {
            icon(c, icons::CHECK, end, 15.0, faint(accent()));
        }
    }

    struct Menu<'a> {
        sheets: Vec<Sheet<'a>>,
        /// The line of the menu that opens, or closes, what follows it once the time is over.
        soon: Option<(usize, Option<usize>, Instant)>,
        calm: bool,
        wheel: i32,
    }

    impl<'a> Menu<'a> {
        /// Leaves only the submenu of this line after the menu of this rank.
        fn unfold(&mut self, rank: usize, line: Option<usize>, first: bool) -> Result<()> {
            self.soon = None;
            self.sheets.truncate(rank + 1);
            let Some(sheet) = self.sheets.get(rank) else {
                return Ok(());
            };
            let items: &'a [Item] = sheet.items;
            let Some((i, sub)) = line.and_then(|i| Some((i, items[i].sub.as_deref()?))) else {
                return Ok(());
            };
            if sub.is_empty() {
                return Ok(());
            }
            let y = sheet.area.y + (sheet.tops[i] - sheet.scroll) * sheet.panel.scale();
            let mut next = Sheet::new(sub, From::Sub(sheet.area, y), self.calm)?;
            if first {
                next.go(step(sub, None, false), self.calm);
            }
            self.sheets.push(next);
            Ok(())
        }

        fn choose(&mut self, rank: usize, i: usize, first: bool) -> Result<Done> {
            let item = &self.sheets[rank].items[i];
            if item.sub.is_none() {
                return Ok(Done::Chosen(item.id));
            }
            // Already open under the pointer: a click on it must not close it.
            if self.sheets.len() != rank + 2 || self.opened(rank) != Some(i) || first {
                self.unfold(rank, Some(i), first)?;
            }
            Ok(Done::No)
        }

        /// The line whose submenu is open.
        fn opened(&self, rank: usize) -> Option<usize> {
            let next = self.sheets.get(rank + 1)?.items.as_ptr();
            let of = |i: &Item| i.sub.as_ref().is_some_and(|s| s.as_ptr() == next);
            self.sheets[rank].items.iter().position(of)
        }

        fn hear(&mut self, rank: usize, input: Input) -> Result<Done> {
            let calm = self.calm;
            match input {
                Input::Move(_, y) => {
                    let line = self.sheets[rank].at(y);
                    self.sheets[rank].point(line, calm);
                    // The lines that lead here stay lit.
                    for before in 0..rank {
                        let line = self.opened(before);
                        self.sheets[before].point(line, calm);
                    }
                    let sub = line.filter(|i| self.sheets[rank].items[*i].sub.is_some());
                    if self.opened(rank) == sub {
                        self.soon = None;
                    } else if self.soon.is_none_or(|s| (s.0, s.1) != (rank, sub)) {
                        let open = self.sheets.len() > rank + 1;
                        let rest = if open { CROSS } else { REST };
                        self.soon = Some((rank, sub, Instant::now() + rest));
                    }
                }
                Input::Leave => {
                    let line = self.opened(rank);
                    self.sheets[rank].point(line, calm);
                    self.soon = None;
                }
                Input::Up(x, y) | Input::RightUp(x, y) => {
                    let sheet = &self.sheets[rank];
                    let inside = (0.0..sheet.size.0).contains(&x);
                    if let Some(i) = sheet.at(y).filter(|_| inside) {
                        return self.choose(rank, i, false);
                    }
                }
                Input::Wheel(delta) => {
                    let lines = notches(&mut self.wheel, delta);
                    let sheet = &mut self.sheets[rank];
                    let to = (sheet.scroll + lines as f32 * ROW).clamp(0.0, sheet.most());
                    if to != sheet.scroll {
                        (sheet.scroll, sheet.dirty) = (to, true);
                        sheet.point(None, calm);
                        self.unfold(rank, None, false)?;
                    }
                }
                Input::Key(key) => return self.key(key),
                Input::Text(c) if c != ' ' => {
                    self.soon = None;
                    if let Some(sheet) = self.sheets.last_mut() {
                        sheet.go(letter(sheet.items, sheet.hover, c), calm);
                    }
                }
                Input::Close => return Ok(Done::Closed),
                _ => {}
            }
            Ok(Done::No)
        }

        /// The keyboard is on the last menu that opened.
        fn key(&mut self, key: VIRTUAL_KEY) -> Result<Done> {
            let (calm, rank) = (self.calm, self.sheets.len() - 1);
            self.soon = None;
            let sheet = &mut self.sheets[rank];
            let (items, now) = (sheet.items, sheet.hover);
            match key {
                VK_DOWN | VK_TAB => sheet.go(step(items, now, false), calm),
                VK_UP => sheet.go(step(items, now, true), calm),
                VK_HOME => sheet.go(step(items, None, false), calm),
                VK_END => sheet.go(step(items, None, true), calm),
                VK_RETURN | VK_SPACE => {
                    if let Some(i) = now {
                        return self.choose(rank, i, true);
                    }
                }
                VK_RIGHT => {
                    if let Some(i) = now.filter(|i| items[*i].sub.is_some()) {
                        return self.choose(rank, i, true);
                    }
                }
                VK_LEFT | VK_ESCAPE if rank > 0 => {
                    self.sheets.pop();
                }
                VK_ESCAPE | VK_APPS => return Ok(Done::Closed),
                _ => {}
            }
            Ok(Done::No)
        }

        /// Draws what changed. Whether something still moves.
        fn animate(&mut self, dt: f32) -> Result<bool> {
            let mut moving = false;
            for sheet in &mut self.sheets {
                if sheet.open.moving() || sheet.glow.moving() {
                    // A menu is there at once: faster than what the bar does.
                    sheet.open.step(dt * 1.6);
                    sheet.glow.step(dt * 1.8);
                    sheet.dirty = true;
                    moving = true;
                }
                if sheet.dirty {
                    sheet.draw()?;
                }
            }
            Ok(moving)
        }
    }

    /// Is a button of the mouse down, and was one pressed since the last call?
    fn buttons() -> (bool, bool) {
        // All of them are asked: the answer forgets the press.
        let all = [VK_LBUTTON, VK_RBUTTON, VK_MBUTTON];
        let all = all.map(|k| unsafe { GetAsyncKeyState(k.0 as i32) } as u16);
        let any = |bit| all.iter().any(|s| s & bit != 0);
        (any(0x8000), any(1))
    }

    fn run(
        owner: HWND,
        items: &[Item],
        beside: Option<RECT>,
        aside: &mut Vec<(HWND, Input)>,
    ) -> Result<usize> {
        if items.is_empty() {
            return Ok(0);
        }
        let closed = CLOSED.load(Ordering::Relaxed);
        let mut last = pointer();
        let p = (last.x as f32, last.y as f32);
        let from = match beside.map(rect) {
            None => From::Pointer(p.0, p.1),
            Some(r) if r.contains(p.0, p.1) => From::Beside(r, p),
            Some(r) => From::Beside(r, (r.x + r.w / 2.0, r.y + r.h / 2.0)),
        };
        quick::read_accent();
        let calm = shell::calm();
        let mut menu = Menu {
            sheets: vec![Sheet::new(items, from, calm)?],
            soon: None,
            calm,
            wheel: 0,
        };
        let mut front = unsafe { GetForegroundWindow() };
        // The button that opened the menu may still be down.
        let mut free = !buttons().0;
        let mut before = Instant::now();
        loop {
            let now = Instant::now();
            let moving = menu.animate((now - before).as_secs_f32().min(0.03))?;
            before = now;
            let windows: Vec<HWND> = menu.sheets.iter().map(|s| s.panel.window).collect();
            let mut wait = if moving { FRAME } else { LOOK };
            if let Some((.., due)) = menu.soon {
                wait = wait.min(due.saturating_duration_since(now));
            }
            let Some(events) = panel::wait_in(&windows, wait) else {
                // For the loop of the caller, which ends too.
                unsafe { PostQuitMessage(0) };
                return Ok(0);
            };
            for (window, input) in events {
                let rank = menu.sheets.iter().position(|s| s.panel.window == window);
                let Some(rank) = rank else {
                    // Of a submenu that just closed, or of another window.
                    if !windows.contains(&window) {
                        aside.push((window, input));
                    }
                    continue;
                };
                // Windows also tells it when a menu comes under a pointer that is still.
                if let Input::Move(..) = input {
                    let p = pointer();
                    if p == last {
                        continue;
                    }
                    last = p;
                }
                match menu.hear(rank, input)? {
                    Done::No => {}
                    Done::Chosen(id) => return Ok(id),
                    Done::Closed => return Ok(0),
                }
            }
            if let Some((rank, line, due)) = menu.soon
                && Instant::now() >= due
            {
                menu.unfold(rank, line, false)?;
            }
            let (down, pressed) = buttons();
            if !free {
                free = !down;
            } else if down || pressed {
                let under = unsafe { WindowFromPoint(pointer()) };
                if !menu.sheets.iter().any(|s| s.panel.window == under) {
                    return Ok(0);
                }
            }
            let ahead = unsafe { GetForegroundWindow() };
            // Windows may take a moment to give it to the owner.
            if ahead == owner {
                front = owner;
            }
            let lost = ahead != front && !ahead.is_invalid();
            if lost || CLOSED.load(Ordering::Relaxed) != closed {
                return Ok(0);
            }
        }
    }

    /// `--probe-menu`: pictures of a menu and of its submenus in %TEMP%. With `show`, the menu at the
    /// pointer instead, and in the log what was chosen.
    pub fn probe() -> Result<()> {
        quick::read_accent();
        let sizes = vec![
            Item::act(1, "Petit"),
            Item::act(2, "Moyen").on(true),
            Item::act(3, "Grand"),
        ];
        let colors = vec![
            Item::act(4, "Miel").dot(0xffd27a),
            Item::act(5, "Lavande").dot(0xb9a5ff).on(true),
            Item::act(6, "Noir").dot(0x141416),
        ];
        let long = (0..80).map(|n| Item::act(10 + n, format!("App numéro {n}")).icon(icons::STAR));
        let items = vec![
            Item::act(7, "Modifier…").icon(icons::PENCIL),
            Item::sub("Taille", sizes).icon(icons::MAXIMIZE),
            Item::sub("Couleur", colors).icon(icons::PALETTE),
            Item::sub("Regrouper avec", long.collect()).icon(icons::FOLDER),
            Item::act(8, "Verrouiller").icon(icons::LOCK).on(true),
            Item::line(),
            Item::act(9, "Pas maintenant").icon(icons::POWER).off(true),
            Item::act(
                9,
                "Un titre de fenêtre bien trop long pour tenir en entier ici",
            )
            .icon(icons::APP_WINDOW),
        ];
        if std::env::args().any(|a| a == "show") {
            let owner = Panel::new(Options::default())?;
            let choice = popup(owner.window, &items, None);
            crate::log(&format!("menu: {choice} chosen"));
            return Ok(());
        }
        let mut menu = Menu {
            sheets: vec![Sheet::new(&items, From::Pointer(300.0, 200.0), true)?],
            soon: None,
            calm: true,
            wheel: 0,
        };
        for (n, line) in [1, 2, 3].into_iter().enumerate() {
            menu.sheets[0].point(Some(line), true);
            menu.unfold(0, Some(line), true)?;
            menu.animate(0.0)?;
            for (rank, sheet) in menu.sheets.iter().enumerate() {
                let name = format!("orbit-menu-{n}-{rank}.bmp");
                sheet.panel.save(&std::env::temp_dir().join(name))?;
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SCREEN: Rect = Rect {
        x: 0.0,
        y: 0.0,
        w: 1000.0,
        h: 800.0,
    };

    fn items() -> Vec<Item> {
        vec![
            Item::act(1, "Ouvrir").off(true),
            Item::act(2, "Épingler"),
            Item::line(),
            Item::act(3, "Éteindre"),
            Item::act(4, "Fermer").off(true),
        ]
    }

    #[test]
    fn finds_the_line_under_the_pointer() {
        let tops = tops(&items());
        assert_eq!(at(&tops, 2.0), None);
        assert_eq!(at(&tops, PAD), Some(0));
        assert_eq!(at(&tops, PAD + 1.5 * ROW), Some(1));
        assert_eq!(at(&tops, PAD + 2.0 * ROW + 1.0), Some(2));
        assert_eq!(at(&tops, tops[5] - 1.0), Some(4));
        assert_eq!(at(&tops, tops[5] + 1.0), None);
    }

    #[test]
    fn the_keyboard_goes_round_what_can_be_chosen() {
        let all = items();
        assert_eq!(step(&all, None, false), Some(1));
        assert_eq!(step(&all, None, true), Some(3));
        assert_eq!(step(&all, Some(1), false), Some(3));
        assert_eq!(step(&all, Some(3), false), Some(1));
        assert_eq!(step(&all, Some(1), true), Some(3));
        assert_eq!(step(&all[..1], None, false), None);
        assert_eq!(step(&[], None, true), None);
        assert_eq!(letter(&all, None, 'é'), Some(1));
        assert_eq!(letter(&all, Some(1), 'É'), Some(3));
        assert_eq!(letter(&all, Some(3), 'é'), Some(1));
        assert_eq!(letter(&all, None, 'f'), None);
    }

    #[test]
    fn a_text_of_another_app_stays_a_line() {
        assert_eq!(Item::act(1, "a\nb").text, "a b");
        assert!(Item::act(1, "").live());
        assert_eq!(Item::act(1, "x".repeat(5000)).text.len(), 120);
    }

    #[test]
    fn opens_where_there_is_room() {
        let size = (200.0, 300.0);
        let at = |from| place(from, size, SCREEN, 1.0).0;
        assert_eq!(at(From::Pointer(100.0, 100.0)), (100.0, 100.0));
        assert_eq!(at(From::Pointer(900.0, 700.0)), (700.0, 400.0));
        // Over a bar at the bottom, beside one on a side.
        let bar = Rect {
            x: 200.0,
            y: 740.0,
            w: 600.0,
            h: 60.0,
        };
        assert_eq!(at(From::Beside(bar, (500.0, 770.0))), (400.0, 432.0));
        let left = Rect {
            x: 0.0,
            y: 340.0,
            w: 60.0,
            h: 120.0,
        };
        assert_eq!(at(From::Beside(left, (30.0, 400.0))), (68.0, 250.0));
        let right = Rect { x: 940.0, ..left };
        assert_eq!(at(From::Beside(right, (970.0, 400.0))), (732.0, 250.0));
        let menu = Rect {
            x: 100.0,
            y: 100.0,
            w: 200.0,
            h: 300.0,
        };
        assert_eq!(at(From::Sub(menu, 150.0)), (296.0, 144.0));
        let menu = Rect { x: 700.0, ..menu };
        assert_eq!(at(From::Sub(menu, 700.0)), (504.0, 500.0));
    }
}
