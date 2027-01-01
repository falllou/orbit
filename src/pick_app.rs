//! The window to choose the app of a place of the launcher: a search and the apps of the Start
//! menu with their icons, or a file. It takes the keyboard, and lives on a thread of its own until
//! it is closed.

/// The names that hold every word of `query`, by their place.
pub fn matching<'a>(names: impl Iterator<Item = &'a str>, query: &str) -> Vec<usize> {
    let query = query.to_lowercase();
    let holds = |name: &str| {
        let name = name.to_lowercase();
        query.split_whitespace().all(|word| name.contains(word))
    };
    let all = names.enumerate().filter(|(_, name)| holds(name));
    all.map(|(i, _)| i).collect()
}

#[cfg(windows)]
pub use win::{Choice, open, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::fonts::Font;
    use crate::icons;
    use crate::launcher::{Slot, Target, on_shell_thread, shell_name};
    use crate::logic::Rect;
    use crate::panel::{self, *};
    use crate::picture;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::time::Duration;
    use windows::Win32::Foundation::E_FAIL;
    use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::Result;

    const W: f32 = 420.0;
    const H: f32 = 480.0;
    const SIDE: f32 = 18.0;
    const LINES: usize = 7;
    const LINE: f32 = 42.0;
    const FIELD: Rect = at(SIDE, 70.0, W - 2.0 * SIDE, 38.0);
    const LIST: Rect = at(SIDE, 118.0, W - 2.0 * SIDE, LINES as f32 * LINE);
    const FILE: Rect = at(SIDE, H - 50.0, 236.0, 34.0);
    const CANCEL: Rect = at(W - SIDE - 138.0, H - 50.0, 138.0, 34.0);

    const TEXT: Color = color(0xf5f3ee, 1.0);
    const SOFT: Color = color(0xa8a7a3, 1.0);
    const CARD: Color = color(0x1c1c1e, 1.0);
    const OVER: Color = color(0x2c2c2e, 1.0);

    const fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    pub enum Choice {
        App(Slot),
        /// The user wants a file instead.
        File,
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Spot {
        /// A place of the list, from the first in sight.
        Line(usize),
        File,
        Cancel,
    }

    static OPEN: AtomicBool = AtomicBool::new(false);

    /// Does nothing while such a window is open. `place` counts from 0. `done` runs on the thread
    /// of the window, only when something was chosen.
    pub fn open(
        place: usize,
        apps: Vec<Slot>,
        french: bool,
        done: impl FnOnce(Choice) + Send + 'static,
    ) {
        if OPEN.swap(true, Ordering::SeqCst) {
            return;
        }
        on_shell_thread(move || {
            let chosen = Picker::new(place, apps, french).and_then(|mut p| p.run());
            OPEN.store(false, Ordering::SeqCst);
            match chosen {
                Ok(Some(choice)) => done(choice),
                Ok(None) => {}
                Err(e) => crate::log(&format!("app list: {e}")),
            }
        });
    }

    struct Picker {
        panel: Panel,
        place: usize,
        french: bool,
        apps: Vec<Slot>,
        query: String,
        /// Those that match, by their place in `apps`.
        found: Vec<usize>,
        first: usize,
        /// The line of `found` that Enter takes.
        chosen: usize,
        hover: Option<Spot>,
        /// By place in `apps`. `None` for one that cannot be read.
        icons: HashMap<usize, Option<ID2D1Bitmap>>,
    }

    impl Picker {
        fn new(place: usize, apps: Vec<Slot>, french: bool) -> Result<Picker> {
            let panel = Panel::new(Options {
                keyboard: true,
                ..Default::default()
            })?;
            let mut picker = Picker {
                panel,
                place,
                french,
                found: (0..apps.len()).collect(),
                apps,
                query: String::new(),
                first: 0,
                chosen: 0,
                hover: None,
                icons: HashMap::new(),
            };
            picker.center()?;
            Ok(picker)
        }

        fn run(&mut self) -> Result<Option<Choice>> {
            self.draw()?;
            unsafe {
                let _ = SetForegroundWindow(self.panel.window);
                let _ = SetFocus(Some(self.panel.window));
            }
            let mut wheel = 0;
            let mut down = None;
            loop {
                // An icon takes a few milliseconds: one at a time, between two inputs.
                let loaded = self.load_icon();
                let timeout = loaded.then_some(Duration::ZERO);
                let Some(events) = panel::wait(timeout) else {
                    return Ok(None);
                };
                for (_, input) in events {
                    let mut spot = None;
                    match input {
                        Input::Text(c) if !c.is_control() => {
                            self.query.push(c);
                            self.search();
                        }
                        Input::Key(VK_BACK) => {
                            self.query.pop();
                            self.search();
                        }
                        Input::Key(VK_ESCAPE) => return Ok(None),
                        Input::Key(VK_RETURN) => {
                            spot = Some(Spot::Line(self.chosen.wrapping_sub(self.first)))
                        }
                        Input::Key(VK_DOWN) => self.choose(1),
                        Input::Key(VK_UP) => self.choose(-1),
                        Input::Key(VK_NEXT) => self.choose(LINES as isize),
                        Input::Key(VK_PRIOR) => self.choose(-(LINES as isize)),
                        Input::Wheel(delta) => {
                            let lines = crate::logic::notches(&mut wheel, delta) as isize;
                            self.first = (self.first.saturating_add_signed(lines)).min(self.last());
                        }
                        Input::Move(x, y) => {
                            self.hover = self.spot(x, y);
                            if let Some(Spot::Line(i)) = self.hover {
                                self.chosen = self.first + i;
                            }
                        }
                        Input::Leave => self.hover = None,
                        Input::Down(x, y) => down = self.spot(x, y),
                        Input::Up(x, y) => {
                            spot = down.take().filter(|s| self.spot(x, y) == Some(*s))
                        }
                        Input::Screen => self.center()?,
                        Input::Close => return Ok(None),
                        _ => {}
                    }
                    match spot {
                        Some(Spot::Line(i)) => {
                            if let Some(&app) = self.found.get(self.first.wrapping_add(i)) {
                                return Ok(Some(Choice::App(self.apps.swap_remove(app))));
                            }
                        }
                        Some(Spot::File) => return Ok(Some(Choice::File)),
                        Some(Spot::Cancel) => return Ok(None),
                        None => {}
                    }
                }
                self.draw()?;
            }
        }

        fn last(&self) -> usize {
            self.found.len().saturating_sub(LINES)
        }

        fn search(&mut self) {
            self.found = matching(self.apps.iter().map(|a| &*a.name), &self.query);
            (self.first, self.chosen) = (0, 0);
        }

        fn choose(&mut self, by: isize) {
            let last = self.found.len().saturating_sub(1);
            self.chosen = self.chosen.saturating_add_signed(by).min(last);
            let least = (self.chosen + 1).saturating_sub(LINES);
            self.first = self.first.clamp(least, self.chosen.max(least));
        }

        fn spot(&self, x: f32, y: f32) -> Option<Spot> {
            if LIST.contains(x, y) {
                let i = ((y - LIST.y) / LINE) as usize;
                return (self.first + i < self.found.len()).then_some(Spot::Line(i));
            }
            [(FILE, Spot::File), (CANCEL, Spot::Cancel)]
                .into_iter()
                .find(|s| s.0.contains(x, y))
                .map(|s| s.1)
        }

        /// Reads one icon that is in sight. False once there is none left.
        fn load_icon(&mut self) -> bool {
            let mut seen = self.found.iter().skip(self.first).take(LINES);
            let Some(&i) = seen.find(|i| !self.icons.contains_key(i)) else {
                return false;
            };
            let name = shell_name(&self.apps[i].target);
            let bytes = name.and_then(|n| picture::of_item(&n, 48, true).ok());
            let icon = bytes.and_then(|b| self.panel.load(&b).ok());
            self.icons.insert(i, icon);
            true
        }

        /// In the middle of the screen the pointer is on.
        fn center(&mut self) -> Result<()> {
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
            let work = info.rcWork;
            // On that screen first: its scale is only known there.
            self.panel.place(work.left, work.top, W, H)?;
            let k = self.panel.scale();
            let x = work.left + (work.right - work.left - (W * k) as i32) / 2;
            let y = work.top + (work.bottom - work.top - (H * k) as i32) / 2;
            // Pictures belong to the panel as it was.
            self.icons.clear();
            self.panel.place(x, y, W, H)
        }

        fn draw(&mut self) -> Result<()> {
            let say = |fr: &'static str, en: &'static str| if self.french { fr } else { en };
            let title = format!("{} {}", say("Place", "Place"), self.place + 1);
            let hint = say(
                "Quelle app veux-tu garder sous la main ?",
                "Which app do you want at hand?",
            );
            let style = |size, color| Text {
                size,
                color,
                ..Default::default()
            };
            let bold = |size, color| Text {
                bold: true,
                ..style(size, color)
            };
            let sign = |size, color| Text {
                font: Font::Icon,
                align: Align::Center,
                ..style(size, color)
            };
            let wide = W - 2.0 * SIDE;
            let (found, apps, icons) = (&self.found, &self.apps, &self.icons);
            let (first, chosen, hover, query) = (self.first, self.chosen, self.hover, &self.query);
            self.panel.draw(|c| {
                let all = at(0.0, 0.0, c.w, c.h);
                c.fill(all, 24.0, color(0x0a0a0b, 1.0));
                c.outline(all, 24.0, 1.0, color(0xffffff, 0.12));
                c.text(&title, at(SIDE, 14.0, wide, 26.0), &bold(17.0, TEXT));
                c.text(hint, at(SIDE, 40.0, wide, 20.0), &style(13.0, SOFT));
                c.fill(FIELD, 19.0, CARD);
                let mark = at(FIELD.x + 8.0, FIELD.y, 28.0, FIELD.h);
                c.text(icons::SEARCH, mark, &sign(16.0, SOFT));
                let inside = at(FIELD.x + 40.0, FIELD.y, FIELD.w - 56.0, FIELD.h);
                let typed = style(14.0, TEXT);
                let caret = c.measure(query, inside.w, &typed).0.min(inside.w);
                c.fill(at(inside.x + caret, FIELD.y + 11.0, 1.5, 16.0), 0.0, TEXT);
                if query.is_empty() {
                    let hint = say("Chercher une app", "Search an app");
                    let after = at(inside.x + 5.0, inside.y, inside.w, inside.h);
                    c.text(hint, after, &style(14.0, SOFT));
                } else {
                    c.text(query, inside, &typed);
                }
                for (i, app) in found.iter().skip(first).take(LINES).enumerate() {
                    let r = at(LIST.x, LIST.y + i as f32 * LINE, LIST.w - 10.0, LINE - 3.0);
                    if first + i == chosen {
                        c.fill(r, 13.0, OVER);
                    }
                    let place = at(r.x + 9.0, r.y + 6.5, 26.0, 26.0);
                    match icons.get(app) {
                        Some(Some(icon)) => c.picture(icon, place, 1.0),
                        _ => c.text(icons::LAYOUT_GRID, place, &sign(17.0, SOFT)),
                    }
                    let name = at(r.x + 46.0, r.y, r.w - 56.0, r.h);
                    c.text(&apps[*app].name, name, &style(14.0, TEXT));
                }
                if found.is_empty() {
                    let none = Text {
                        align: Align::Center,
                        ..style(13.0, SOFT)
                    };
                    let text = say("Aucune app à ce nom", "No app has this name");
                    c.text(text, at(LIST.x, LIST.y, LIST.w, 60.0), &none);
                }
                if found.len() > LINES {
                    let k = LIST.h / found.len() as f32;
                    let h = (LINES as f32 * k).max(24.0);
                    let most = (found.len() - LINES) as f32;
                    let y = LIST.y + (LIST.h - h) * first as f32 / most;
                    let bar = at(LIST.x + LIST.w - 4.0, y, 3.0, h);
                    c.fill(bar, 1.5, color(0xffffff, 0.25));
                }
                let file = say("Choisir un fichier…", "Choose a file…");
                let cancel = say("Annuler", "Cancel");
                for (r, text, spot) in [(FILE, file, Spot::File), (CANCEL, cancel, Spot::Cancel)] {
                    let over = hover == Some(spot);
                    c.fill(r, 17.0, if over { OVER } else { CARD });
                    let text_style = Text {
                        align: Align::Center,
                        ..bold(13.0, TEXT)
                    };
                    c.text(text, r, &text_style);
                }
            })
        }
    }

    /// `--probe-pick-app`: shows the window with the apps of this PC, or made up ones, and logs only whether
    /// something was chosen. Changes nothing.
    pub fn probe() -> Result<()> {
        let (tell, heard) = std::sync::mpsc::channel();
        crate::launcher::list_apps(move |apps| {
            let _ = tell.send(apps);
        });
        // Wine has no list of apps.
        let made_up = |_| {
            let names = [
                "Agenda",
                "Bloc-notes",
                "Calculatrice",
                "Courrier",
                "Dessin",
                "Horloge",
            ];
            let all = names.into_iter().chain(["Musique", "Photos", "Terminal"]);
            let slot = |name| Some(Slot::new(Target::app(name)?, Some(name)));
            all.filter_map(slot).collect()
        };
        let apps = heard.recv().map_err(|_| E_FAIL)?.unwrap_or_else(made_up);
        unsafe {
            use windows::Win32::System::Com::*;
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        let chosen = Picker::new(0, apps, true)?.run()?;
        crate::log(&format!("app list: chosen {}", chosen.is_some()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::matching;

    #[test]
    fn a_search_finds_every_word_in_any_case() {
        let names = ["Bloc-notes", "Éditeur de Texte", "Texte rapide"];
        let find = |query| matching(names.into_iter(), query);
        assert_eq!(find(""), [0, 1, 2]);
        assert_eq!(find("TEXTE"), [1, 2]);
        assert_eq!(find("texte éd"), [1]);
        assert!(find("musique").is_empty());
    }
}
