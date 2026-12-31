//! The box to type a reminder, or the address of a calendar or a site. It takes the keyboard, and lives on
//! a thread of its own until it is closed.

use crate::reminders::{MAX_TEXT, Repeat};
use crate::when::DAY;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Reminder,
    Source,
    /// A site of the web drawer.
    Site,
    /// The one of the weather.
    City,
    /// The next message of an agent.
    Reply,
    /// The name of a text to keep.
    Snippet,
}

/// What the user entered so far.
#[derive(Clone, Debug)]
pub struct Form {
    pub text: String,
    /// A byte of `text`, between two characters.
    caret: usize,
    /// The time picked by hand, local.
    pub chosen: i64,
    pub repeat: Repeat,
    /// Characters it may hold.
    room: usize,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Action {
    /// Moves the caret.
    Left,
    Right,
    Home,
    End,
    Backspace,
    Delete,
    Day(i64),
    Minutes(i64),
    Repeat(Repeat),
    Submit,
    Close,
}

const STEP: i64 = 5 * 60;

impl Form {
    fn new(kind: Kind, now_local: i64) -> Form {
        Form {
            text: String::new(),
            caret: 0,
            // The next full hour.
            chosen: (now_local.div_euclid(3600) + 1) * 3600,
            repeat: Repeat::Never,
            room: if kind != Kind::Reminder {
                4000
            } else {
                MAX_TEXT
            },
        }
    }

    fn insert(&mut self, text: &str) {
        let left = self.room.saturating_sub(self.text.chars().count());
        // One line: whatever comes with a line break is joined.
        let text: String = text
            .chars()
            .filter(|c| !c.is_control())
            .take(left)
            .collect();
        self.text.insert_str(self.caret, &text);
        self.caret += text.len();
    }

    /// `Submit` and `Close` are for the window.
    fn apply(&mut self, action: Action, now_local: i64) {
        let before = || self.text[..self.caret].chars().next_back();
        let after = || self.text[self.caret..].chars().next();
        match action {
            Action::Left => self.caret -= before().map_or(0, char::len_utf8),
            Action::Right => self.caret += after().map_or(0, char::len_utf8),
            Action::Home => self.caret = 0,
            Action::End => self.caret = self.text.len(),
            Action::Backspace => {
                if let Some(c) = before() {
                    self.caret -= c.len_utf8();
                    self.text.remove(self.caret);
                }
            }
            Action::Delete => {
                if after().is_some() {
                    self.text.remove(self.caret);
                }
            }
            Action::Day(days) => self.pick(self.chosen + days * DAY, now_local),
            Action::Minutes(steps) => self.pick(self.chosen + steps * STEP, now_local),
            Action::Repeat(repeat) => self.repeat = repeat,
            Action::Submit | Action::Close => {}
        }
    }

    /// From the next five minutes to ten years from now.
    fn pick(&mut self, time: i64, now_local: i64) {
        let first = (now_local.div_euclid(STEP) + 1) * STEP;
        self.chosen = time.clamp(first, first + 3650 * DAY);
    }
}

#[cfg(windows)]
pub use win::open;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::logic::Rect;
    use crate::panel::{self, *};
    use crate::reminders::{When, draft};
    use crate::when::{clock, day_name, moment, now, offset};
    use std::sync::atomic::{AtomicBool, Ordering};
    use windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F;
    use windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::Result;

    const WIDTH: f32 = 440.0;
    const FIELD: Rect = Rect {
        x: 16.0,
        y: 42.0,
        w: WIDTH - 32.0,
        h: 36.0,
    };

    static OPEN: AtomicBool = AtomicBool::new(false);

    /// Does nothing while a box is open. `submit` runs on the thread of the box: an error stays
    /// on screen, a success closes the box.
    pub fn open(
        kind: Kind,
        french: bool,
        submit: impl Fn(&Form) -> std::result::Result<(), &'static str> + Send + 'static,
    ) {
        if OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        std::thread::spawn(move || {
            if let Err(e) = run(kind, french, submit) {
                crate::log(&format!("prompt: {e}"));
            }
            OPEN.store(false, Ordering::SeqCst);
        });
    }

    fn local_now() -> i64 {
        let now = now();
        now + offset(now)
    }

    fn height(kind: Kind) -> f32 {
        if kind != Kind::Reminder { 152.0 } else { 236.0 }
    }

    /// Everything that can be clicked, with its label.
    fn buttons(kind: Kind, french: bool) -> Vec<(Rect, Action, &'static str)> {
        let at = |x, y, w| Rect { x, y, w, h: 30.0 };
        let bottom = height(kind) - 44.0;
        let add = match (kind, french) {
            (Kind::Reply, true) => "Envoyer",
            (Kind::Reply, false) => "Send",
            (Kind::Snippet, true) => "Garder",
            (Kind::Snippet, false) => "Keep",
            (Kind::City, true) => "Choisir",
            (Kind::City, false) => "Choose",
            (_, true) => "Ajouter",
            (_, false) => "Add",
        };
        let mut all = vec![
            (at(WIDTH - 42.0, 8.0, 30.0), Action::Close, "✕"),
            (at(WIDTH - 106.0, bottom, 90.0), Action::Submit, add),
        ];
        if kind == Kind::Reminder {
            all.extend([
                (at(16.0, 114.0, 30.0), Action::Day(-1), "‹"),
                (at(184.0, 114.0, 30.0), Action::Day(1), "›"),
                (at(236.0, 114.0, 30.0), Action::Minutes(-1), "−"),
                (at(338.0, 114.0, 30.0), Action::Minutes(1), "+"),
            ]);
            for (i, repeat) in Repeat::ALL.into_iter().enumerate() {
                let chip = at(16.0 + i as f32 * 103.0, 154.0, 99.0);
                all.push((chip, Action::Repeat(repeat), repeat.name(french)));
            }
        }
        all
    }

    fn key(kind: Kind, key: VIRTUAL_KEY, form: &Form) -> Option<Action> {
        Some(match key {
            VK_RETURN => Action::Submit,
            VK_ESCAPE => Action::Close,
            VK_LEFT => Action::Left,
            VK_RIGHT => Action::Right,
            VK_HOME => Action::Home,
            VK_END => Action::End,
            VK_BACK => Action::Backspace,
            VK_DELETE => Action::Delete,
            _ if kind != Kind::Reminder => return None,
            VK_UP => Action::Minutes(1),
            VK_DOWN => Action::Minutes(-1),
            VK_PRIOR => Action::Day(1),
            VK_NEXT => Action::Day(-1),
            VK_TAB => {
                let back = pressed(VK_SHIFT);
                let at = Repeat::ALL.iter().position(|r| *r == form.repeat)?;
                Action::Repeat(Repeat::ALL[(at + if back { 3 } else { 1 }) % 4])
            }
            _ => return None,
        })
    }

    fn pressed(key: VIRTUAL_KEY) -> bool {
        unsafe { GetKeyState(key.0 as i32) < 0 }
    }

    fn run(
        kind: Kind,
        french: bool,
        submit: impl Fn(&Form) -> std::result::Result<(), &'static str>,
    ) -> Result<()> {
        // The address of a calendar gives access to it: kept out of screen sharing, or hidden by
        // dots where Windows refuses that.
        let options = |private| Options {
            keyboard: true,
            private,
            ..Default::default()
        };
        let secret = kind == Kind::Source;
        let (mut panel, dots) = match Panel::new(options(secret)) {
            Ok(panel) => (panel, false),
            Err(_) if secret => (Panel::new(options(false))?, true),
            Err(e) => return Err(e),
        };
        place(&mut panel, kind)?;
        let mut form = Form::new(kind, local_now());
        let mut error = None;
        let (mut hover, mut down) = (None, None);
        draw(&mut panel, kind, french, &form, dots, error, hover)?;
        unsafe {
            let _ = SetForegroundWindow(panel.window);
            let _ = SetFocus(Some(panel.window));
        }
        let buttons = buttons(kind, french);
        while let Some(events) = panel::wait(None) {
            for (_, input) in events {
                let hit = |x, y| buttons.iter().position(|b| b.0.contains(x, y));
                let mut action = None;
                match input {
                    Input::Text(c) => {
                        form.insert(c.encode_utf8(&mut [0; 4]));
                        error = None;
                    }
                    // Ctrl with Alt is how some keyboards type a character.
                    Input::Key(VK_V) if pressed(VK_CONTROL) && !pressed(VK_MENU) => {
                        if let Some(text) = crate::clipboard::read_text(panel.window) {
                            form.insert(text.trim());
                        }
                        error = None;
                    }
                    Input::Key(k) => action = key(kind, k, &form),
                    Input::Wheel(n) if kind == Kind::Reminder && n != 0 => {
                        action = Some(Action::Minutes(-n.signum() as i64));
                    }
                    Input::Move(x, y) => hover = hit(x, y),
                    Input::Leave => hover = None,
                    Input::Down(x, y) => down = hit(x, y),
                    Input::Up(x, y) => {
                        let same = down.take().filter(|b| hit(x, y) == Some(*b));
                        action = same.map(|b| buttons[b].1);
                    }
                    Input::Screen => place(&mut panel, kind)?,
                    Input::Close => return Ok(()),
                    _ => {}
                }
                match action {
                    Some(Action::Close) => return Ok(()),
                    Some(Action::Submit) => match submit(&form) {
                        Ok(()) => return Ok(()),
                        Err(text) => error = Some(text),
                    },
                    Some(action) => {
                        form.apply(action, local_now());
                        error = None;
                    }
                    None => {}
                }
            }
            draw(&mut panel, kind, french, &form, dots, error, hover)?;
        }
        Ok(())
    }

    /// In the middle of the screen the pointer is on, a little high.
    fn place(panel: &mut Panel, kind: Kind) -> Result<()> {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let mut pointer = Default::default();
        unsafe {
            let _ = GetCursorPos(&mut pointer);
            let monitor = MonitorFromPoint(pointer, MONITOR_DEFAULTTOPRIMARY);
            GetMonitorInfoW(monitor, &mut info).ok()?;
        }
        let (work, height) = (info.rcWork, height(kind));
        // On that screen first: its scale is only known there.
        panel.place(work.left, work.top, WIDTH, height)?;
        let x = (work.right - work.left - (WIDTH * panel.scale()) as i32) / 2;
        let y = (work.bottom - work.top - (height * panel.scale()) as i32) / 3;
        panel.place(work.left + x, work.top + y, WIDTH, height)
    }

    fn draw(
        panel: &mut Panel,
        kind: Kind,
        french: bool,
        form: &Form,
        dots: bool,
        error: Option<&str>,
        hover: Option<usize>,
    ) -> Result<()> {
        let now = local_now();
        let read = crate::reminders::parse(&form.text, now);
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let (title, example, hint) = match kind {
            Kind::Reminder => (
                say("Nouveau rappel", "New reminder"),
                say("dans 20 min pâtes", "in 20 min pasta"),
                say(
                    "Aussi : « demain 9h dentiste », « 18:30 appeler »",
                    "Also: “tomorrow 9am dentist”, “18:30 call”",
                ),
            ),
            Kind::Source => (
                say("Ajouter un agenda", "Add a calendar"),
                "https://…",
                say(
                    "Adresse secrète iCal, ou chemin d'un fichier .ics (Ctrl+V)",
                    "Secret iCal address, or path of a .ics file (Ctrl+V)",
                ),
            ),
            Kind::Site => (
                say("Ajouter un site", "Add a site"),
                "https://…",
                say("Son adresse (Ctrl+V)", "Its address (Ctrl+V)"),
            ),
            Kind::City => (
                say("Météo", "Weather"),
                say("Lyon", "London"),
                say("Le nom de ta ville", "The name of your city"),
            ),
            Kind::Reply => (
                say("Répondre à l'agent", "Answer the agent"),
                say("Continue avec les tests", "Go on with the tests"),
                say(
                    "Il reprend sa discussion, sans pouvoir demander de permission",
                    "It goes on with its talk, without a way to ask for permission",
                ),
            ),
            Kind::Snippet => (
                say("Garder ce texte", "Keep this text"),
                say("Signature", "Signature"),
                say(
                    "Son nom dans le menu des textes gardés",
                    "Its name in the menu of kept texts",
                ),
            ),
        };
        let preview = match draft(&form.text, Some(form.chosen), form.repeat, now) {
            Ok(d) if kind == Kind::Reminder => {
                let wall = match d.when {
                    When::At(wall) => wall,
                    When::In(seconds) => now + seconds,
                };
                let repeat = match d.repeat {
                    Repeat::Never => String::new(),
                    repeat => format!(" · {}", repeat.name(french)),
                };
                Some(format!(
                    "{}{repeat} · {}",
                    moment(wall, now, french),
                    d.text
                ))
            }
            _ => None,
        };
        let shown = |text: &str| match dots {
            true => "•".repeat(text.chars().count()),
            false => text.into(),
        };
        let buttons = buttons(kind, french);
        panel.draw(|c| {
            let area = |x, y, w, h| Rect { x, y, w, h };
            let all = area(0.0, 0.0, c.w, c.h);
            let faint = Text {
                color: color(0xffffff, 0.6),
                ..Default::default()
            };
            c.fill(all, 20.0, color(0x101014, 0.98));
            c.outline(all, 20.0, 1.0, color(0xffffff, 0.14));
            let bold = Text {
                bold: true,
                ..Default::default()
            };
            c.text(title, area(16.0, 12.0, 300.0, 22.0), &bold);

            c.fill(FIELD, 10.0, color(0xffffff, 0.1));
            let inside = area(FIELD.x + 12.0, FIELD.y, FIELD.w - 24.0, FIELD.h);
            // As wide as it needs: the clip cuts it, not an ellipsis.
            let wide = 100_000.0;
            let style = Text {
                size: 14.0,
                ..Default::default()
            };
            let caret = c.measure(&shown(&form.text[..form.caret]), wide, &style).0;
            // A long text moves so that the caret stays in sight.
            let moved = (caret - inside.w + 2.0).max(0.0);
            let clip = D2D_RECT_F {
                left: inside.x,
                top: inside.y,
                right: inside.x + inside.w,
                bottom: inside.y + inside.h,
            };
            if form.text.is_empty() {
                let example_style = Text {
                    color: color(0xffffff, 0.35),
                    ..style
                };
                c.text(example, inside, &example_style);
            }
            unsafe {
                c.target
                    .PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_ALIASED)
            };
            c.text(
                &shown(&form.text),
                area(inside.x - moved, inside.y, wide, inside.h),
                &style,
            );
            let x = inside.x + caret - moved + 0.5;
            c.line((x, inside.y + 9.0), (x, inside.y + 27.0), 1.0, WHITE);
            unsafe { c.target.PopAxisAlignedClip() };

            let under = area(18.0, 84.0, WIDTH - 36.0, 20.0);
            match (error, &preview) {
                (Some(error), _) => {
                    let red = Text {
                        color: color(0xff8a80, 1.0),
                        ..Default::default()
                    };
                    c.text(error, under, &red);
                }
                (_, Some(preview)) => c.text(preview, under, &Text::default()),
                _ => c.text(hint, under, &faint),
            }

            // A time in the text wins over the one picked: that one is then dimmed.
            let picker = if read.is_some() { 0.35 } else { 1.0 };
            let center = Text {
                align: Align::Center,
                color: color(0xffffff, picker),
                ..Default::default()
            };
            if kind == Kind::Reminder {
                let day = day_name(form.chosen.div_euclid(DAY), now.div_euclid(DAY), french);
                c.text(&day, area(46.0, 114.0, 138.0, 30.0), &center);
                c.text(&clock(form.chosen), area(266.0, 114.0, 72.0, 30.0), &center);
            }
            let repeat = match &read {
                Some(r) if r.repeat != Repeat::Never => r.repeat,
                _ => form.repeat,
            };
            for (i, (r, action, label)) in buttons.iter().enumerate() {
                let light = if hover == Some(i) { 0.22 } else { 0.1 };
                let (back, front) = match action {
                    Action::Submit => (color(0xffffff, light + 0.7), BLACK),
                    Action::Repeat(it) if *it == repeat => (color(0xffffff, light + 0.7), BLACK),
                    Action::Day(_) | Action::Minutes(_) => {
                        (color(0xffffff, light), color(0xffffff, picker))
                    }
                    _ => (color(0xffffff, light), WHITE),
                };
                c.fill(*r, 15.0, back);
                let style = Text {
                    align: Align::Center,
                    color: front,
                    size: 12.5,
                    ..Default::default()
                };
                c.text(label, *r, &style);
            }
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::when::tests::at;

    #[test]
    fn typing() {
        let now = at(2026, 12, 28, 10, 20);
        let mut form = Form::new(Kind::Reminder, now);
        let act = |form: &mut Form, actions: &[Action]| {
            for a in actions {
                form.apply(*a, now);
            }
        };
        form.insert("né\r\n東");
        assert_eq!((form.text.as_str(), form.caret), ("né東", 6));
        act(&mut form, &[Action::Right, Action::Left, Action::Backspace]);
        assert_eq!((form.text.as_str(), form.caret), ("n東", 1));
        act(&mut form, &[Action::Delete, Action::Delete, Action::Home]);
        act(&mut form, &[Action::Backspace, Action::Left]);
        assert_eq!((form.text.as_str(), form.caret), ("n", 0));
        form.insert(&"é".repeat(MAX_TEXT + 5));
        assert_eq!(form.text.chars().count(), MAX_TEXT);
        act(&mut form, &[Action::End]);
        assert_eq!(form.caret, form.text.len());
    }

    #[test]
    fn picking() {
        let now = at(2026, 12, 28, 10, 20);
        let mut form = Form::new(Kind::Reminder, now);
        assert_eq!(form.chosen, at(2026, 12, 28, 11, 0));
        form.apply(Action::Day(-1), now);
        assert_eq!(form.chosen, at(2026, 12, 28, 10, 25));
        form.apply(Action::Minutes(1), now);
        form.apply(Action::Day(1), now);
        assert_eq!(form.chosen, at(2026, 12, 29, 10, 30));
        form.apply(Action::Repeat(Repeat::Weekly), now);
        assert_eq!(form.repeat, Repeat::Weekly);
    }
}
