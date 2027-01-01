//! The panel of Win+V: a search in all that was copied and kept. Enter, or a click, puts the line
//! where the user was writing. It takes the keyboard, and lives on a thread of its own until it is
//! closed.
//!
//! How `press` and `finish` wait for the right moment to paste is adapted from Smooth
//! (https://github.com/fursonek/smooth, `crates/shell/src/clips.rs` and
//! `crates/platform/src/keys.rs`), Copyright (C) 2026 Smooth contributors, GPL-3.0-only. Changed in
//! January 2027: the keys are released before the other window comes back, not after.

use crate::clipboard::Content;
use crate::widgets::typed::fold;

/// What the search looks in, as `fold` writes it.
fn words(content: &Content) -> String {
    // shortcut: a longer text is found by its start only; search the rest on another thread if missed.
    let start = |s: &str| fold(&s.chars().take(100_000).collect::<String>());
    match content {
        Content::Text(s) | Content::Link(s) => start(s),
        Content::Image(_) => "image".into(),
        Content::Files(paths) => start(&paths.join("\n")),
    }
}

#[cfg(windows)]
pub use win::{open, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::app::file_name;
    use crate::clipboard::{Action, Clipboard, History};
    use crate::icons;
    use crate::launcher::on_shell_thread;
    use crate::logic::{self, Rect, notches, one_line};
    use crate::panel::{self, *};
    use crate::pick_app::matching;
    use crate::switcher::elevated;
    use crate::taskbar::quick::{self, FAINT, SOFT, TEXT, accent, icon, style};
    use crate::taskbar::shell::take_foreground;
    use crate::thumbs::{Source, Thumbs};
    use crate::{alerts, when};
    use std::collections::HashMap;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicIsize, Ordering};
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::Result;

    const W: f32 = 480.0;
    const SIDE: f32 = 14.0;
    const LINES: usize = 7;
    const LINE: f32 = 52.0;
    const FIELD: Rect = at(SIDE, SIDE, W - 2.0 * SIDE, 40.0);
    const LIST: Rect = at(SIDE, 62.0, W - 2.0 * SIDE, LINES as f32 * LINE);
    const FOOT: Rect = at(SIDE, LIST.y + LIST.h, W - 2.0 * SIDE, 32.0);
    const H: f32 = FOOT.y + FOOT.h;
    /// How long the user may hold a key down, or the other window take to come back.
    const PATIENCE: Duration = Duration::from_secs(3);
    const TURN: Duration = Duration::from_millis(12);

    const fn at(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }

    enum Pick {
        Entry(u64),
        Snippet(String),
    }

    struct Line {
        pick: Pick,
        words: String,
        text: String,
        sub: String,
        icon: &'static str,
        pinned: bool,
        image: Option<Arc<Vec<u8>>>,
    }

    /// The newest first, then the snippets.
    fn lines(history: &History, french: bool) -> Vec<Line> {
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let signs = |s: &str| format!("{} {}", s.chars().count(), say("caractères", "characters"));
        let entries = history.entries.iter().map(|e| {
            let start = |s: &str| one_line(&s.chars().take(400).collect::<String>());
            let (icon, text, mut sub) = match &e.content {
                Content::Text(s) => (icons::TYPE, start(s), signs(s)),
                Content::Link(s) => (icons::LINK, start(s), say("Lien", "Link").into()),
                Content::Image(png) => {
                    let size = logic::png_size(png).map(|(w, h)| format!("{w} × {h}"));
                    (icons::IMAGE, "Image".into(), size.unwrap_or_default())
                }
                Content::Files(paths) => {
                    let names = paths.iter().take(6).map(|p| file_name(p.as_ref()));
                    let names = names.collect::<Vec<_>>().join(", ");
                    let count = format!("{} {}", paths.len(), say("fichier(s)", "file(s)"));
                    (icons::FILES, names, count)
                }
            };
            if e.time != 0 {
                let time = alerts::time(e.time, when::now(), false, when::offset, french);
                sub = format!("{sub} · {time}");
            }
            Line {
                pick: Pick::Entry(e.id),
                words: words(&e.content),
                text,
                sub,
                icon,
                pinned: e.pinned,
                image: match &e.content {
                    Content::Image(png) => Some(png.clone()),
                    _ => None,
                },
            }
        });
        let snippets = history.snippets.iter().map(|s| Line {
            pick: Pick::Snippet(s.name.clone()),
            words: format!(
                "{}\n{}",
                fold(&s.name),
                words(&Content::Text(s.text.clone()))
            ),
            text: one_line(&s.text),
            sub: format!("{} · {}", say("Gardé", "Kept"), one_line(&s.name)),
            icon: icons::PIN,
            pinned: false,
            image: None,
        });
        entries.chain(snippets).collect()
    }

    static OPEN: AtomicBool = AtomicBool::new(false);
    /// The open panel, 0 without one.
    static WINDOW: AtomicIsize = AtomicIsize::new(0);

    /// Opens the panel, or closes the open one. `say` gets what the user has to know, on the
    /// thread of the panel.
    pub fn open(
        clipboard: Clipboard,
        french: bool,
        say: impl FnOnce(&'static str) + Send + 'static,
    ) {
        if OPEN.swap(true, Ordering::SeqCst) {
            let window = HWND(WINDOW.load(Ordering::SeqCst) as _);
            if !window.is_invalid() {
                let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
            }
            return;
        }
        let to = unsafe { GetForegroundWindow() }.0 as isize;
        on_shell_thread(move || {
            let history = clipboard.history.lock().unwrap().clone();
            let done = Picker::new(&history, HWND(to as _), french).and_then(|mut picker| {
                // Its pictures are in the lines too: nothing big is held twice.
                drop(history);
                WINDOW.store(picker.panel.window.0 as isize, Ordering::SeqCst);
                let chosen = picker.run()?;
                Ok((picker, chosen))
            });
            WINDOW.store(0, Ordering::SeqCst);
            match done {
                Ok((picker, Some(pick))) => {
                    if let Some(text) = finish(picker, pick, &clipboard, french) {
                        say(text);
                    }
                }
                Ok((picker, None)) => {
                    // Closed by a key and not by a click elsewhere: typing goes on where it was.
                    if unsafe { GetForegroundWindow() } == picker.panel.window {
                        take_foreground(picker.to);
                    }
                }
                Err(e) => crate::log(&format!("copies: {e}")),
            }
            OPEN.store(false, Ordering::SeqCst);
        });
    }

    fn held(keys: &[VIRTUAL_KEY]) -> bool {
        (keys.iter()).any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0)
    }

    /// Would turn Ctrl+V into something else, or repeat in the other window: Enter sends a message.
    fn busy() -> bool {
        held(&[
            VK_LWIN, VK_RWIN, VK_SHIFT, VK_CONTROL, VK_MENU, VK_RETURN, VK_V,
        ])
    }

    /// Puts `pick` on the clipboard, goes back to the window the user was in and pastes there.
    /// Returns what the user has to know.
    fn finish(
        picker: Picker,
        pick: Pick,
        clipboard: &Clipboard,
        french: bool,
    ) -> Option<&'static str> {
        let say = |fr, en| Some(if french { fr } else { en });
        let end = Instant::now() + PATIENCE;
        while busy() && Instant::now() < end {
            panel::wait(Some(TURN))?;
        }
        let before = unsafe { GetClipboardSequenceNumber() };
        clipboard.send(match pick {
            Pick::Entry(id) => Action::Restore(id),
            Pick::Snippet(name) => Action::CopySnippet(name),
        });
        // The thread of the history writes it: done once it let the clipboard go.
        let end = Instant::now() + PATIENCE;
        while unsafe { GetClipboardSequenceNumber() } == before
            || unsafe { GetOpenClipboardWindow() }.is_ok()
        {
            if Instant::now() > end {
                return say("Copie impossible", "Could not copy");
            }
            std::thread::sleep(TURN);
        }
        let to = picker.to;
        // Windows keeps our keys from the window of an administrator.
        let closed = !unsafe { IsWindow(Some(to)) }.as_bool()
            || elevated(to) && !elevated(picker.panel.window);
        take_foreground(to);
        drop(picker);
        if closed || !press(to) {
            return say("Copié : Ctrl+V pour coller", "Copied: Ctrl+V to paste");
        }
        None
    }

    /// Ctrl+V, once `to` has the keyboard. False when it could not be sent.
    fn press(to: HWND) -> bool {
        let end = Instant::now() + PATIENCE;
        let mut there = None;
        while Instant::now() < end {
            if unsafe { GetForegroundWindow() } != to {
                there = None;
            } else if [VK_CONTROL, VK_V].iter().all(|k| held(&[*k])) {
                // The user was quicker: once more would paste it twice.
                return true;
            } else if !busy() {
                // The window needs a moment to give the keyboard to the field that had it.
                let since = there.get_or_insert_with(Instant::now).elapsed();
                if since >= Duration::from_millis(30) {
                    let key = |key, flags| INPUT {
                        r#type: INPUT_KEYBOARD,
                        Anonymous: INPUT_0 {
                            ki: KEYBDINPUT {
                                wVk: key,
                                dwFlags: flags,
                                ..Default::default()
                            },
                        },
                    };
                    let down = KEYBD_EVENT_FLAGS(0);
                    let keys = [
                        key(VK_CONTROL, down),
                        key(VK_V, down),
                        key(VK_V, KEYEVENTF_KEYUP),
                        key(VK_CONTROL, KEYEVENTF_KEYUP),
                    ];
                    return unsafe { SendInput(&keys, size_of::<INPUT>() as i32) } == 4;
                }
            }
            std::thread::sleep(TURN);
        }
        false
    }

    struct Picker {
        panel: Panel,
        /// Where the user was writing.
        to: HWND,
        french: bool,
        lines: Vec<Line>,
        query: String,
        /// Those that match, by their place in `lines`.
        found: Vec<usize>,
        first: usize,
        /// The line of `found` that Enter takes.
        chosen: usize,
        thumbs: Thumbs,
        /// By place in `lines`.
        pictures: HashMap<usize, ID2D1Bitmap>,
    }

    impl Picker {
        fn new(history: &History, to: HWND, french: bool) -> Result<Picker> {
            quick::read_accent();
            let waker = Waker::here();
            let lines = lines(history, french);
            let mut picker = Picker {
                panel: Panel::new(Options {
                    keyboard: true,
                    look: quick::look(),
                    ..Default::default()
                })?,
                to,
                french,
                found: (0..lines.len()).collect(),
                lines,
                query: String::new(),
                first: 0,
                chosen: 0,
                thumbs: Thumbs::start(move || waker.wake()),
                pictures: HashMap::new(),
            };
            picker.center()?;
            Ok(picker)
        }

        fn run(&mut self) -> Result<Option<Pick>> {
            self.draw()?;
            take_foreground(self.panel.window);
            let _ = unsafe { SetFocus(Some(self.panel.window)) };
            let (mut wheel, mut down, mut pointer) = (0, None, None);
            while let Some(events) = panel::wait(None) {
                for (_, input) in events {
                    let mut pick = None;
                    match input {
                        Input::Text(c) => {
                            self.query.push(c);
                            self.search();
                        }
                        Input::Key(VK_BACK) => {
                            self.query.pop();
                            self.search();
                        }
                        Input::Key(VK_RETURN) => pick = Some(self.chosen),
                        Input::Key(VK_DOWN) => self.choose(1),
                        Input::Key(VK_UP) => self.choose(-1),
                        Input::Key(VK_NEXT) => self.choose(LINES as isize),
                        Input::Key(VK_PRIOR) => self.choose(-(LINES as isize)),
                        Input::Wheel(delta) => {
                            let by = notches(&mut wheel, delta) as isize;
                            let last = self.found.len().saturating_sub(LINES);
                            self.first = self.first.saturating_add_signed(by).min(last);
                            self.chosen = (self.chosen).clamp(self.first, self.first + LINES - 1);
                        }
                        // The panel opened under a pointer that rests: this chooses nothing.
                        Input::Move(x, y) => {
                            let moved = pointer.replace((x, y)).is_some_and(|p| p != (x, y));
                            if let Some(i) = self.line(x, y).filter(|_| moved) {
                                self.chosen = i;
                            }
                        }
                        Input::Down(x, y) => down = self.line(x, y),
                        Input::Up(x, y) => {
                            pick = down.take().filter(|i| self.line(x, y) == Some(*i));
                        }
                        Input::Screen => self.center()?,
                        Input::Key(VK_ESCAPE) | Input::Blur | Input::Close => return Ok(None),
                        _ => {}
                    }
                    if let Some(&i) = pick.and_then(|i| self.found.get(i)) {
                        return Ok(Some(self.lines.swap_remove(i).pick));
                    }
                }
                self.draw()?;
            }
            Ok(None)
        }

        fn search(&mut self) {
            let all = self.lines.iter().map(|l| &*l.words);
            self.found = matching(all, &fold(&self.query));
            (self.first, self.chosen) = (0, 0);
        }

        fn choose(&mut self, by: isize) {
            let last = self.found.len().saturating_sub(1);
            self.chosen = self.chosen.saturating_add_signed(by).min(last);
            let least = (self.chosen + 1).saturating_sub(LINES);
            self.first = self.first.clamp(least, self.chosen);
        }

        /// The place in `found` of the line there.
        fn line(&self, x: f32, y: f32) -> Option<usize> {
            let i = self.first + ((y - LIST.y) / LINE) as usize;
            (LIST.contains(x, y) && i < self.found.len()).then_some(i)
        }

        /// On the screen of the window the user is in, a little high.
        fn center(&mut self) -> Result<()> {
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            unsafe {
                let monitor = MonitorFromWindow(self.to, MONITOR_DEFAULTTOPRIMARY);
                GetMonitorInfoW(monitor, &mut info).ok()?;
            }
            let work = info.rcWork;
            // On that screen first: its scale is only known there.
            self.panel.place(work.left, work.top, W, H)?;
            let k = self.panel.scale();
            let x = work.left + (work.right - work.left - (W * k) as i32) / 2;
            let y = work.top + (work.bottom - work.top - (H * k) as i32) / 3;
            self.panel.place(x, y, W, H)
        }

        /// The pictures in sight that are ready. The others are asked for.
        fn load(&mut self) {
            for &i in self.found.iter().skip(self.first).take(LINES) {
                if let Some(png) = &self.lines[i].image
                    && !self.pictures.contains_key(&i)
                    && let Some(t) = self.thumbs.get(i as u64, || Source::Image(png.clone()))
                    && let Ok(picture) = self.panel.thumb(&t)
                {
                    self.pictures.insert(i, picture);
                }
            }
        }

        fn draw(&mut self) -> Result<()> {
            self.load();
            let say = |fr: &'static str, en: &'static str| if self.french { fr } else { en };
            let (found, lines, pictures) = (&self.found, &self.lines, &self.pictures);
            let (first, chosen, query) = (self.first, self.chosen, &self.query);
            self.panel.draw(|c| {
                quick::back(c, at(0.0, 0.0, c.w, c.h), 20.0);
                c.fill(FIELD, 20.0, quick::CARD);
                let mark = at(FIELD.x + 10.0, FIELD.y, 26.0, FIELD.h);
                icon(c, icons::SEARCH, mark, 16.0, SOFT);
                let inside = at(FIELD.x + 44.0, FIELD.y, FIELD.w - 60.0, FIELD.h);
                let typed = style(14.0, TEXT);
                let caret = c.measure(query, 10_000.0, &typed).0.min(inside.w);
                c.fill(at(inside.x + caret, FIELD.y + 12.0, 1.5, 16.0), 0.0, TEXT);
                if query.is_empty() {
                    let hint = say("Chercher dans tes copies", "Search your copies");
                    let after = at(inside.x + 5.0, inside.y, inside.w, inside.h);
                    c.text(hint, after, &style(14.0, SOFT));
                } else {
                    c.text(query, inside, &typed);
                }
                for (i, &n) in found.iter().skip(first).take(LINES).enumerate() {
                    let line = &lines[n];
                    let r = at(LIST.x, LIST.y + i as f32 * LINE, LIST.w - 8.0, LINE - 3.0);
                    let lit = first + i == chosen;
                    if lit {
                        c.fill(r, 13.0, FAINT);
                    }
                    let place = at(r.x + 8.0, r.y + 6.0, 54.0, r.h - 12.0);
                    match pictures.get(&n) {
                        Some(picture) => c.picture(picture, fit(picture, place), 1.0),
                        None => icon(c, line.icon, place, 18.0, if lit { accent() } else { SOFT }),
                    }
                    let wide = r.w - 74.0 - if line.pinned { 32.0 } else { 12.0 };
                    let text = at(r.x + 74.0, r.y + 5.0, wide, 21.0);
                    c.text(&line.text, text, &style(14.0, TEXT));
                    let sub = at(text.x, r.y + 26.0, wide, 17.0);
                    c.text(&line.sub, sub, &style(12.0, SOFT));
                    if line.pinned {
                        let pin = at(r.x + r.w - 30.0, r.y, 22.0, r.h);
                        icon(c, icons::PIN, pin, 13.0, SOFT);
                    }
                }
                let middle = Text {
                    align: Align::Center,
                    ..style(13.0, SOFT)
                };
                if found.is_empty() {
                    let text = if lines.is_empty() {
                        say("Rien de copié pour l'instant", "Nothing copied yet")
                    } else {
                        say("Aucune copie ne contient ça", "No copy has this")
                    };
                    c.text(text, at(LIST.x, LIST.y, LIST.w, 80.0), &middle);
                }
                if found.len() > LINES {
                    let h = (LIST.h * LINES as f32 / found.len() as f32).max(24.0);
                    let most = (found.len() - LINES) as f32;
                    let y = LIST.y + (LIST.h - h) * first as f32 / most;
                    let bar = at(LIST.x + LIST.w - 3.0, y, 3.0, h);
                    c.fill(bar, 1.5, color(0xffffff, 0.25));
                }
                let keys = say(
                    "Entrée : coller · Échap : fermer",
                    "Enter: paste · Esc: close",
                );
                c.text(
                    keys,
                    FOOT,
                    &Text {
                        size: 12.0,
                        ..middle
                    },
                );
            })
        }
    }

    /// As large as it can be in `r`, in its middle.
    fn fit(picture: &ID2D1Bitmap, r: Rect) -> Rect {
        let size = unsafe { picture.GetSize() };
        let k = (r.w / size.width).min(r.h / size.height);
        let (w, h) = (size.width * k, size.height * k);
        at(r.x + (r.w - w) / 2.0, r.y + (r.h - h) / 2.0, w, h)
    }

    /// `--probe-paste`: pictures of the panel in %TEMP%, with made up copies. With `show`, Win+V
    /// works for a minute instead, on the real history.
    pub fn probe() -> Result<()> {
        if std::env::args().any(|a| a == "show") {
            let clipboard = Clipboard::start(|| {});
            let _hotkeys = crate::hotkeys::Hotkeys::start(move |action| {
                if action == "paste" {
                    let say = |text: &str| crate::log(&format!("copies: {text}"));
                    open(clipboard.clone(), when::french(), say);
                }
            });
            std::thread::sleep(Duration::from_secs(60));
            return Ok(());
        }
        use windows::Win32::System::Com::*;
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let pixels: Vec<u8> = (0..320 * 180u32)
            .flat_map(|i| [(i % 320 / 2) as u8 + 90, (i / 320) as u8, 120, 255])
            .collect();
        let png = crate::picture::screen_png(320, 180, &pixels)?;
        let now = when::now();
        let text = |s: &str| Content::from_text(s.into());
        let mut history = History::default();
        history.entries = [
            text("On se retrouve jeudi à 14 h devant la gare ?"),
            text("https://example.com/recettes/tarte-aux-pommes"),
            Content::Image(Arc::new(png)),
            Content::Files(vec![
                r"C:\Cours\Synthèse.pdf".into(),
                r"C:\Cours\Plan.docx".into(),
            ]),
            text("fn main() {\n    println!(\"Bonjour\");\n}"),
            text("12 rue des Lilas, 4000 Liège"),
            text("Merci pour ton aide, je te rappelle jeudi dans la journée si tout est prêt."),
            text("#8B7CF6"),
            text("git log --oneline"),
        ]
        .into_iter()
        .zip(0..)
        .map(|(content, id)| crate::clipboard::Entry {
            id,
            pinned: id == 5,
            content,
            time: now - id as i64 * 900,
        })
        .collect();
        history.snippets = vec![crate::clipboard::Snippet {
            name: "Signature".into(),
            text: "Bonne journée, à jeudi".into(),
        }];
        for (name, history, query) in [
            ("all", &history, ""),
            ("search", &history, "jeudi"),
            ("nothing", &history, "lundi"),
            ("empty", &History::default(), ""),
        ] {
            let mut picker = Picker::new(history, HWND::default(), true)?;
            picker.query = query.into();
            picker.search();
            picker.draw()?;
            // The preview of the image comes from its own thread.
            panel::wait(Some(Duration::from_secs(1)));
            picker.draw()?;
            let file = format!("orbit-paste-{name}.bmp");
            picker.panel.save(&std::env::temp_dir().join(file))?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::pick_app::matching;

    #[test]
    fn a_search_finds_copies_whatever_the_accents() {
        let all = [
            Content::Text("Réunion jeudi\nà l'école".into()),
            Content::Link("https://example.com/Jeudi_soir".into()),
            Content::Image(Default::default()),
            Content::Files(vec![r"C:\Cours\Été\notes.pdf".into()]),
        ]
        .map(|c| words(&c));
        let find = |query| matching(all.iter().map(|w| &**w), &fold(query));
        assert_eq!(find("  "), [0, 1, 2, 3]);
        assert_eq!(find("JEUDI"), [0, 1]);
        assert_eq!(find("ecole réunion"), [0]);
        assert_eq!(find("jeudi_soir"), [1]);
        assert_eq!(find("image"), [2]);
        assert_eq!(find("ete notes"), [3]);
        assert!(find("lundi").is_empty());
    }
}
