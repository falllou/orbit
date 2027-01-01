//! What the date and the bell of the bar open: the notifications, then the month with the events
//! of a day. The first part says what is where, the second one draws and answers.

use crate::logic::Rect;
use crate::when::{date, days, month_length, weekday};

pub const W: f32 = 340.0;
const PAD: f32 = 14.0;
/// The title over the notifications, which is all there is without any.
const HEAD: f32 = 44.0;
/// Its height when the notifications cannot be read, and what a button adds.
const REFUSED: f32 = 86.0;
const BUTTON: f32 = 32.0;
const APP: f32 = 30.0;
/// The name of the month, then the letters of the days.
const MONTH: f32 = 42.0;
const LETTERS: f32 = 18.0;
const CELL: f32 = 28.0;
/// Always six weeks, or the month would move under the pointer.
const WEEKS: usize = 6;
const EVENT: f32 = 22.0;
/// Events of the day that are shown at once.
const EVENTS: usize = 3;

/// What the pointer or the keyboard can be on.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spot {
    /// Clears all the notifications.
    Clear,
    /// Opens the page of Windows that allows to read them.
    Allow,
    /// Unfolds what one app sent.
    App(usize),
    ClearApp(usize),
    /// By identifier: opens its app.
    Note(u32),
    ClearNote(u32),
    Before,
    /// Back to today.
    Today,
    After,
    /// Counted from 1970.
    Day(i64),
}

/// A line of the list of notifications.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    App(usize),
    /// The pile, then the place in it.
    Note(usize, usize),
}

/// How high a notification is, from its texts.
fn note_height(title: &str, body: &str) -> f32 {
    let long = body.chars().count() > 46 || body.contains('\n');
    let words: f32 = match (body.is_empty(), long) {
        (true, _) => 0.0,
        (_, false) => 15.0,
        (_, true) => 30.0,
    };
    let title = if title.is_empty() { 0.0 } else { 17.0 };
    (title + words).max(17.0) + 12.0
}

/// The lines of the piles, one after the other: where each starts and how high it is. A pile that
/// is not open shows its newest one.
fn lines(piles: &[Vec<f32>], open: &dyn Fn(usize) -> bool) -> Vec<(Line, f32, f32)> {
    let mut y = 0.0;
    let mut all = Vec::new();
    let mut add = |line, h: f32| {
        all.push((line, y, h));
        y += h;
    };
    for (i, pile) in piles.iter().enumerate() {
        add(Line::App(i), APP);
        let shown = if open(i) { pile.len() } else { 1 };
        for (k, h) in pile.iter().take(shown).enumerate() {
            add(Line::Note(i, k), *h);
        }
    }
    all
}

/// How far a list of `whole` is moved to show the line that starts at `y`, and a little of what is
/// around it.
fn reveal(scroll: f32, view: f32, whole: f32, y: f32, h: f32) -> f32 {
    const MORE: f32 = 16.0;
    let scroll = scroll.min(y - MORE).max(y + h + MORE - view);
    scroll.min(whole - view).max(0.0)
}

/// The first day of the month that comes `by` months after the one of `day`.
fn month_after(day: i64, by: i64) -> i64 {
    let (year, month, _) = date(day);
    let months = year * 12 + month - 1 + by;
    days(months.div_euclid(12), months.rem_euclid(12) + 1, 1)
}

fn length(first: i64) -> i64 {
    let (year, month, _) = date(first);
    month_length(year, month)
}

/// What decides of the size of the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct Shape {
    /// The whole list of notifications.
    list: f32,
    /// The most the panel can be.
    most: f32,
    refused: bool,
    /// The user can change it in the settings of Windows.
    allow: bool,
    agenda: bool,
}

const fn rect(x: f32, y: f32, w: f32, h: f32) -> Rect {
    Rect { x, y, w, h }
}

impl Shape {
    fn below(&self) -> f32 {
        let agenda = 30.0 + EVENTS as f32 * EVENT;
        let agenda = if self.agenda { agenda } else { 0.0 };
        MONTH + LETTERS + WEEKS as f32 * CELL + 10.0 + agenda
    }

    /// The part of the list that is seen.
    fn view(&self) -> Rect {
        let room = (self.most - self.below() - HEAD - 8.0).clamp(60.0, 330.0);
        rect(0.0, HEAD, W, self.list.min(room))
    }

    /// Where the month starts.
    fn month(&self) -> f32 {
        match (self.refused, self.list > 0.0) {
            (true, _) if self.allow => REFUSED + BUTTON,
            (true, _) => REFUSED,
            (_, true) => HEAD + self.view().h + 8.0,
            _ => HEAD,
        }
    }

    fn height(&self) -> f32 {
        self.month() + self.below()
    }

    /// Of the day number `i` in the month, whose first day is in the column `first`.
    fn cell(&self, first: usize, i: usize) -> Rect {
        let w = (W - 2.0 * PAD) / 7.0;
        let at = first + i;
        let y = self.month() + MONTH + LETTERS + (at / 7) as f32 * CELL;
        rect(PAD + (at % 7) as f32 * w, y, w, CELL)
    }

    fn month_spots(&self, first: i64, monday: bool) -> Vec<(Spot, Rect)> {
        let y = self.month() + 7.0;
        let arrow = |x| rect(x, y, 30.0, 30.0);
        let mut spots = vec![
            (Spot::Today, rect(PAD - 6.0, y, 200.0, 30.0)),
            (Spot::Before, arrow(W - PAD - 62.0)),
            (Spot::After, arrow(W - PAD - 28.0)),
        ];
        let start = column(first, monday);
        let days = 0..length(first);
        spots.extend(days.map(|i| (Spot::Day(first + i), self.cell(start, i as usize))));
        spots
    }
}

fn column(day: i64, monday: bool) -> usize {
    let from = if monday { 0 } else { 1 };
    (weekday(day) + from).rem_euclid(7) as usize
}

/// The part of `r` inside of `view`, when there is enough of it to press.
fn seen(r: Rect, view: Rect) -> Option<Rect> {
    let (top, bottom) = (r.y.max(view.y), (r.y + r.h).min(view.y + view.h));
    (bottom - top > 8.0).then_some(Rect {
        y: top,
        h: bottom - top,
        ..r
    })
}

#[cfg(windows)]
pub use win::{Center, key, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::agenda::{self, Status};
    use crate::fonts::Font;
    use crate::icons;
    use crate::ics::Event;
    use crate::launcher::{self, Target};
    use crate::notifications::{self, Access, Board, Notification, State, by_app};
    use crate::panel::{Align, Canvas, Color, Input, Options, Panel, Text};
    use crate::taskbar::layout::{self, Area, GAP, Side, THICK};
    use crate::taskbar::quick::{
        CARD, DARK, EDGE, FAINT, SOFT, TEXT, accent, back, cut, icon, line_around, look, shift,
        style,
    };
    use crate::taskbar::shell;
    use crate::taskbar::tiles::{self, Way};
    use crate::when::{self, DAY, clock};
    use crate::widgets::live::date_words;
    use crate::widgets::t;
    use std::collections::HashMap;
    use std::sync::Arc;
    use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::core::Result;

    type Icons = HashMap<String, Option<Arc<Vec<u8>>>>;

    /// Of its icon, apart from those of the apps of the bar, which are found in other ways too.
    pub fn key(app: &str) -> String {
        format!("notice {}", app.to_lowercase())
    }

    /// What comes from outside.
    #[derive(Default)]
    struct Data {
        /// `None` while the island does not read notifications.
        notices: Option<State>,
        agenda: Option<Plans>,
        /// Counted from 1970, on the clock of this PC.
        today: i64,
    }

    struct Plans {
        /// For each day of the month: is there an event?
        marks: Vec<bool>,
        /// Those of the chosen day.
        events: Vec<Event>,
        problem: Option<Status>,
    }

    /// All that is drawn.
    #[derive(Default)]
    struct View {
        data: Data,
        shape: Shape,
        /// The notifications of each app, the newest first.
        piles: Vec<Vec<Notification>>,
        lines: Vec<(Line, f32, f32)>,
        /// The apps whose pile is open.
        open: Vec<String>,
        scroll: f32,
        /// The first day of the month that is shown.
        first: i64,
        chosen: i64,
        /// The first event that is shown.
        event: usize,
        spots: Vec<(Spot, Rect)>,
        hover: Option<Spot>,
        focus: Option<Spot>,
        fr: bool,
    }

    impl View {
        fn lay(&mut self) {
            let state = self.data.notices.as_ref();
            let access = state.map(|s| s.access);
            self.piles = state.map_or(vec![], |s| {
                let piles = by_app(&s.list).into_iter();
                piles.map(|p| p.into_iter().cloned().collect()).collect()
            });
            let high = |n: &Notification| note_height(&n.title, &n.body);
            let heights: Vec<Vec<f32>> = self
                .piles
                .iter()
                .map(|p| p.iter().map(high).collect())
                .collect();
            let open = |i: usize| self.open.contains(&self.piles[i][0].app_id);
            self.lines = lines(&heights, &open);
            self.shape.list = self.lines.last().map_or(0.0, |l| l.1 + l.2);
            self.shape.refused = !matches!(
                access,
                Some(Access::Allowed | Access::AllowedWithoutEvents(_) | Access::Undecided)
            );
            self.shape.allow = matches!(access, Some(Access::Denied));
            self.shape.agenda = self.data.agenda.is_some();
            let view = self.shape.view();
            self.scroll = self.scroll.min(self.shape.list - view.h).max(0.0);
            let events = self.data.agenda.as_ref().map_or(0, |a| a.events.len());
            self.event = self.event.min(events.saturating_sub(EVENTS));

            let mut spots = Vec::new();
            if self.shape.allow {
                spots.push((Spot::Allow, rect(PAD, REFUSED - 8.0, W - 2.0 * PAD, 30.0)));
            }
            if !self.piles.is_empty() {
                spots.push((Spot::Clear, rect(W - PAD - 100.0, 8.0, 106.0, 28.0)));
            }
            for (line, y, h) in &self.lines {
                let r = rect(
                    PAD - 6.0,
                    view.y + y - self.scroll,
                    W - 2.0 * PAD + 12.0,
                    *h,
                );
                let cross = rect(r.x + r.w - 30.0, r.y + 1.0, 28.0, 28.0);
                let (clear, all) = match *line {
                    Line::App(i) => (Spot::ClearApp(i), Spot::App(i)),
                    Line::Note(i, k) => {
                        let id = self.piles[i][k].id;
                        (Spot::ClearNote(id), Spot::Note(id))
                    }
                };
                // The cross first: it is over the rest of its line.
                let both = [(clear, cross), (all, r)].into_iter();
                spots.extend(both.filter_map(|(s, r)| Some((s, seen(r, view)?))));
            }
            spots.extend(self.shape.month_spots(self.first, self.fr));
            let there = |s: &Spot| spots.iter().any(|(o, _)| o == s);
            self.focus = self.focus.filter(there);
            self.hover = self.hover.filter(there);
            self.spots = spots;
        }

        /// The keyboard went to a line that may be half hidden.
        fn follow(&mut self) {
            let on = |line: &Line| match (*line, self.focus) {
                (Line::App(i), Some(Spot::App(j) | Spot::ClearApp(j))) => i == j,
                (Line::Note(i, k), Some(Spot::Note(id) | Spot::ClearNote(id))) => {
                    self.piles[i][k].id == id
                }
                _ => false,
            };
            if let Some((_, y, h)) = self.lines.iter().find(|l| on(&l.0)) {
                let view = self.shape.view().h;
                self.scroll = reveal(self.scroll, view, self.shape.list, *y, *h);
            }
        }

        fn note(&self, id: u32) -> Option<&Notification> {
            self.piles.iter().flatten().find(|n| n.id == id)
        }
    }

    pub struct Center {
        pub panel: Panel,
        pub bar: usize,
        /// Where the bar is, and the pixel it opens from.
        from: (Side, Area, f32, i32),
        placed: Option<(i32, i32, f32)>,
        board: Option<Board>,
        view: View,
        pressed: Option<Spot>,
        pictures: HashMap<String, ID2D1Bitmap>,
    }

    impl Drop for Center {
        fn drop(&mut self) {
            notifications::watch(None);
        }
    }

    impl Center {
        /// `notify` runs on another thread when `show` has something new to draw.
        pub fn open(
            bar: usize,
            from: (Side, Area, f32, i32),
            fr: bool,
            notify: impl Fn() + Send + 'static,
        ) -> Result<Center> {
            let panel = Panel::new(Options {
                keyboard: true,
                look: look(),
                ..Default::default()
            })?;
            notifications::watch(Some(Box::new(notify)));
            let board = notifications::board();
            if let Some(board) = &board {
                // Windows does not tell every app of changes, nor of a new permission.
                board.refresh();
            }
            let (_, screen, scale, _) = from;
            let most = (screen[3] - screen[1]) as f32 / scale - THICK - 2.0 * GAP - 8.0;
            let today = today();
            Ok(Center {
                panel,
                bar,
                from,
                placed: None,
                board,
                view: View {
                    shape: Shape {
                        most,
                        ..Default::default()
                    },
                    first: month_after(today, 0),
                    chosen: today,
                    fr,
                    ..Default::default()
                },
                pressed: None,
                pictures: HashMap::new(),
            })
        }

        /// The apps that sent something, for their icons.
        pub fn apps(&self) -> impl Iterator<Item = &str> {
            self.view.piles.iter().map(|p| p[0].app_id.as_str())
        }

        /// Reads all again, and draws.
        pub fn show(&mut self, icons: &Icons) -> Result<()> {
            self.read();
            for id in self.view.piles.iter().map(|p| key(&p[0].app_id)) {
                if let Some(Some(png)) = icons.get(&id)
                    && !self.pictures.contains_key(&id)
                    && let Ok(picture) = self.panel.load(png)
                {
                    self.pictures.insert(id, picture);
                }
            }
            self.draw()
        }

        fn read(&mut self) {
            let v = &mut self.view;
            v.data = Data {
                notices: self.board.as_ref().map(Board::state),
                agenda: plans(v.first, v.chosen),
                today: today(),
            };
            v.lay();
        }

        fn draw(&mut self) -> Result<()> {
            let h = self.view.shape.height();
            let (side, screen, scale, at) = self.from;
            let (x, y) = layout::flyout(side, screen, scale, at, W, h);
            if self.placed != Some((x, y, h)) {
                self.panel.place(x, y, W, h)?;
                self.placed = Some((x, y, h));
            }
            let (view, pictures) = (&self.view, &self.pictures);
            self.panel.draw(|c| paint(c, view, pictures))
        }

        /// Whether the panel has to close.
        pub fn input(&mut self, input: Input) -> bool {
            let state = |v: &View| {
                let list = (v.scroll.to_bits(), v.open.len(), v.event);
                (v.hover, v.focus, v.first, v.chosen, list)
            };
            let before = state(&self.view);
            if self.react(input) {
                return true;
            }
            let after = state(&self.view);
            if before != after {
                if (before.2, before.3) == (after.2, after.3) {
                    self.view.lay();
                } else {
                    self.read();
                }
                if let Err(e) = self.draw() {
                    crate::log(&format!("taskbar, notifications: {e}"));
                }
            }
            false
        }

        fn react(&mut self, input: Input) -> bool {
            let v = &mut self.view;
            match input {
                Input::Blur | Input::Close | Input::Key(VK_ESCAPE) => return true,
                Input::Move(x, y) => v.hover = tiles::hit(&v.spots, x, y),
                Input::Leave => v.hover = None,
                Input::Down(x, y) => {
                    v.focus = None;
                    self.pressed = tiles::hit(&v.spots, x, y);
                }
                Input::Up(x, y) => {
                    let pressed = self.pressed.take();
                    if pressed == tiles::hit(&v.spots, x, y) {
                        return pressed.is_some_and(|s| self.press(s));
                    }
                }
                // Down is positive.
                Input::Wheel(delta) => match v.hover {
                    Some(Spot::Before | Spot::After | Spot::Today | Spot::Day(_)) => {
                        v.first = month_after(v.first, delta.signum().into());
                    }
                    Some(_) => v.scroll = (v.scroll + delta as f32 / 2.0).max(0.0),
                    None => v.event = v.event.saturating_add_signed(delta.signum() as isize),
                },
                Input::Key(VK_PRIOR) => v.first = month_after(v.first, -1),
                Input::Key(VK_NEXT) => v.first = month_after(v.first, 1),
                Input::Key(VK_TAB) => {
                    v.focus = tiles::next(&v.spots, v.focus, shift());
                    v.follow();
                }
                Input::Key(key @ (VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN)) => {
                    let way = match key {
                        VK_LEFT => Way::Left,
                        VK_RIGHT => Way::Right,
                        VK_UP => Way::Up,
                        _ => Way::Down,
                    };
                    v.focus = tiles::go(&v.spots, v.focus, way);
                    v.follow();
                }
                Input::Key(VK_DELETE) => match v.focus {
                    Some(Spot::App(i)) => return self.press(Spot::ClearApp(i)),
                    Some(Spot::Note(id)) => return self.press(Spot::ClearNote(id)),
                    _ => {}
                },
                Input::Key(VK_RETURN | VK_SPACE) => {
                    return v.focus.is_some_and(|s| self.press(s));
                }
                _ => {}
            }
            false
        }

        fn press(&mut self, spot: Spot) -> bool {
            let v = &mut self.view;
            let remove = |ids: Vec<u32>| {
                if let Some(board) = &self.board {
                    board.remove(ids);
                }
            };
            let ids = |pile: &Vec<Notification>| pile.iter().map(|n| n.id).collect();
            match spot {
                Spot::Clear => remove(v.piles.iter().flatten().map(|n| n.id).collect()),
                Spot::ClearApp(i) => _ = v.piles.get(i).map(|p| remove(ids(p))),
                Spot::ClearNote(id) => remove(vec![id]),
                Spot::Allow => {
                    shell::open_page("ms-settings:privacy-notifications");
                    return true;
                }
                Spot::App(i) => {
                    let Some(pile) = v.piles.get(i).filter(|p| p.len() > 1) else {
                        return false;
                    };
                    let id = &pile[0].app_id;
                    match v.open.iter().position(|o| o == id) {
                        Some(at) => _ = v.open.remove(at),
                        None => v.open.push(id.clone()),
                    }
                }
                Spot::Note(id) => {
                    // Windows does not always tell which app it is from.
                    let app = v.note(id).and_then(|n| Target::app(&n.app_id));
                    if let Some(name) = app.and_then(|a| launcher::shell_name(&a)) {
                        shell::open_page(&name.to_string_lossy());
                        return true;
                    }
                }
                Spot::Before => v.first = month_after(v.first, -1),
                Spot::After => v.first = month_after(v.first, 1),
                Spot::Today => {
                    (v.first, v.chosen, v.event) = (month_after(v.data.today, 0), v.data.today, 0);
                }
                Spot::Day(day) => (v.chosen, v.event) = (day, 0),
            }
            false
        }
    }

    fn today() -> i64 {
        let now = when::now();
        (now + when::offset(now)).div_euclid(DAY)
    }

    fn plans(first: i64, chosen: i64) -> Option<Plans> {
        let (month, problem) = agenda::days(first, length(first))?;
        let (day, _) = agenda::days(chosen, 1)?;
        Some(Plans {
            marks: month.iter().map(|d| !d.is_empty()).collect(),
            events: day.into_iter().flatten().collect(),
            problem,
        })
    }

    fn words(fr: bool, day: i64, format: &str) -> String {
        let text = date_words(fr, (day * DAY) as f64, format);
        let mut letters = text.chars();
        let first = letters.next().map(|c| c.to_uppercase().to_string());
        first.unwrap_or_default() + letters.as_str()
    }

    fn bold(size: f32) -> Text {
        Text {
            bold: true,
            ..style(size, TEXT)
        }
    }

    fn paint(c: &Canvas, v: &View, pictures: &HashMap<String, ID2D1Bitmap>) {
        back(c, rect(0.0, 0.0, c.w, c.h), 20.0);
        if v.shape.refused {
            draw_refused(c, v);
        } else {
            draw_notices(c, v, pictures);
        }
        let y = v.shape.month();
        c.line((PAD, y), (W - PAD, y), 1.0, EDGE);
        draw_month(c, v);
        if let Some(plans) = &v.data.agenda {
            draw_day(c, v, plans);
        }
        if let Some((spot, r)) = v.spots.iter().find(|s| Some(s.0) == v.focus) {
            let r = if matches!(spot, Spot::Day(_)) {
                round(*r)
            } else {
                *r
            };
            c.outline(r, 10.0, 2.0, TEXT);
        }
    }

    fn over(v: &View, spot: Spot) -> bool {
        v.hover == Some(spot) || v.focus == Some(spot)
    }

    fn draw_refused(c: &Canvas, v: &View) {
        let fr = v.fr;
        let (title, what) = match v.data.notices.as_ref().map(|s| s.access) {
            None => (
                t(fr, "Notifications éteintes", "Notifications are off"),
                t(
                    fr,
                    "Pour les voir ici, ouvre l'îlot, onglet Alertes, puis clique sur « Montrer les notifications ».",
                    "To see them here, open the island, Alerts tab, then click “Show notifications”.",
                ),
            ),
            Some(Access::Denied) => (
                t(fr, "Windows refuse l'accès", "Windows refuses access"),
                t(
                    fr,
                    "Permets à ORBIT de lire tes notifications :",
                    "Let ORBIT read your notifications:",
                ),
            ),
            _ => (
                t(fr, "Notifications illisibles", "Unreadable notifications"),
                t(
                    fr,
                    "Windows ne les donne pas à ORBIT. Clic droit sur la barre pour ouvrir le centre de Windows.",
                    "Windows does not give them to ORBIT. Right click on the bar to open the center of Windows.",
                ),
            ),
        };
        c.text(title, rect(PAD, 10.0, W - 2.0 * PAD, 24.0), &bold(14.0));
        let look = Text {
            wrap: true,
            ..style(12.5, SOFT)
        };
        c.text(what, rect(PAD, 38.0, W - 2.0 * PAD, 70.0), &look);
        if let Some((_, r)) = v.spots.iter().find(|s| s.0 == Spot::Allow) {
            let lit = over(v, Spot::Allow);
            c.fill(*r, 10.0, if lit { FAINT } else { CARD });
            line_around(c, *r, 10.0, EDGE);
            let look = Text {
                align: Align::Center,
                ..style(12.5, TEXT)
            };
            let open = t(
                fr,
                "Ouvrir les paramètres de Windows",
                "Open the settings of Windows",
            );
            c.text(open, *r, &look);
        }
    }

    fn draw_notices(c: &Canvas, v: &View, pictures: &HashMap<String, ID2D1Bitmap>) {
        let fr = v.fr;
        let head = rect(PAD, 10.0, W - 2.0 * PAD, 24.0);
        if v.piles.is_empty() {
            let waits = matches!(&v.data.notices, Some(s) if s.access == Access::Undecided);
            let text = if waits {
                t(
                    fr,
                    "Windows doit donner son accord…",
                    "Windows has to agree…",
                )
            } else {
                t(fr, "Aucune notification", "No notifications")
            };
            icon(c, icons::BELL, Rect { w: 18.0, ..head }, 15.0, SOFT);
            let beside = rect(PAD + 26.0, head.y, head.w - 26.0, head.h);
            return c.text(text, beside, &style(13.0, SOFT));
        }
        c.text("Notifications", head, &bold(14.0));
        for (spot, r) in &v.spots {
            if *spot == Spot::Clear {
                if over(v, *spot) {
                    c.fill(*r, 10.0, FAINT);
                }
                let look = Text {
                    align: Align::Center,
                    ..style(12.0, SOFT)
                };
                c.text(t(fr, "Tout effacer", "Clear all"), *r, &look);
            }
        }
        let view = v.shape.view();
        c.clip(view, || {
            for (line, y, h) in &v.lines {
                let r = rect(PAD - 6.0, view.y + y - v.scroll, W - 2.0 * PAD + 12.0, *h);
                if r.y + r.h < view.y || r.y > view.y + view.h {
                    continue;
                }
                match *line {
                    Line::App(i) => draw_app(c, v, i, r, pictures),
                    Line::Note(i, k) => draw_note(c, v, &v.piles[i][k], r),
                }
            }
        });
        if v.shape.list > view.h + 1.0 {
            // Where the list is.
            let h = view.h * view.h / v.shape.list;
            let y = view.y + (view.h - h) * v.scroll / (v.shape.list - view.h);
            c.fill(rect(W - 6.0, y, 3.0, h), 1.5, Color { a: 0.3, ..TEXT });
        }
    }

    fn cross(c: &Canvas, v: &View, spot: Spot, r: Rect) {
        let at = rect(r.x + r.w - 28.0, r.y + 3.0, 24.0, 24.0);
        if over(v, spot) {
            c.fill(at, 8.0, EDGE);
        }
        icon(c, icons::X, at, 13.0, SOFT);
    }

    fn draw_app(c: &Canvas, v: &View, i: usize, r: Rect, pictures: &HashMap<String, ID2D1Bitmap>) {
        let pile = &v.piles[i];
        let first = &pile[0];
        let place = rect(PAD, r.y + 7.0, 16.0, 16.0);
        match pictures.get(&key(&first.app_id)) {
            Some(picture) => c.picture(picture, place, 1.0),
            None => icon(c, icons::BELL, place, 14.0, SOFT),
        }
        let name = match first.app.trim() {
            "" => t(v.fr, "App inconnue", "Unknown app"),
            name => name,
        };
        let look = Text {
            bold: true,
            ..style(12.5, SOFT)
        };
        let x = PAD + 24.0;
        let w = c.measure(name, f32::MAX, &look).0.ceil().min(190.0) + 1.0;
        c.text(name, rect(x, r.y, w, r.h), &look);
        if pile.len() > 1 {
            let more = rect(x + w + 6.0, r.y + 6.0, 38.0, 18.0);
            let lit = over(v, Spot::App(i));
            c.fill(more, 9.0, if lit { FAINT } else { CARD });
            let number = Text {
                font: Font::Mono,
                align: Align::Center,
                ..style(10.5, TEXT)
            };
            c.text(
                &pile.len().min(99).to_string(),
                Rect { w: 22.0, ..more },
                &number,
            );
            let way = if v.open.contains(&first.app_id) {
                icons::CHEVRON_UP
            } else {
                icons::CHEVRON_DOWN
            };
            let end = rect(more.x + 19.0, more.y, 16.0, more.h);
            icon(c, way, end, 11.0, SOFT);
        }
        cross(c, v, Spot::ClearApp(i), r);
    }

    fn draw_note(c: &Canvas, v: &View, n: &Notification, r: Rect) {
        let card = Rect {
            y: r.y + 1.0,
            h: r.h - 4.0,
            ..r
        };
        let (note, clear) = (Spot::Note(n.id), Spot::ClearNote(n.id));
        let lit = over(v, note) || over(v, clear);
        c.fill(card, 10.0, if lit { FAINT } else { CARD });
        let came = when::from_windows_time(n.time);
        let when = crate::alerts::time(came, when::now(), false, when::offset, v.fr);
        let right = Text {
            align: Align::Right,
            ..style(11.0, SOFT)
        };
        let aside = if lit {
            cross(c, v, clear, r);
            28.0
        } else {
            let w = c.measure(&when, f32::MAX, &right).0.ceil() + 1.0;
            let at = rect(card.x + card.w - w - 10.0, card.y + 4.0, w, 17.0);
            c.text(&when, at, &right);
            w + 14.0
        };
        let (x, mut y) = (card.x + 10.0, card.y + 4.0);
        let w = card.w - 20.0;
        if !n.title.is_empty() {
            let title = crate::logic::one_line(&n.title);
            c.text(&title, rect(x, y, w - aside, 17.0), &bold(12.5));
            y += 17.0;
        }
        let look = Text {
            wrap: true,
            ..style(12.0, SOFT)
        };
        // An app can send more than anyone reads there.
        let body: String = n.body.chars().take(200).collect();
        let w = if n.title.is_empty() { w - aside } else { w };
        let h = card.y + card.h - y - 2.0;
        c.text(&cut(c, &body, w, h, &look), rect(x, y, w, h), &look);
    }

    /// The circle of a day.
    fn round(cell: Rect) -> Rect {
        let side = CELL - 2.0;
        rect(cell.x + (cell.w - side) / 2.0, cell.y + 1.0, side, side)
    }

    fn draw_month(c: &Canvas, v: &View) {
        let top = v.shape.month();
        let title = words(v.fr, v.first, "MMMM yyyy");
        for (spot, r) in &v.spots {
            let lit = over(v, *spot);
            match spot {
                Spot::Before | Spot::After => {
                    if lit {
                        c.fill(*r, 10.0, FAINT);
                    }
                    let arrow = if *spot == Spot::Before {
                        icons::CHEVRON_LEFT
                    } else {
                        icons::CHEVRON_RIGHT
                    };
                    icon(c, arrow, *r, 16.0, TEXT);
                }
                Spot::Today => {
                    let w = c.measure(&title, r.w, &bold(14.0)).0 + 13.0;
                    let r = Rect { w, ..*r };
                    if lit {
                        c.fill(r, 10.0, FAINT);
                    }
                    let text = Rect {
                        x: r.x + 6.0,
                        w: r.w - 6.0,
                        ..r
                    };
                    c.text(&title, text, &bold(14.0));
                }
                Spot::Day(day) => draw_number(c, v, *day, *r, lit),
                _ => {}
            }
        }
        let monday = column(0, v.fr) as i64;
        for i in 0..7 {
            // The day 0 is in the column `monday`.
            let name = date_words(v.fr, ((i as i64 - monday) * DAY) as f64, "ddd");
            let letter: String = name.chars().take(1).flat_map(char::to_uppercase).collect();
            let cell = v.shape.cell(0, i);
            let look = Text {
                align: Align::Center,
                ..style(11.0, SOFT)
            };
            let y = top + MONTH - 2.0;
            c.text(
                &letter,
                Rect {
                    y,
                    h: LETTERS,
                    ..cell
                },
                &look,
            );
        }
    }

    fn draw_number(c: &Canvas, v: &View, day: i64, cell: Rect, lit: bool) {
        let circle = round(cell);
        let (today, chosen) = (day == v.data.today, day == v.chosen);
        if today {
            c.fill(circle, circle.w / 2.0, accent());
        } else if lit {
            c.fill(circle, circle.w / 2.0, FAINT);
        }
        if chosen && !today {
            c.outline(circle, circle.w / 2.0, 1.5, accent());
        }
        let ink = if today { DARK } else { TEXT };
        let look = Text {
            align: Align::Center,
            bold: today,
            ..style(12.5, ink)
        };
        c.text(&date(day).2.to_string(), circle, &look);
        let marks = v.data.agenda.as_ref().map(|a| &a.marks);
        if marks.is_some_and(|m| m.get((day - v.first) as usize) == Some(&true)) {
            let at = (circle.x + circle.w / 2.0, circle.y + circle.h - 4.0);
            c.circle(at, 1.6, if today { DARK } else { accent() });
        }
    }

    fn draw_day(c: &Canvas, v: &View, plans: &Plans) {
        let fr = v.fr;
        let top = v.shape.height() - 30.0 - EVENTS as f32 * EVENT - 2.0;
        c.line((PAD, top), (W - PAD, top), 1.0, EDGE);
        let title = words(fr, v.chosen, t(fr, "dddd d MMMM", "dddd, MMMM d"));
        let head = rect(PAD, top + 5.0, W - 2.0 * PAD, 20.0);
        c.text(&title, head, &bold(12.5));
        let line = |i: usize| rect(PAD, top + 27.0 + i as f32 * EVENT, W - 2.0 * PAD, EVENT);
        if plans.events.is_empty() {
            let away = v.chosen - v.data.today;
            let read = (-agenda::BEHIND..=agenda::AHEAD).contains(&away);
            let text = match (read, plans.problem) {
                (false, _) => t(
                    fr,
                    "ORBIT lit l'agenda de 14 jours avant à 90 jours après",
                    "ORBIT reads events from 14 days ago to 90 days ahead",
                ),
                (_, Some(problem)) => problem.text(fr),
                _ => t(fr, "Rien de prévu", "Nothing planned"),
            };
            return c.text(text, line(0), &style(12.0, SOFT));
        }
        if plans.events.len() > EVENTS {
            // The wheel shows the others.
            let shown = v.event + EVENTS;
            let right = Text {
                align: Align::Right,
                ..style(11.0, SOFT)
            };
            let place = format!("{}-{shown} / {}", v.event + 1, plans.events.len());
            c.text(&place, head, &right);
        }
        let start = v.chosen * DAY;
        for (i, event) in plans.events.iter().skip(v.event).take(EVENTS).enumerate() {
            let r = line(i);
            let local = |utc: i64| utc + when::offset(utc);
            let time = match local(event.start) {
                _ if event.all_day => t(fr, "Journée", "All day").into(),
                from if from >= start => clock(from),
                _ => format!("→ {}", clock(local(event.end))),
            };
            c.fill(rect(r.x, r.y + 5.0, 3.0, 12.0), 1.5, accent());
            let at = rect(r.x + 10.0, r.y, 54.0, r.h);
            c.text(&time, at, &style(12.0, SOFT));
            let name = rect(r.x + 66.0, r.y, r.w - 66.0, r.h);
            c.text(
                &crate::logic::one_line(&event.title),
                name,
                &style(12.5, TEXT),
            );
        }
    }

    /// The panel with made up content, as `%TEMP%\orbit-center-….bmp`. Nothing of the PC is read.
    pub fn probe(fr: bool) -> Result<()> {
        let now = when::now();
        let one = |id: u32, app: &str, title: &str, body: &str, ago: i64| Notification {
            id,
            app: app.into(),
            app_id: app.to_lowercase(),
            title: title.into(),
            body: body.into(),
            time: when::windows_time(now - ago),
        };
        let long = "On se retrouve devant la gare à 18 h, puis on va manger tous ensemble. \
                    Dis-moi si tu prends le train de 17 h 12 ou le suivant.";
        let list = vec![
            one(1, "Messages", "Camille", long, 120),
            one(2, "Courrier", "Facture de décembre", "Elle est prête.", 900),
            one(3, "Messages", "Camille", "Tu viens ce soir ?", 1500),
            one(
                4,
                "Messages",
                "Un titre vraiment très long pour une seule ligne",
                "",
                90_000,
            ),
            one(5, "", "", "Un texte sans titre", 100_000),
        ];
        let some = |access, list| Some(State { access, list });
        let event = |title: &str, hour: i64, all_day| {
            let midnight = when::to_utc(today() * DAY, &when::offset);
            Event {
                title: title.into(),
                place: String::new(),
                start: midnight + hour * 3600,
                end: midnight + (hour + 1) * 3600,
                all_day,
                link: None,
            }
        };
        let plans = || Plans {
            marks: (0..31).map(|i| [3, 4, 11, 24, 30].contains(&i)).collect(),
            events: vec![
                event("Anniversaire de Camille", 0, true),
                event("Point d'équipe", 9, false),
                event("Rendez-vous chez le dentiste, au deuxième étage", 14, false),
                event("Cinéma", 20, false),
            ],
            problem: None,
        };
        let free = || Plans {
            marks: vec![],
            events: vec![],
            problem: None,
        };
        let allowed = Access::Allowed;
        let scenes = [
            ("full", some(allowed, list.clone()), Some(plans()), 1000.0),
            ("open", some(allowed, list.clone()), Some(plans()), 560.0),
            ("list", some(allowed, list[..2].to_vec()), None, 1000.0),
            ("empty", some(allowed, vec![]), None, 1000.0),
            ("free", some(allowed, vec![]), Some(free()), 1000.0),
            ("refused", some(Access::Denied, vec![]), None, 1000.0),
            ("off", None, None, 1000.0),
        ];
        let mut panel = Panel::new(Options {
            look: look(),
            ..Default::default()
        })?;
        let language = if fr { "fr" } else { "en" };
        for (name, notices, agenda, most) in scenes {
            let today = today();
            let mut view = View {
                data: Data {
                    notices,
                    agenda,
                    today,
                },
                shape: Shape {
                    most,
                    ..Default::default()
                },
                first: month_after(today, 0),
                chosen: today,
                fr,
                ..Default::default()
            };
            if name == "open" {
                view.open.push("messages".into());
                view.hover = Some(Spot::Note(3));
                view.focus = Some(Spot::Day(view.first + 4));
                view.scroll = 40.0;
            }
            if name == "free" {
                view.chosen = view.first + 9;
            }
            view.lay();
            panel.place(0, 0, W, view.shape.height())?;
            panel.draw(|c| paint(c, &view, &HashMap::new()))?;
            let file = format!("orbit-center-{language}-{name}.bmp");
            panel.save(&std::env::temp_dir().join(file))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_closed_pile_shows_its_newest() {
        let piles = [vec![40.0, 30.0, 30.0], vec![50.0]];
        let closed = lines(&piles, &|_| false);
        let names: Vec<Line> = closed.iter().map(|l| l.0).collect();
        assert_eq!(
            names,
            [
                Line::App(0),
                Line::Note(0, 0),
                Line::App(1),
                Line::Note(1, 0)
            ]
        );
        let open = lines(&piles, &|i| i == 0);
        assert_eq!(open.len(), 6);
        for pair in open.windows(2) {
            assert_eq!(pair[0].1 + pair[0].2, pair[1].1, "one after the other");
        }
    }

    #[test]
    fn months_follow_each_other() {
        let day = days(2026, 12, 31);
        assert_eq!(date(month_after(day, 0)), (2026, 12, 1));
        assert_eq!(date(month_after(day, 2)), (2027, 2, 1));
        assert_eq!(date(month_after(day, -12)), (2025, 12, 1));
        assert_eq!(length(month_after(day, 2)), 28);
        // The 1st of December 2026 is a Tuesday.
        let first = days(2026, 12, 1);
        assert_eq!((column(first, true), column(first, false)), (1, 2));
    }

    #[test]
    fn everything_has_its_place() {
        for (list, refused, agenda) in [
            (0.0, false, false),
            (0.0, true, true),
            (90.0, false, true),
            (5000.0, false, true),
        ] {
            let shape = Shape {
                list,
                most: 700.0,
                refused,
                allow: refused,
                agenda,
            };
            assert!(shape.height() <= 700.0, "{list}");
            let first = days(2027, 5, 1);
            let spots = shape.month_spots(first, true);
            assert_eq!(spots.len(), 3 + 31);
            for (i, (a, r)) in spots.iter().enumerate() {
                assert!(r.x >= 0.0 && r.x + r.w <= W && r.y + r.h <= shape.height());
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
                let hit = super::super::tiles::hit(&spots, x, y);
                assert_eq!(hit, Some(*a), "{i} is covered");
            }
        }
    }

    #[test]
    fn a_line_comes_into_view() {
        assert_eq!(reveal(0.0, 100.0, 300.0, 120.0, 40.0), 76.0);
        assert_eq!(reveal(200.0, 100.0, 300.0, 120.0, 40.0), 104.0);
        assert_eq!(reveal(50.0, 100.0, 300.0, 270.0, 30.0), 200.0);
        assert_eq!(reveal(10.0, 100.0, 60.0, 0.0, 30.0), 0.0);
        let view = rect(0.0, 40.0, 10.0, 100.0);
        assert_eq!(
            seen(rect(0.0, 130.0, 10.0, 30.0), view).map(|r| r.h),
            Some(10.0)
        );
        assert_eq!(seen(rect(0.0, 136.0, 10.0, 30.0), view), None);
    }
}
