//! Pure logic: no Windows calls, so it is tested on any platform.

use std::time::{Duration, Instant};

pub const VIEW_W: f32 = 640.0;
/// Holds the tallest card at the largest distance from the edge.
pub const VIEW_H: f32 = 512.0;
pub const CARD_W: f32 = 500.0;
/// Where the content of a tab starts, under the icons.
pub const TOP: f32 = 34.0;
/// Between the content and the sides of the card.
pub const SIDE: f32 = 16.0;
const INSIDE: f32 = CARD_W - 2.0 * SIDE;
const CARD_RADIUS: f32 = 40.0;
const PILL_H: f32 = 34.0;
/// Room left on a side.
const SIDE_GAP: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub fn contains(&self, x: f32, y: f32) -> bool {
        x >= self.x && x < self.x + self.w && y >= self.y && y < self.y + self.h
    }
}

/// Spring that drives the island from closed (0) to open (1).
#[derive(Default)]
pub struct Spring {
    pub pos: f32,
    vel: f32,
    pub target: f32,
}

impl Spring {
    const STIFFNESS: f32 = 340.0;
    const DAMPING: f32 = 30.0;

    pub fn step(&mut self, dt: f32) {
        self.step_with(dt, Self::DAMPING);
    }

    /// Goes past its target and comes back, as a drop of water does.
    pub fn wobble(&mut self, dt: f32) {
        self.step_with(dt, 24.0);
    }

    /// In units of the target for each second.
    pub fn speed(&self) -> f32 {
        self.vel
    }

    fn step_with(&mut self, dt: f32, damping: f32) {
        // Fixed sub-steps keep the motion identical at 60 Hz and 240 Hz, and stable after a hitch.
        let mut left = dt.clamp(0.0, 0.1);
        while left > 0.0 {
            let h = left.min(0.002);
            self.vel += ((self.target - self.pos) * Self::STIFFNESS - self.vel * damping) * h;
            self.pos += self.vel * h;
            left -= h;
        }
        // Far from 0, a position in pixels cannot get as close: it would never end.
        let near = 0.001 * (self.target.abs() / 100.0).max(1.0);
        if (self.target - self.pos).abs() < near && self.vel.abs() < 10.0 * near {
            self.snap();
        }
    }

    pub fn snap(&mut self) {
        self.pos = self.target;
        self.vel = 0.0;
    }

    pub fn moving(&self) -> bool {
        self.pos != self.target || self.vel != 0.0
    }
}

/// What is left of the closed island over a window: small enough to leave its title bar alone.
pub const HANDLE: (f32, f32) = (64.0, 5.0);

/// `size` made larger or smaller, never wider than the open card.
pub fn resized(size: (f32, f32), factor: f32) -> (f32, f32) {
    let factor = factor.min(CARD_W / size.0);
    (size.0 * factor, size.1 * factor)
}

/// Size of the closed island: for the time alone, a title, or a sentence that shows briefly.
pub fn closed_size(title: bool, flash: Option<&str>) -> (f32, f32) {
    let w = match flash {
        Some(text) if text.chars().count() > 22 => 340.0,
        Some(_) => 210.0,
        None if title => 210.0,
        None => 92.0,
    };
    (w, PILL_H)
}

/// Left edge of the open card inside the view. `side`: -1 left, 0 centre, 1 right.
pub fn card_x(side: i8) -> f32 {
    let room = (VIEW_W - CARD_W) / 2.0;
    room + side as f32 * (room - SIDE_GAP)
}

/// Left edge of the view on a screen: it touches the edge the island is on.
pub fn view_x(screen: i32, view: i32, side: i8) -> i32 {
    (screen - view) * (side as i32 + 1) / 2
}

/// Island rectangle inside the view, and its corner radius, for an opening progress.
/// `height` is that of the open card, `gap` the distance from the top edge.
pub fn island(
    progress: f32,
    closed: (f32, f32),
    height: f32,
    notch: bool,
    side: i8,
    gap: f32,
) -> (Rect, f32) {
    let mix = |a: f32, b: f32| a + (b - a) * progress;
    let w = mix(closed.0, CARD_W);
    let h = mix(closed.1, height);
    let y = if notch {
        0.0
    } else if closed == HANDLE {
        mix(0.0, gap)
    } else {
        gap
    };
    let rect = Rect {
        // On a side, the island grows away from that edge.
        x: card_x(side) + (CARD_W - w) * (side as f32 + 1.0) / 2.0,
        y,
        w,
        h,
    };
    (rect, mix(closed.1 / 2.0, CARD_RADIUS).min(h / 2.0))
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    Previous,
    PlayPause,
    Next,
    /// Fraction of the track, 0 to 1.
    Seek(f32),
}

pub const COVER: Rect = rect(18.0, 38.0, 94.0, 94.0);
pub const BUTTON_Y: f32 = 88.0;
pub const BUTTONS: [(f32, Action); 3] = [
    (332.0, Action::Previous),
    (388.0, Action::PlayPause),
    (444.0, Action::Next),
];
pub const BUTTON_R: f32 = 23.0;
pub const BAR: Rect = rect(20.0, 152.0, 460.0, 5.0);
/// Changes how the music is drawn.
pub const STYLE: Rect = rect(456.0, 8.0, 30.0, 30.0);
pub const MUTE: Rect = rect(172.0, 172.0, 28.0, 26.0);
pub const VOLUME: Rect = rect(204.0, 183.0, 104.0, 4.0);

const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tab {
    #[default]
    Music,
    Sites,
    Notices,
    Agents,
    Shelf,
    Clipboard,
    Board,
    Controls,
    Tools,
    Phone,
    Calls,
    Lyrics,
    Day,
}

/// In the order of `Tab`.
pub const TABS: [Tab; 13] = [
    Tab::Music,
    Tab::Sites,
    Tab::Notices,
    Tab::Agents,
    Tab::Shelf,
    Tab::Clipboard,
    Tab::Board,
    Tab::Controls,
    Tab::Tools,
    Tab::Phone,
    Tab::Calls,
    Tab::Lyrics,
    Tab::Day,
];

impl Tab {
    /// Height of the open card that shows it. See `card_height` for those that hold a list.
    pub fn height(self) -> f32 {
        match self {
            Tab::Music => 210.0,
            Tab::Lyrics => 210.0,
            Tab::Sites => 282.0,
            Tab::Notices => 280.0,
            Tab::Agents => 244.0,
            Tab::Shelf => 196.0,
            Tab::Clipboard => 246.0,
            Tab::Board => 250.0,
            Tab::Day => 246.0,
            Tab::Controls => 250.0,
            Tab::Tools => 336.0,
            Tab::Phone => 275.0,
            Tab::Calls => 222.0,
        }
    }

    /// Drawn by a module of its own, which also answers its clicks.
    pub fn is_pane(self) -> bool {
        matches!(self, Tab::Sites | Tab::Board | Tab::Phone | Tab::Calls)
    }
}

/// Those to show, with the home in the middle. Of an odd number, the one more goes before it:
/// the settings follow the last one.
pub fn centred(mut tabs: Vec<Tab>) -> Vec<Tab> {
    if let Some(i) = tabs.iter().position(|t| *t == Tab::Board) {
        tabs.remove(i);
        tabs.insert(tabs.len().div_ceil(2), Tab::Board);
    }
    tabs
}

/// The tab a closed island opens on. `last` is the one to come back to, if the user wants that.
pub fn opening(tabs: &[Tab], last: Option<Tab>, music: bool) -> Tab {
    let wanted = [music.then_some(Tab::Music), last, Some(Tab::Board)];
    let mut wanted = wanted.into_iter().flatten();
    wanted.find(|t| tabs.contains(t)).unwrap_or_default()
}

/// The tab after this one, or before. After the last comes the first.
pub fn beside(tabs: &[Tab], tab: Tab, next: bool) -> Tab {
    let i = tabs.iter().position(|t| *t == tab).unwrap_or(0);
    let step = if next { 1 } else { tabs.len().max(1) - 1 };
    tabs.get((i + step) % tabs.len().max(1))
        .copied()
        .unwrap_or(tab)
}

/// Between two tabs under the wheel, or two notches would fly past one.
const TURN: Duration = Duration::from_millis(150);
/// Without a notch, before the wheel that moved a list may change the tab.
const REST: Duration = Duration::from_millis(400);

/// Decides which notches of the wheel change the tab.
#[derive(Default)]
pub struct TabWheel {
    last: Option<Instant>,
    /// The last notch was for a list.
    list: bool,
}

impl TabWheel {
    /// A notch came. `used`: what is under the pointer took it. True to change the tab.
    pub fn turns(&mut self, used: bool, now: Instant) -> bool {
        let since = self.last.map(|l| now.saturating_duration_since(l));
        let wait = if self.list { REST } else { TURN };
        let soon = since.is_some_and(|s| s < wait);
        if used || !soon || self.list {
            self.last = Some(now);
        }
        self.list = used || self.list && soon;
        !used && !soon
    }
}

/// Between two icons of the top of the card.
const ICON: f32 = 28.0;
/// Around the line before the settings.
const BREAK: f32 = 14.0;

/// The icon of the `i`th of `n` tabs.
pub fn tab_rect(i: usize, n: usize) -> Rect {
    let all = (n + 1) as f32 * ICON + BREAK;
    let x = (CARD_W - all) / 2.0 + i as f32 * ICON;
    rect(x, 3.0, ICON, ICON)
}

/// The icon that opens the settings, after those of `n` tabs.
pub fn settings_rect(n: usize) -> Rect {
    let r = tab_rect(n, n);
    Rect {
        x: r.x + BREAK,
        ..r
    }
}

/// Where a tab puts the cards of its list.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub first: Rect,
    pub gap: f32,
    /// Seen at once. Of those that go across, the last column is cut by the side of the card.
    pub columns: usize,
    pub lines: usize,
    /// Fills a column before the next one, and scrolls to the side.
    pub across: bool,
}

impl Grid {
    /// `dense`: two lines of smaller copies. `empty`: there is only something to offer.
    pub fn new(tab: Tab, dense: bool, empty: bool) -> Grid {
        let (y, h, gap, columns, lines) = match tab {
            Tab::Lyrics => (38.0, 30.0, 2.0, 1, 5),
            Tab::Notices => (38.0, 60.0, 6.0, 1, 3),
            Tab::Agents if empty => (178.0, 42.0, 8.0, 2, 1),
            Tab::Agents => (38.0, 58.0, 6.0, 1, 3),
            Tab::Clipboard if dense => (70.0, 76.0, 8.0, 4, 2),
            Tab::Clipboard => (70.0, 160.0, 8.0, 4, 1),
            Tab::Shelf => (72.0, 108.0, 8.0, 5, 1),
            Tab::Tools => (230.0, 42.0, 6.0, 2, 2),
            _ => (38.0, 44.0, 5.0, 1, 4),
        };
        let across = matches!(tab, Tab::Clipboard | Tab::Shelf);
        let whole = if across { columns - 1 } else { columns } as f32;
        // Leaves a part of the next column in sight.
        let w = if across { INSIDE - 14.0 } else { INSIDE };
        Grid {
            first: rect(SIDE, y, (w + gap) / whole - gap, h),
            gap,
            columns,
            lines,
            across,
        }
    }

    /// Without the lines that `count` things leave empty.
    pub fn fit(mut self, count: usize) -> Grid {
        if !self.across {
            self.lines = count.div_ceil(self.columns).clamp(1, self.lines);
        }
        self
    }

    /// Under the last line, or a sentence in their place.
    fn end(&self) -> f32 {
        self.first.y + self.lines as f32 * (self.first.h + self.gap) - self.gap
    }

    /// The tiles of the controls, beside the gauges, or the list that one of them holds.
    pub fn controls(gauges: usize, unfolded: bool) -> Grid {
        let x = gauges as f32 * (GAUGE_W + 8.0);
        let (h, gap, columns, lines) = if unfolded {
            (34.0, 4.6, 1, 4)
        } else {
            (71.0, 8.0, 3, 2)
        };
        let w = (INSIDE - x + gap) / columns as f32 - gap;
        Grid {
            first: rect(SIDE + x, 38.0, w, h),
            gap,
            columns,
            lines,
            across: false,
        }
    }

    pub fn shown(&self) -> usize {
        self.columns * self.lines
    }

    /// The `i`th visible place.
    pub fn cell(&self, i: usize) -> Rect {
        let (column, line) = if self.across {
            (i / self.lines, i % self.lines)
        } else {
            (i % self.columns, i / self.columns)
        };
        Rect {
            x: self.first.x + column as f32 * (self.first.w + self.gap),
            y: self.first.y + line as f32 * (self.first.h + self.gap),
            ..self.first
        }
    }

    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        (0..self.shown()).find(|&i| x < CARD_W && self.cell(i).contains(x, y))
    }

    /// First visible place after a move by `steps` lines, or columns: it never goes past the end,
    /// and is always the first of its line.
    pub fn scroll(&self, first: usize, steps: i32, count: usize) -> usize {
        let (each, whole) = if self.across {
            (self.lines, self.columns - 1)
        } else {
            (self.columns, self.lines)
        };
        let last = count.div_ceil(each).saturating_sub(whole);
        (first / each)
            .saturating_add_signed(steps as isize)
            .min(last)
            * each
    }

    /// How far a button of `page` goes, in `scroll` steps.
    pub fn step(&self) -> i32 {
        if self.across {
            self.columns as i32 - 1
        } else {
            self.lines as i32
        }
    }

    /// The buttons over the sides of a list that goes across, or under the end of another.
    pub fn page(&self, next: bool) -> Rect {
        if !self.across {
            const D: f32 = 26.0;
            let x = CARD_W - SIDE - D - if next { 0.0 } else { PAGES };
            return rect(x, self.end() + 12.0, D, D);
        }
        const D: f32 = 32.0;
        let height = self.lines as f32 * (self.first.h + self.gap) - self.gap;
        let y = self.first.y + (height - D) / 2.0;
        rect(if next { CARD_W - D - 8.0 } else { 8.0 }, y, D, D)
    }
}

/// Between the two buttons that turn the pages of a list.
const PAGES: f32 = 100.0;

/// Which things of the list are in sight, such as "4-6 / 9". `None` when all are.
pub fn pages(grid: &Grid, first: usize, count: usize) -> Option<String> {
    let last = (first + grid.shown()).min(count);
    (count > grid.shown()).then(|| format!("{}-{last} / {count}", first + 1))
}

/// What a list says when it is empty: as high as one of its lines.
pub fn note_rect(tab: Tab) -> Rect {
    let first = Grid::new(tab, false, false).first;
    rect(SIDE, first.y, INSIDE, 60.0)
}

/// Where files are dropped, as long as there is none.
pub const EMPTY_SHELF: Rect = rect(SIDE, 40.0, INSIDE, 76.0);

/// Height of the open card for a list of `count` things, in a `grid` that fits them.
pub fn card_height(tab: Tab, grid: &Grid, count: usize) -> f32 {
    match tab {
        Tab::Shelf if count == 0 => EMPTY_SHELF.y + EMPTY_SHELF.h + 16.0,
        Tab::Clipboard | Tab::Notices if count == 0 => {
            let r = note_rect(tab);
            r.y + r.h + 16.0
        }
        // Under it, what empties the list and turns its pages.
        Tab::Notices => grid.end() + 50.0,
        Tab::Tools if count == 0 => tool_rect(0, 1).y + tool_rect(0, 1).h + 16.0,
        Tab::Tools | Tab::Day => grid.end() + 16.0,
        _ => tab.height(),
    }
}

/// Lines of an unfolded message seen at once, under the line that says who sent it.
pub const MESSAGE_LINES: usize = 7;
pub const MESSAGE_LINE_H: f32 = 17.0;

pub fn message_rect() -> Rect {
    let grid = Grid::new(Tab::Notices, false, false);
    Rect {
        h: grid.first.h * 2.0 + grid.gap,
        ..grid.cell(1)
    }
}

/// Side of the icon of a card.
pub fn icon_side(cell: Rect) -> f32 {
    (cell.h - 16.0).min(36.0)
}

/// The bar of a card that has one, after its icon.
pub fn level_rect(cell: Rect) -> Rect {
    let x = icon_side(cell) + 22.0;
    Rect {
        x: cell.x + x,
        y: cell.y + cell.h - 11.0,
        w: cell.w - x - 14.0,
        h: 4.0,
    }
}

/// Opens the list a tile holds.
pub fn chevron_rect(cell: Rect) -> Rect {
    rect(cell.x + cell.w - 34.0, cell.y, 34.0, 36.0)
}

const GAUGE_W: f32 = 70.0;

/// The upright bars of the controls.
pub fn gauge_rect(i: usize) -> Rect {
    rect(SIDE + i as f32 * (GAUGE_W + 8.0), 38.0, GAUGE_W, 150.0)
}

/// Height of the controls without them.
pub const NO_POWER: f32 = 204.0;
/// Modes of power, under the rest of the controls.
pub const POWER: usize = 3;

pub fn power_rect(i: usize) -> Rect {
    const W: f32 = (INSIDE - 8.0) / POWER as f32;
    rect(SIDE + 4.0 + i as f32 * W, 200.0, W, 30.0)
}

/// Filters of the copies: all, texts, links, images, files, kept texts.
pub const CHIPS: [f32; 6] = [46.0, 62.0, 54.0, 64.0, 68.0, 66.0];

pub fn chip_rect(i: usize) -> Rect {
    let x = CHIPS[..i].iter().sum::<f32>() + 4.0 * i as f32;
    rect(SIDE + x, 35.0, CHIPS[i], 27.0)
}

/// One line of copies, or two.
pub const LAYOUT: Rect = rect(454.0, 35.0, 30.0, 27.0);
/// Sends the files to the phone.
pub const PHONE: Rect = rect(300.0, 35.0, 184.0, 30.0);

/// The large buttons of the tools: capture, snip, film.
pub const QUICK: usize = 3;

pub fn quick_rect(i: usize) -> Rect {
    const W: f32 = (INSIDE + 8.0) / QUICK as f32;
    rect(SIDE + i as f32 * W, 38.0, W - 8.0, 46.0)
}

/// The places of the launcher: a square, then a name under it.
pub const SLOTS: usize = crate::launcher::SLOTS;
pub const SLOT: f32 = 54.0;

pub fn slot_rect(i: usize) -> Rect {
    const W: f32 = INSIDE / SLOTS as f32;
    rect(SIDE + i as f32 * W, 94.0, W, 78.0)
}

/// The buttons under the launcher, all on one line whatever their number.
pub fn tool_rect(i: usize, n: usize) -> Rect {
    let w = (INSIDE + 8.0) / n.max(1) as f32;
    rect(SIDE + i as f32 * w, 180.0, w - 8.0, 42.0)
}

/// Empties the list of a tab, shown in `grid`.
pub fn clear_rect(tab: Tab, grid: &Grid) -> Option<Rect> {
    match tab {
        Tab::Clipboard => Some(rect(398.0, 35.0, 54.0, 27.0)),
        Tab::Notices => Some(rect(250.0, grid.end() + 12.0, 96.0, 26.0)),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hit {
    Tab(usize),
    Settings,
    Media(Action),
    /// Loudness, 0 to 1.
    Volume(f32),
    Mute,
    Style,
    /// A visible place of a list, from the first.
    Row(usize),
    /// The chevron of a tile.
    Unfold(usize),
    /// Towards the end of the list.
    Page(bool),
    Chip(usize),
    Layout,
    Clear,
    Phone,
    Quick(usize),
    Slot(usize),
    /// A button of the line under the launcher.
    Tool(usize),
    /// How high in it, 0 to 1.
    Gauge(usize, f32),
    Power(usize),
    /// A point of the content of `Tab::is_pane`, from the corner of the card.
    Pane(f32, f32),
}

/// How far along `bar` a point is, if it is on it. The bar is thin: also a little around it.
fn along(bar: Rect, x: f32, y: f32) -> Option<f32> {
    let zone = Rect {
        y: bar.y - 8.0,
        h: bar.h + 16.0,
        ..bar
    };
    zone.contains(x, y).then(|| (x - bar.x) / bar.w)
}

/// What is under a point of the open card (card coordinates), which shows `tabs`. `tools` is how
/// many buttons are under the launcher.
pub fn hit(tabs: &[Tab], tab: Tab, grid: &Grid, tools: usize, x: f32, y: f32) -> Option<Hit> {
    let n = tabs.len();
    let on = |r: Rect, hit: Hit| r.contains(x, y).then_some(hit);
    if let Some(i) = (0..n).find(|&i| tab_rect(i, n).contains(x, y)) {
        return Some(Hit::Tab(i));
    }
    if settings_rect(n).contains(x, y) {
        return Some(Hit::Settings);
    }
    let row = || grid.at(x, y).map(Hit::Row);
    let page = || {
        [true, false]
            .into_iter()
            .find_map(|next| on(grid.page(next), Hit::Page(next)))
    };
    let clear = || on(clear_rect(tab, grid)?, Hit::Clear);
    match tab {
        Tab::Music => (BUTTONS.into_iter())
            .find(|b| (x - b.0).hypot(y - BUTTON_Y) <= BUTTON_R)
            .map(|b| Hit::Media(b.1))
            .or_else(|| along(BAR, x, y).map(|f| Hit::Media(Action::Seek(f))))
            .or_else(|| along(VOLUME, x, y).map(Hit::Volume))
            .or_else(|| on(MUTE, Hit::Mute))
            .or_else(|| on(STYLE, Hit::Style)),
        Tab::Clipboard => (0..CHIPS.len())
            .find_map(|i| on(chip_rect(i), Hit::Chip(i)))
            .or_else(clear)
            .or_else(|| on(LAYOUT, Hit::Layout))
            .or_else(page)
            .or_else(row),
        Tab::Shelf => on(PHONE, Hit::Phone).or_else(page).or_else(row),
        Tab::Notices => clear().or_else(page).or_else(row),
        Tab::Tools => (0..QUICK)
            .find_map(|i| on(quick_rect(i), Hit::Quick(i)))
            .or_else(|| (0..SLOTS).find_map(|i| on(slot_rect(i), Hit::Slot(i))))
            .or_else(|| (0..tools).find_map(|i| on(tool_rect(i, tools), Hit::Tool(i))))
            .or_else(row),
        Tab::Controls => (grid.at(x, y))
            .filter(|&i| grid.columns > 1 && chevron_rect(grid.cell(i)).contains(x, y))
            .map(Hit::Unfold)
            .or_else(row)
            .or_else(|| (0..POWER).find_map(|i| on(power_rect(i), Hit::Power(i))))
            .or_else(|| {
                let i = (0..2).find(|&i| gauge_rect(i).contains(x, y))?;
                let r = gauge_rect(i);
                Some(Hit::Gauge(i, 1.0 - (y - r.y) / r.h))
            }),
        tab if tab.is_pane() => (y >= TOP).then_some(Hit::Pane(x, y)),
        _ => row(),
    }
}

/// Around the closed island, while a file is dragged somewhere on the screen.
const REACH: (f32, f32) = (60.0, 50.0);

/// Where a dragged file opens the closed island: well around it, up to the edge of the screen.
/// Inside the open card, or the file would be out of it as soon as it opens.
pub fn drop_rect(closed: Rect, side: i8) -> Rect {
    let left = (closed.x - REACH.0).max(card_x(side));
    let right = (closed.x + closed.w + REACH.0).min(card_x(side) + CARD_W);
    rect(left, 0.0, right - left, closed.y + closed.h + REACH.1)
}

/// Whole lines in a wheel movement; `rest` keeps the remainder for the next one.
pub fn notches(rest: &mut i32, delta: i32) -> i32 {
    *rest += delta;
    let lines = *rest / 120;
    *rest %= 120;
    lines
}

/// Width and height a PNG says it has.
pub fn png_size(png: &[u8]) -> Option<(u32, u32)> {
    let side = |at: usize| Some(u32::from_be_bytes(png.get(at..at + 4)?.try_into().ok()?));
    let known = png.starts_with(b"\x89PNG");
    known.then_some((side(16)?, side(20)?))
}

/// A copied text on one line, short enough to draw.
pub fn one_line(text: &str) -> String {
    text.split_whitespace()
        .take(40)
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(120)
        .collect()
}

/// Seconds as m:ss, or h:mm:ss from one hour.
pub fn clock(seconds: f64) -> String {
    let s = seconds.max(0.0) as u64;
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Players report a position now and then: extrapolate it while the track plays.
pub fn position(reported: f64, age: f64, rate: f64, playing: bool, duration: f64) -> f64 {
    let p = if playing {
        reported + age.max(0.0) * rate
    } else {
        reported
    };
    if duration > 0.0 {
        p.clamp(0.0, duration)
    } else {
        p.max(0.0)
    }
}

/// Seconds until a track should have ended for a while without its player telling anything.
/// `None` when that moment is unknown, or already past: nothing is asked twice.
pub fn overdue(reported: f64, age: f64, rate: f64, playing: bool, duration: f64) -> Option<f64> {
    const GRACE: f64 = 5.0;
    if !playing || duration <= 0.0 || rate <= 0.0 {
        return None;
    }
    let left = (duration - reported) / rate - age + GRACE;
    (left > 0.0).then_some(left)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn grid(tab: Tab) -> Grid {
        match tab {
            Tab::Controls => Grid::controls(2, false),
            _ => Grid::new(tab, false, false),
        }
    }

    fn mid(r: Rect) -> (f32, f32) {
        (r.x + r.w / 2.0, r.y + r.h / 2.0)
    }

    fn settle(hz: f32) -> (f32, f32) {
        let mut s = Spring {
            target: 1.0,
            ..Default::default()
        };
        let (mut t, mut peak) = (0.0, 0.0f32);
        while s.moving() {
            s.step(1.0 / hz);
            peak = peak.max(s.pos);
            t += 1.0 / hz;
            assert!(t < 2.0, "never settles");
        }
        (t, peak)
    }

    #[test]
    fn a_spring_in_pixels_always_ends() {
        for target in (0..8000).step_by(7) {
            for jump in [-400.0, -60.0, -14.0, 1.0, 30.0, 60.0] {
                let target = target as f32 + 0.3;
                let mut s = Spring {
                    pos: target - jump,
                    vel: 0.0,
                    target,
                };
                (0..180).for_each(|_| s.wobble(1.0 / 60.0));
                assert!(!s.moving(), "{jump} to {target}");
            }
        }
    }

    #[test]
    fn spring_settles_the_same_at_any_refresh_rate() {
        let (slow, peak) = settle(60.0);
        let (fast, _) = settle(240.0);
        assert!((slow - fast).abs() < 0.03, "{slow} vs {fast}");
        assert!(slow < 0.7 && peak < 1.05);
    }

    #[test]
    fn a_png_tells_its_size() {
        let png = [
            &b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR"[..],
            &[0, 0, 5, 0, 0, 0, 2, 208],
        ]
        .concat();
        assert_eq!(png_size(&png), Some((1280, 720)));
        assert_eq!(png_size(&png[..20]), None);
        assert_eq!(png_size(&[0; 40]), None);
    }

    #[test]
    fn spring_survives_a_long_hitch() {
        let mut s = Spring {
            target: 1.0,
            ..Default::default()
        };
        s.step(10.0);
        assert!(s.pos.is_finite() && s.pos < 1.1);
    }

    #[test]
    fn island_stays_inside_the_view() {
        for p in [0.0, 0.5, 1.0, 1.05] {
            for notch in [false, true] {
                for side in [-1, 0, 1] {
                    for closed in [(210.0, PILL_H), HANDLE] {
                        for gap in [0.0, 8.0, 75.0] {
                            for tab in TABS {
                                let (r, radius) = island(p, closed, tab.height(), notch, side, gap);
                                assert!(r.x > 0.0 && r.x + r.w < VIEW_W);
                                assert!(r.y + r.h < VIEW_H && radius <= r.h / 2.0, "{tab:?} {p}");
                            }
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn a_sentence_gets_a_wider_island() {
        let sentence = Some("Windows PowerShell : Test un");
        assert!(closed_size(false, sentence).0 > closed_size(true, Some("Volume")).0);
        assert!(closed_size(true, None).0 > closed_size(false, None).0);
        assert!(closed_size(false, sentence).0 < CARD_W);
    }

    #[test]
    fn island_keeps_to_its_side() {
        let edges = |p, side| {
            let (r, _) = island(p, (92.0, PILL_H), 210.0, false, side, 8.0);
            (r.x, r.x + r.w)
        };
        assert_eq!(edges(0.0, -1).0, edges(1.0, -1).0);
        assert_eq!(edges(0.0, 1).1, edges(1.0, 1).1);
        assert_eq!(edges(1.0, 0).0, card_x(0));
        assert_eq!([-1, 0, 1].map(|s| view_x(1920, 700, s)), [0, 610, 1220]);
    }

    #[test]
    fn clicks_reach_the_right_control() {
        let at = |(x, y)| hit(&TABS, Tab::Music, &grid(Tab::Music), 3, x, y);
        for (x, action) in BUTTONS {
            assert_eq!(at((x, BUTTON_Y + 8.0)), Some(Hit::Media(action)));
        }
        assert_eq!(at(mid(BAR)), Some(Hit::Media(Action::Seek(0.5))));
        assert_eq!(at(mid(VOLUME)), Some(Hit::Volume(0.5)));
        assert_eq!(at(mid(MUTE)), Some(Hit::Mute));
        assert_eq!(at(mid(STYLE)), Some(Hit::Style));
        assert_eq!(at((10.0, 10.0)), None);
    }

    #[test]
    fn time_and_position() {
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(clock(3661.0), "1:01:01");
        assert_eq!(clock(-3.0), "0:00");
        assert_eq!(position(10.0, 5.0, 1.0, true, 200.0), 15.0);
        assert_eq!(position(10.0, 5.0, 1.0, false, 200.0), 10.0);
        assert_eq!(position(198.0, 60.0, 1.0, true, 200.0), 200.0);
        assert_eq!(position(10.0, 5.0, 1.0, true, 0.0), 15.0);
    }

    #[test]
    fn tabs_and_buttons_answer_clicks() {
        let at = |tab, r| {
            let (x, y) = mid(r);
            hit(&TABS, tab, &grid(tab), 3, x, y)
        };
        let n = TABS.len();
        let gear = settings_rect(n);
        assert!(tab_rect(0, n).x > 0.0 && gear.x + gear.w <= STYLE.x);
        for (place, tab) in TABS.into_iter().enumerate() {
            assert_eq!(tab as usize, place);
            let pane = hit(&TABS, tab, &grid(tab), 3, 1.0, TOP) == Some(Hit::Pane(1.0, TOP));
            assert_eq!(tab.is_pane(), pane);
            assert_eq!(at(tab, gear), Some(Hit::Settings));
            for i in 0..n {
                assert_eq!(at(tab, tab_rect(i, n)), Some(Hit::Tab(i)));
            }
        }
        for i in 0..CHIPS.len() {
            assert_eq!(at(Tab::Clipboard, chip_rect(i)), Some(Hit::Chip(i)));
        }
        for i in 0..QUICK {
            assert_eq!(at(Tab::Tools, quick_rect(i)), Some(Hit::Quick(i)));
        }
        for i in 0..SLOTS {
            assert_eq!(at(Tab::Tools, slot_rect(i)), Some(Hit::Slot(i)));
        }
        for i in 0..3 {
            assert_eq!(at(Tab::Tools, tool_rect(i, 3)), Some(Hit::Tool(i)));
        }
        for i in 0..POWER {
            assert_eq!(at(Tab::Controls, power_rect(i)), Some(Hit::Power(i)));
        }
        let tiles = grid(Tab::Controls);
        for i in 0..tiles.shown() {
            assert_eq!(at(Tab::Controls, tiles.cell(i)), Some(Hit::Row(i)));
            let chevron = chevron_rect(tiles.cell(i));
            assert_eq!(at(Tab::Controls, chevron), Some(Hit::Unfold(i)));
        }
        assert_eq!(at(Tab::Controls, gauge_rect(1)), Some(Hit::Gauge(1, 0.5)));
        assert_eq!(at(Tab::Clipboard, LAYOUT), Some(Hit::Layout));
        assert_eq!(at(Tab::Shelf, PHONE), Some(Hit::Phone));
        for tab in [Tab::Clipboard, Tab::Notices] {
            let clear = clear_rect(tab, &grid(tab)).unwrap();
            assert_eq!(at(tab, clear), Some(Hit::Clear));
        }
        for next in [true, false] {
            for tab in [Tab::Shelf, Tab::Notices] {
                assert_eq!(at(tab, grid(tab).page(next)), Some(Hit::Page(next)));
            }
        }
    }

    #[test]
    fn places_stay_in_the_card_and_answer_clicks() {
        let lists = TABS
            .into_iter()
            .filter(|t| !t.is_pane() && !matches!(t, Tab::Music | Tab::Controls));
        let ways = [(false, false), (true, false), (false, true)];
        let lists = lists.flat_map(|t| ways.map(|(dense, empty)| (t, Grid::new(t, dense, empty))));
        let ways = [(0, false), (1, false), (2, false), (2, true)];
        let controls = ways.map(|(n, open)| (Tab::Controls, Grid::controls(n, open)));
        for (tab, grid) in lists.chain(controls) {
            let height = card_height(tab, &grid, grid.shown());
            assert!(height <= tab.height(), "{tab:?}");
            for i in 0..grid.shown() {
                let r = grid.cell(i);
                assert!(r.y >= TOP && r.y + r.h <= height - 10.0, "{tab:?}");
                assert!(r.x < CARD_W - 5.0, "{tab:?}");
                assert!(grid.across || r.x + r.w <= CARD_W - SIDE + 0.1);
                assert_eq!(grid.at(r.x + 2.0, r.y + r.h - 1.0), Some(i));
            }
            assert_eq!(grid.at(CARD_W + 1.0, grid.first.y + 1.0), None);
        }
        let below = clear_rect(Tab::Notices, &Grid::new(Tab::Notices, false, false));
        assert!(message_rect().h >= MESSAGE_LINES as f32 * MESSAGE_LINE_H);
        assert!(message_rect().y + message_rect().h <= below.unwrap().y);
    }

    #[test]
    fn a_card_is_as_high_as_its_list() {
        let alerts = |count| {
            let grid = grid(Tab::Notices).fit(count);
            (grid.lines, card_height(Tab::Notices, &grid, count))
        };
        let heights = [0, 1, 2, 3, 4, 7].map(|n| alerts(n).1);
        assert_eq!(heights, [114.0, 148.0, 214.0, 280.0, 280.0, 280.0]);
        assert_eq!([1, 3, 7].map(|n| alerts(n).0), [1, 3, 3]);
        // Everything under the list stays in the card, side by side.
        for count in 1..5 {
            let grid = grid(Tab::Notices).fit(count);
            let clear = clear_rect(Tab::Notices, &grid).unwrap();
            let (before, after) = (grid.page(false), grid.page(true));
            assert!(clear.x + clear.w < before.x && before.x + before.w < after.x);
            assert!(after.x + after.w <= CARD_W - SIDE);
            assert_eq!(after.y + after.h + 12.0, alerts(count).1);
            assert!(grid.cell(count.min(3) - 1).y + 60.0 < after.y);
        }
        let of = |tab, count| card_height(tab, &grid(tab).fit(count), count);
        for tab in [Tab::Shelf, Tab::Clipboard, Tab::Tools] {
            assert!(of(tab, 0) < of(tab, 1), "{tab:?}");
        }
        assert!(of(Tab::Tools, 1) == of(Tab::Tools, 2) && of(Tab::Day, 2) < of(Tab::Day, 4));
        assert_eq!(of(Tab::Tools, 4), of(Tab::Tools, 40));
        for n in 1..4 {
            let last = tool_rect(n - 1, n);
            assert!((last.x + last.w - (CARD_W - SIDE)).abs() < 0.01);
            assert!(last.y >= slot_rect(0).y + slot_rect(0).h);
        }
    }

    #[test]
    fn pages_go_three_by_three() {
        let list = grid(Tab::Notices).fit(8);
        assert_eq!(pages(&list, 0, 3), None);
        let mut first = 0;
        let mut seen = vec![];
        for _ in 0..4 {
            seen.push(pages(&list, first, 8).unwrap());
            first = list.scroll(first, list.step(), 8);
        }
        assert_eq!(seen, ["1-3 / 8", "4-6 / 8", "6-8 / 8", "6-8 / 8"]);
        assert_eq!(list.scroll(first, -list.step(), 8), 2);
        assert_eq!(list.scroll(2, -list.step(), 8), 0);
    }

    #[test]
    fn the_home_is_in_the_middle() {
        use Tab::*;
        assert_eq!(centred(vec![Music, Board]), [Music, Board]);
        assert_eq!(centred(vec![Music, Sites, Board]), [Music, Board, Sites]);
        assert_eq!(
            centred(vec![Board, Music, Tools, Day]),
            [Music, Tools, Board, Day]
        );
        assert_eq!(centred(vec![Music, Day]), [Music, Day]);
        let all = centred(TABS.into());
        assert_eq!((all.len(), all[6]), (TABS.len(), Board));
    }

    #[test]
    fn the_island_opens_where_it_should() {
        use Tab::*;
        let tabs = [Music, Board, Day];
        assert_eq!(opening(&tabs, None, false), Board);
        assert_eq!(opening(&tabs, Some(Day), false), Day);
        assert_eq!(opening(&tabs, Some(Day), true), Music);
        // It was removed since.
        assert_eq!(opening(&tabs, Some(Phone), false), Board);
        assert_eq!(opening(&[Music], None, false), Music);
        assert_eq!(beside(&tabs, Music, false), Day);
        assert_eq!(beside(&tabs, Day, true), Music);
        assert_eq!(beside(&tabs, Music, true), Board);
        assert_eq!(beside(&[], Music, true), Music);
    }

    #[test]
    fn the_wheel_changes_tabs_one_at_a_time() {
        let start = Instant::now();
        let at = |ms| start + Duration::from_millis(ms);
        let mut w = TabWheel::default();
        let turned = |w: &mut TabWheel, used, times: &[u64]| {
            times.iter().filter(|ms| w.turns(used, at(**ms))).count()
        };
        // A fling: many notches at once.
        assert_eq!(
            turned(&mut w, false, &[0, 20, 40, 60, 80, 100, 120, 140]),
            1
        );
        assert_eq!(turned(&mut w, false, &[160, 320, 480]), 3);
        // The end of a list: only once the wheel has rested.
        assert_eq!(turned(&mut w, true, &[2000, 2050]), 0);
        assert_eq!(turned(&mut w, false, &[2100, 2300, 2600, 2900]), 0);
        assert_eq!(turned(&mut w, false, &[3400, 3600]), 2);
    }

    #[test]
    fn a_dragged_file_stays_in_the_card_it_opens() {
        for side in [-1, 0, 1] {
            for (closed, gap) in [
                ((92.0, 34.0), 8.0),
                ((315.0, 51.0), 75.0),
                ((500.0, 34.0), 0.0),
            ] {
                let place = island(0.0, closed, 210.0, false, side, gap).0;
                let zone = drop_rect(place, side);
                assert!(zone.y == 0.0 && zone.h > place.y + place.h + 40.0);
                assert!(zone.x <= place.x && zone.x + zone.w >= place.x + place.w);
                assert!(zone.x >= card_x(side) && zone.x + zone.w <= card_x(side) + CARD_W);
                assert!(zone.h <= gap + EMPTY_SHELF.y + EMPTY_SHELF.h + 16.0);
            }
        }
    }

    #[test]
    fn scrolling_stays_inside_the_list() {
        // One line at a time, three in sight.
        let list = grid(Tab::Notices);
        assert_eq!(list.scroll(0, -3, 10), 0);
        assert_eq!(list.scroll(5, 3, 10), 7);
        assert_eq!(list.scroll(2, 1, 3), 0);
        assert_eq!(list.scroll(4, 0, 0), 0);
        assert_eq!(list.scroll(0, i32::MAX, 10), 7);
        // Three on each line, two lines in sight.
        assert_eq!(grid(Tab::Controls).scroll(1, 5, 11), 2 * 3);
        assert_eq!(grid(Tab::Controls).scroll(1, 1, 6), 0);
        // Two in each column, three whole columns in sight.
        let copies = Grid::new(Tab::Clipboard, true, false);
        assert_eq!(copies.scroll(0, 9, 9), 4);
        assert_eq!(copies.scroll(4, -1, 9), 2);
    }

    #[test]
    fn a_touchpad_scrolls_as_far_as_a_wheel() {
        let mut rest = 0;
        assert_eq!((0..24).map(|_| notches(&mut rest, 10)).sum::<i32>(), 2);
        assert_eq!(notches(&mut rest, -120), -1);
    }

    #[test]
    fn a_copy_fits_on_one_line() {
        assert_eq!(one_line("  a\r\n\tb "), "a b");
        assert_eq!(one_line(&"é".repeat(500)).chars().count(), 120);
    }

    #[test]
    fn a_track_past_its_end_is_asked_about_once() {
        assert_eq!(overdue(60.0, 10.0, 1.0, true, 100.0), Some(35.0));
        assert_eq!(overdue(60.0, 10.0, 2.0, true, 100.0), Some(15.0));
        assert_eq!(overdue(60.0, 45.0, 1.0, true, 100.0), None);
        // Paused, a live stream, or a rate that makes no sense.
        assert_eq!(overdue(60.0, 10.0, 1.0, false, 100.0), None);
        assert_eq!(overdue(60.0, 10.0, 1.0, true, 0.0), None);
        assert_eq!(overdue(60.0, 10.0, 0.0, true, 100.0), None);
    }
}
