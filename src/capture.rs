//! Screenshots, snips, films and the colour picker, with the list of the last captures. Pictures go
//! to the Screenshots folder and to the clipboard, films to the Videos folder.

use crate::json::{Json, parse_json};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

/// How many captures the list keeps. The files themselves are never deleted.
const KEPT: usize = 12;

/// Pixels of a screen: blue, green, red and one ignored byte each, top row first.
#[derive(Clone, Debug, PartialEq)]
struct Shot {
    w: usize,
    h: usize,
    pixels: Vec<u8>,
}

impl Shot {
    /// Red, green, blue. `None` outside.
    fn color(&self, x: i32, y: i32) -> Option<[u8; 3]> {
        let (x, y) = (usize::try_from(x).ok()?, usize::try_from(y).ok()?);
        if x >= self.w || y >= self.h {
            return None;
        }
        let p = self.pixels.get((y * self.w + x) * 4..)?.get(..3)?;
        Some([p[2], p[1], p[0]])
    }

    fn crop(&self, a: Area) -> Shot {
        let rows = self.pixels.chunks_exact(self.w * 4).skip(a.y).take(a.h);
        Shot {
            w: a.w,
            h: a.h,
            pixels: rows
                .flat_map(|r| &r[a.x * 4..][..a.w * 4])
                .copied()
                .collect(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    x: usize,
    y: usize,
    w: usize,
    h: usize,
}

/// From one pixel to another, both included, inside a screen of `w` by `h`. `None` when it is so
/// small that the user only clicked.
fn area(a: (i32, i32), b: (i32, i32), w: usize, h: usize) -> Option<Area> {
    const CLICK: usize = 4;
    let side = |a: i32, b: i32, max: usize| {
        let inside = |v: i32| (v.max(0) as usize).min(max.saturating_sub(1));
        let (a, b) = (inside(a), inside(b));
        (a.min(b), a.abs_diff(b) + 1)
    };
    let ((x, w), (y, h)) = (side(a.0, b.0, w), side(a.1, b.1, h));
    (w >= CLICK && h >= CLICK).then_some(Area { x, y, w, h })
}

fn hex([r, g, b]: [u8; 3]) -> String {
    format!("#{r:02X}{g:02X}{b:02X}")
}

/// Creates `stem.ext`, or `stem (2).ext` and so on: an existing file is never replaced.
pub fn create_new(dir: &Path, stem: &str, ext: &str) -> io::Result<(File, PathBuf)> {
    let mut n = 1;
    loop {
        let name = match n {
            1 => format!("{stem}.{ext}"),
            n => format!("{stem} ({n}).{ext}"),
        };
        let path = dir.join(name);
        match File::create_new(&path) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists && n < 1000 => n += 1,
            result => return result.map(|f| (f, path)),
        }
    }
}

fn read_list(file: &[u8]) -> Vec<PathBuf> {
    let json = parse_json(file).unwrap_or(Json::Null);
    let paths = json.list("captures").iter().filter_map(|p| match p {
        Json::String(s) => Some(PathBuf::from(s)),
        _ => None,
    });
    paths.filter(|p| p.is_absolute()).take(KEPT).collect()
}

fn write_list<'a>(paths: impl Iterator<Item = &'a Path>) -> String {
    let paths = paths.filter_map(|p| p.to_str()).map(Json::from).collect();
    crate::json::object([("captures", Json::Array(paths))]).to_string()
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::clipboard::{self, Content};
    use crate::logic::Rect;
    use crate::panel::{self, Align, BLACK, Input, Options, Panel, Text, WHITE, Waker, color};
    use crate::record::{self, Problem, Sound};
    use crate::{picture, store};
    use std::io::Write;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, Sender, TryRecvError, channel};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::SystemInformation::GetLocalTime;
    use windows::Win32::UI::HiDpi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::GetCursorPos;
    use windows::core::{BOOL, Error, GUID, Result};

    #[derive(Debug)]
    pub enum Failure {
        /// The screen could not be read or drawn on.
        Screen(Error),
        /// The file could not be written.
        File(io::Error),
        /// The same, but the picture is in the clipboard.
        OnlyCopied(io::Error),
        Clipboard(Error),
        /// The film stopped. If something of it could be saved, `Saved` came before.
        Film(Problem),
    }

    impl Failure {
        pub fn text(&self, french: bool) -> String {
            let (texts, detail) = match self {
                Failure::Screen(e) => (
                    ["Capture impossible", "Could not capture the screen"],
                    e.to_string(),
                ),
                Failure::File(e) => (
                    ["Capture non enregistrée", "Capture not saved"],
                    file_problem(e, french),
                ),
                Failure::OnlyCopied(e) => (
                    ["Copiée, pas enregistrée", "Copied, not saved"],
                    file_problem(e, french),
                ),
                Failure::Film(Problem::Video(e)) => (
                    ["Enregistrement vidéo arrêté", "Recording stopped"],
                    e.to_string(),
                ),
                Failure::Film(Problem::PcSound(e)) => (
                    ["Son du PC indisponible", "PC sound unavailable"],
                    e.to_string(),
                ),
                Failure::Film(Problem::Microphone(e)) => (
                    ["Micro indisponible", "Microphone unavailable"],
                    e.to_string(),
                ),
                Failure::Clipboard(e) => (["Copie impossible", "Could not copy"], e.to_string()),
            };
            format!("{} : {detail}", texts[usize::from(!french)])
        }
    }

    /// Pictures and Videos belong to the user: when access is denied there, it is the ransomware
    /// protection of Windows (controlled folder access) that stops the app.
    fn file_problem(e: &io::Error, french: bool) -> String {
        match (e.kind(), french) {
            (io::ErrorKind::PermissionDenied, true) => "Windows protège ce dossier".into(),
            (io::ErrorKind::PermissionDenied, false) => "Windows protects this folder".into(),
            _ => e.to_string(),
        }
    }

    impl From<Error> for Failure {
        fn from(e: Error) -> Failure {
            Failure::Screen(e)
        }
    }

    #[derive(Debug)]
    pub enum Event {
        /// Written and first in `history`. A picture is also copied.
        Saved,
        /// Copied, like `#1E90FF`.
        Color(String),
        /// The user gave up.
        Cancelled,
        Failed(Failure),
    }

    enum Order {
        Screen,
        Select(Kind),
        /// From the film thread. A film cut short is good, and comes with its problem.
        Filmed(std::result::Result<(PathBuf, Option<Problem>), Failure>),
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Kind {
        Snip,
        Color,
    }

    struct Film {
        stop: Arc<AtomicBool>,
        /// `None` until the first picture.
        since: Arc<Mutex<Option<Instant>>>,
        thread: JoinHandle<()>,
    }

    pub struct Capture {
        history: Arc<History>,
        tx: Sender<Order>,
        waker: Waker,
        thread: Option<JoinHandle<()>>,
        film: Option<Film>,
    }

    impl Capture {
        /// `notify` runs on the capture thread, and must not wait for the thread that drops this.
        /// `None`: no thread.
        pub fn start(notify: impl Fn(Event) + Send + 'static) -> Option<Capture> {
            let (tx, rx) = channel();
            let (ready, started) = channel();
            let history = Arc::new(History::default());
            let shared = history.clone();
            let thread = std::thread::spawn(move || {
                let _ = ready.send(Waker::here());
                run(&shared, &rx, notify);
            });
            let waker = started.recv().ok()?;
            Some(Capture {
                history,
                tx,
                waker,
                thread: Some(thread),
                film: None,
            })
        }

        fn send(&self, order: Order) {
            let _ = self.tx.send(order);
            self.waker.wake();
        }

        /// The whole screen the pointer is on.
        pub fn screen(&self) {
            self.send(Order::Screen);
        }

        /// Lets the user draw a rectangle. Again while it is open: cancels it.
        pub fn snip(&self) {
            self.send(Order::Select(Kind::Snip));
        }

        /// Lets the user click a pixel. Again while it is open: cancels it.
        pub fn pick_color(&self) {
            self.send(Order::Select(Kind::Color));
        }

        /// Films the screen the pointer is on, until `stop_film`. False when the previous film is
        /// not finished.
        pub fn film(&mut self, sound: Sound) -> bool {
            if self.film.as_ref().is_some_and(|f| !f.thread.is_finished()) {
                return false;
            }
            let (stop, since) = (Arc::new(AtomicBool::new(false)), Arc::new(Mutex::new(None)));
            let (stopped, started) = (stop.clone(), since.clone());
            let (tx, waker) = (self.tx.clone(), self.waker);
            let thread = std::thread::spawn(move || {
                let begin = || *started.lock().unwrap() = Some(Instant::now());
                let _ = tx.send(Order::Filmed(film(sound, &stopped, begin)));
                waker.wake();
            });
            self.film = Some(Film {
                stop,
                since,
                thread,
            });
            true
        }

        /// The film is saved a moment later: `Saved` tells when.
        pub fn stop_film(&self) {
            if let Some(f) = &self.film {
                f.stop.store(true, Relaxed);
            }
        }

        /// How long the film in progress is. `None` without one, and once it is asked to stop.
        pub fn filming(&self) -> Option<Duration> {
            let film = self.film.as_ref()?;
            let on = !film.thread.is_finished() && !film.stop.load(Relaxed);
            let since = *film.since.lock().unwrap();
            on.then(|| since.map_or(Duration::ZERO, |s| s.elapsed()))
        }

        /// Newest first, without the files that are gone.
        // shortcut: blocks if the Pictures folder is on a dead network share, use a thread then
        pub fn history(&self) -> Vec<PathBuf> {
            let items = self.history.0.lock().unwrap().clone();
            items.into_iter().filter(|i| i.exists()).collect()
        }
    }

    impl Drop for Capture {
        /// Waits for the film in progress to be saved: without its end, an MP4 does not play.
        fn drop(&mut self) {
            self.stop_film();
            if let Some(film) = self.film.take() {
                let _ = film.thread.join();
            }
            // The thread ends when it finds the channel closed.
            self.tx = channel().0;
            self.waker.wake();
            if let Some(thread) = self.thread.take() {
                let _ = thread.join();
            }
        }
    }

    #[derive(Default)]
    struct History(Mutex<Vec<PathBuf>>);

    impl History {
        fn load(&self) {
            let file = store::path("captures.json").and_then(|p| std::fs::read(p).ok());
            for path in read_list(&file.unwrap_or_default()) {
                if path.exists() {
                    self.0.lock().unwrap().push(path);
                }
            }
        }

        fn add(&self, path: PathBuf) {
            let mut items = self.0.lock().unwrap();
            items.insert(0, path);
            items.truncate(KEPT);
            let text = write_list(items.iter().map(PathBuf::as_path));
            let saved = store::path("captures.json")
                .ok_or_else(|| io::Error::other("no APPDATA"))
                .and_then(|p| store::replace_file(&p, text.as_bytes()));
            if let Err(e) = saved {
                crate::log(&format!("captures: list not saved: {e}"));
            }
        }
    }

    fn run(history: &History, rx: &Receiver<Order>, notify: impl Fn(Event)) {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        history.load();
        // Orders that came while the user was selecting.
        let mut later = Vec::new();
        loop {
            let order = match later.pop().map_or_else(|| rx.try_recv(), Ok) {
                Ok(order) => order,
                Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => match panel::wait(None) {
                    Some(_) => continue,
                    None => return,
                },
            };
            let result = match order {
                Order::Screen => screen_shot().and_then(|s| save(history, &s)),
                Order::Select(kind) => match select(kind, rx, &mut later) {
                    Ok(Some(Picked::Shot(shot))) => save(history, &shot),
                    Ok(Some(Picked::Color(c))) => {
                        copy(&Content::Text(hex(c))).map(|_| Event::Color(hex(c)))
                    }
                    Ok(None) => Ok(Event::Cancelled),
                    Err(e) => Err(e.into()),
                },
                Order::Filmed(Ok((path, problem))) => {
                    history.add(path);
                    notify(Event::Saved);
                    match problem {
                        Some(p) => Err(Failure::Film(p)),
                        None => continue,
                    }
                }
                Order::Filmed(Err(e)) => Err(e),
            };
            notify(result.unwrap_or_else(Event::Failed));
        }
    }

    fn film(
        sound: Sound,
        stop: &AtomicBool,
        begin: impl Fn(),
    ) -> std::result::Result<(PathBuf, Option<Problem>), Failure> {
        let screen = pointer_screen().ok_or_else(|| Error::new(E_FAIL, "no screen"))?;
        let dir = folder(&FOLDERID_Videos)?;
        let name = if french() {
            "Enregistrement"
        } else {
            "Recording"
        };
        // Takes the name now. Media Foundation then writes over the empty file.
        let (_, path) =
            create_new(&dir, &format!("{name} {}", now()), "mp4").map_err(Failure::File)?;
        match record::record(screen.monitor, sound, &path, stop, begin) {
            Ok(problem) => Ok((path, problem)),
            Err(e) => {
                let _ = std::fs::remove_file(&path);
                Err(Failure::Film(e))
            }
        }
    }

    fn screen_shot() -> std::result::Result<Shot, Failure> {
        let screen = pointer_screen().ok_or_else(Error::from_thread)?;
        Ok(shoot(screen.area)?)
    }

    fn save(history: &History, shot: &Shot) -> std::result::Result<Event, Failure> {
        let png = picture::screen_png(shot.w as u32, shot.h as u32, &shot.pixels)?;
        let name = if french() {
            "Capture d'écran"
        } else {
            "Screenshot"
        };
        let dir = folder(&FOLDERID_Screenshots)?;
        let written =
            create_new(&dir, &format!("{name} {}", now()), "png").and_then(|(mut file, path)| {
                match file.write_all(&png).and_then(|_| file.sync_all()) {
                    Ok(()) => Ok(path),
                    Err(e) => {
                        drop(file);
                        let _ = std::fs::remove_file(&path);
                        Err(e)
                    }
                }
            });
        // Copied even without a file, so that the capture is not lost.
        let copied = copy(&Content::Image(Arc::new(png)));
        if let Err(Failure::Clipboard(e)) = &copied {
            crate::log(&format!("capture not copied: {e}"));
        }
        let path = written.map_err(|e| {
            crate::log(&format!("capture not saved: {:?}", e.kind()));
            match copied {
                Ok(()) => Failure::OnlyCopied(e),
                Err(_) => Failure::File(e),
            }
        })?;
        history.add(path);
        Ok(Event::Saved)
    }

    fn copy(content: &Content) -> std::result::Result<(), Failure> {
        // The clipboard wants a window for owner. This one is never shown.
        let owner = Panel::new(Options::default())?;
        clipboard::write(owner.window, content).map_err(Failure::Clipboard)
    }

    pub fn french() -> bool {
        let language = unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() };
        language & 0x3ff == 0x0c
    }

    /// Date and time for a file name.
    pub fn now() -> String {
        let t = unsafe { GetLocalTime() };
        format!(
            "{:04}-{:02}-{:02} {:02}{:02}{:02}",
            t.wYear, t.wMonth, t.wDay, t.wHour, t.wMinute, t.wSecond
        )
    }

    /// Created if it does not exist.
    pub fn folder(id: &GUID) -> Result<PathBuf> {
        use std::os::windows::ffi::OsStringExt;
        unsafe {
            let name = SHGetKnownFolderPath(id, KF_FLAG_CREATE, None)?;
            let path = std::ffi::OsString::from_wide(name.as_wide());
            CoTaskMemFree(Some(name.0 as _));
            Ok(path.into())
        }
    }

    #[derive(Clone, Copy, PartialEq)]
    pub struct Screen {
        pub monitor: HMONITOR,
        /// In pixels of the desktop.
        pub area: RECT,
        scale: f32,
    }

    fn screens() -> Vec<Screen> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, r: *mut RECT, list: LPARAM) -> BOOL {
            // SAFETY: Windows calls this during `EnumDisplayMonitors`, with the pointer given there.
            let (list, area) = unsafe { (&mut *(list.0 as *mut Vec<Screen>), *r) };
            let (mut dpi, mut y) = (96, 96);
            let _ = unsafe { GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut y) };
            list.push(Screen {
                monitor: m,
                area,
                scale: dpi as f32 / 96.0,
            });
            true.into()
        }
        let mut list: Vec<Screen> = Vec::new();
        let to = LPARAM(&raw mut list as isize);
        let _ = unsafe { EnumDisplayMonitors(None, None, Some(each), to) };
        list
    }

    fn pointer() -> POINT {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        p
    }

    pub fn pointer_screen() -> Option<Screen> {
        let monitor = unsafe { MonitorFromPoint(pointer(), MONITOR_DEFAULTTONEAREST) };
        screens().into_iter().find(|s| s.monitor == monitor)
    }

    // shortcut: GDI gives the colours of an HDR screen as Windows flattens them, and black for
    // protected video. Use Windows.Graphics.Capture if HDR screenshots look wrong.
    fn shoot(r: RECT) -> Result<Shot> {
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        unsafe {
            let screen = GetDC(None);
            let dc = CreateCompatibleDC(Some(screen));
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h,
                    biPlanes: 1,
                    biBitCount: 32,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits = std::ptr::null_mut();
            let shot = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0).and_then(
                |bitmap| {
                    let old = SelectObject(dc, bitmap.into());
                    let done = BitBlt(dc, 0, 0, w, h, Some(screen), r.left, r.top, SRCCOPY);
                    let _ = GdiFlush();
                    let size = w as usize * h as usize * 4;
                    // SAFETY: a 32-bit bitmap has no padding, and lives until `DeleteObject`.
                    let shot = done.map(|_| Shot {
                        w: w as usize,
                        h: h as usize,
                        pixels: std::slice::from_raw_parts(bits as *const u8, size).to_vec(),
                    });
                    SelectObject(dc, old);
                    let _ = DeleteObject(bitmap.into());
                    shot
                },
            );
            let _ = DeleteDC(dc);
            ReleaseDC(None, screen);
            shot
        }
    }

    enum Picked {
        Shot(Shot),
        Color([u8; 3]),
    }

    /// A panel over one screen, showing that screen as it was: menus and videos stand still.
    struct Sheet {
        screen: Screen,
        shot: Shot,
        panel: Panel,
        picture: Option<ID2D1Bitmap>,
    }

    impl Sheet {
        fn new(screen: Screen) -> Result<Sheet> {
            let shot = shoot(screen.area)?;
            let mut panel = Panel::new(Options::default())?;
            let (w, h) = (shot.w as f32 / screen.scale, shot.h as f32 / screen.scale);
            panel.place(screen.area.left, screen.area.top, w, h)?;
            Ok(Sheet {
                screen,
                shot,
                panel,
                picture: None,
            })
        }

        /// From the units of the panel to a pixel of `shot`.
        fn pixel(&self, x: f32, y: f32) -> (i32, i32) {
            let s = self.screen.scale;
            ((x * s).round() as i32, (y * s).round() as i32)
        }

        // shortcut: each move draws the whole screen again, draw only what changed if it lags in 4K
        fn draw(&mut self, dim: f32, selection: Option<Area>, hint: &str) -> Result<()> {
            let s = self.screen.scale;
            let (shot, picture) = (&self.shot, &mut self.picture);
            let mut made = Ok(());
            self.panel.draw(|c| {
                let all = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: c.w,
                    h: c.h,
                };
                if picture.is_none() {
                    let size = D2D_SIZE_U {
                        width: shot.w as u32,
                        height: shot.h as u32,
                    };
                    let format = D2D1_BITMAP_PROPERTIES {
                        pixelFormat: D2D1_PIXEL_FORMAT {
                            format: DXGI_FORMAT_B8G8R8A8_UNORM,
                            alphaMode: D2D1_ALPHA_MODE_IGNORE,
                        },
                        dpiX: 96.0,
                        dpiY: 96.0,
                    };
                    let pixels = Some(shot.pixels.as_ptr().cast());
                    let pitch = size.width * 4;
                    match unsafe { c.target.CreateBitmap(size, pixels, pitch, &format) } {
                        Ok(b) => *picture = Some(b),
                        Err(e) => return made = Err(e),
                    }
                }
                if let Some(p) = picture {
                    c.picture(p, all, 1.0);
                }
                let shade = color(0, dim);
                let small = Text {
                    align: Align::Center,
                    ..Default::default()
                };
                let Some(a) = selection else {
                    c.fill(all, 0.0, shade);
                    if !hint.is_empty() {
                        let r = Rect {
                            x: (c.w - 420.0) / 2.0,
                            y: c.h * 0.12,
                            w: 420.0,
                            h: 36.0,
                        };
                        c.fill(r, 18.0, color(0, 0.8));
                        c.text(hint, r, &small);
                    }
                    return;
                };
                let r = Rect {
                    x: a.x as f32 / s,
                    y: a.y as f32 / s,
                    w: a.w as f32 / s,
                    h: a.h as f32 / s,
                };
                let (right, bottom) = (r.x + r.w, r.y + r.h);
                for (x, y, w, h) in [
                    (0.0, 0.0, c.w, r.y),
                    (0.0, bottom, c.w, c.h - bottom),
                    (0.0, r.y, r.x, r.h),
                    (right, r.y, c.w - right, r.h),
                ] {
                    c.fill(Rect { x, y, w, h }, 0.0, shade);
                }
                c.outline(r, 0.0, 1.5, WHITE);
                let label = Rect {
                    x: r.x.min(c.w - 110.0),
                    y: if bottom + 32.0 < c.h {
                        bottom + 6.0
                    } else {
                        bottom - 32.0
                    },
                    w: 110.0,
                    h: 26.0,
                };
                c.fill(label, 13.0, color(0, 0.8));
                c.text(&format!("{} × {}", a.w, a.h), label, &small);
            })?;
            made
        }
    }

    /// Escape works even though the panels never take the keyboard from the app in use.
    struct Escape;

    impl Escape {
        fn new() -> Escape {
            // When another app has the key, the right button still cancels.
            let _ = unsafe { RegisterHotKey(None, 1, MOD_NOREPEAT, VK_ESCAPE.0 as u32) };
            Escape
        }
    }

    impl Drop for Escape {
        fn drop(&mut self) {
            let _ = unsafe { UnregisterHotKey(None, 1) };
        }
    }

    /// `None` when the user gave up. Another order ends it too, and goes to `later` unless it is
    /// the same one again. The end of a film only waits there.
    // shortcut: a selection stays on one screen, and needs a mouse; add the arrow keys when asked
    fn select(kind: Kind, rx: &Receiver<Order>, later: &mut Vec<Order>) -> Result<Option<Picked>> {
        let hint = match (kind, french()) {
            (Kind::Color, true) => "Clique pour copier la couleur · Échap pour annuler",
            (Kind::Color, false) => "Click to copy the colour · Esc to cancel",
            (_, true) => "Trace un rectangle · Échap pour annuler",
            (_, false) => "Draw a rectangle · Esc to cancel",
        };
        let dim = if kind == Kind::Color { 0.0 } else { 0.35 };
        let before = screens();
        let mut sheets = Vec::new();
        // Every screen is read before the first panel covers one.
        for screen in &before {
            sheets.push(Sheet::new(*screen)?);
        }
        let _escape = Escape::new();
        for s in &mut sheets {
            s.draw(dim, None, hint)?;
        }
        let mut loupe = None;
        if kind == Kind::Color {
            let mut p = Panel::new(Options {
                click_through: true,
                ..Default::default()
            })?;
            let at = pointer();
            let inside = |s: &&Sheet| {
                let r = s.screen.area;
                (r.left..r.right).contains(&at.x) && (r.top..r.bottom).contains(&at.y)
            };
            if let Some(s) = sheets.iter().find(inside) {
                let r = s.screen.area;
                draw_loupe(&mut p, s, (at.x - r.left, at.y - r.top))?;
            }
            loupe = Some(p);
        }
        // Where the button went down. The release of the click that opened this comes without it.
        let mut from = None;
        while let Some(events) = panel::wait(None) {
            for (window, event) in events {
                let sheet = sheets.iter_mut().find(|s| s.panel.window == window);
                match (event, sheet) {
                    (Input::Hotkey(_) | Input::RightUp(..) | Input::Close, _) => return Ok(None),
                    (Input::Wake, _) => match rx.try_recv() {
                        Ok(film @ Order::Filmed(_)) => later.push(film),
                        Ok(Order::Select(k)) if k == kind => return Ok(None),
                        Ok(other) => {
                            later.push(other);
                            return Ok(None);
                        }
                        Err(TryRecvError::Disconnected) => return Ok(None),
                        Err(TryRecvError::Empty) => {}
                    },
                    // Also sent when a panel only reaches a screen of another scale.
                    (Input::Screen, _) if screens() != before => return Ok(None),
                    (Input::Down(x, y), Some(s)) => from = Some(s.pixel(x, y)),
                    (Input::Move(x, y), Some(s)) => {
                        let at = s.pixel(x, y);
                        if let Some(p) = &mut loupe {
                            draw_loupe(p, s, at)?;
                        } else if let Some(from) = from {
                            s.draw(dim, area(from, at, s.shot.w, s.shot.h), "")?;
                        }
                    }
                    (Input::Up(x, y), Some(s)) => {
                        let at = s.pixel(x, y);
                        let Some(from) = from.take() else { continue };
                        if kind == Kind::Color {
                            if let Some(c) = s.shot.color(at.0, at.1) {
                                return Ok(Some(Picked::Color(c)));
                            }
                        } else if let Some(a) = area(from, at, s.shot.w, s.shot.h) {
                            return Ok(Some(Picked::Shot(s.shot.crop(a))));
                        } else {
                            s.draw(dim, None, hint)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(None)
    }

    fn draw_loupe(panel: &mut Panel, sheet: &Sheet, at: (i32, i32)) -> Result<()> {
        const CELLS: i32 = 15;
        const CELL: f32 = 9.0;
        const SIDE: f32 = CELLS as f32 * CELL;
        const HEIGHT: f32 = SIDE + 30.0;
        let (screen, s) = (sheet.screen.area, sheet.screen.scale);
        // Beside the pointer, on the side where there is room.
        let place = |at: i32, size: f32, max: i32| {
            let (gap, size) = ((20.0 * s) as i32, (size * s) as i32);
            if at + gap + size <= max {
                at + gap
            } else {
                at - gap - size
            }
        };
        let x = screen.left + place(at.0, SIDE, screen.right - screen.left);
        let y = screen.top + place(at.1, HEIGHT, screen.bottom - screen.top);
        panel.place(x, y, SIDE, HEIGHT)?;
        panel.draw(|c| {
            let all = Rect {
                x: 0.0,
                y: 0.0,
                w: c.w,
                h: c.h,
            };
            c.fill(all, 0.0, color(0x101014, 1.0));
            let cell = |i: i32, j: i32| Rect {
                x: i as f32 * CELL,
                y: j as f32 * CELL,
                w: CELL,
                h: CELL,
            };
            let half = CELLS / 2;
            for i in 0..CELLS {
                for j in 0..CELLS {
                    if let Some([r, g, b]) = sheet.shot.color(at.0 + i - half, at.1 + j - half) {
                        let rgb = u32::from_be_bytes([0, r, g, b]);
                        c.fill(cell(i, j), 0.0, color(rgb, 1.0));
                    }
                }
            }
            // Black then white: one of them shows on any colour.
            c.outline(cell(half, half), 0.0, 3.0, BLACK);
            c.outline(cell(half, half), 0.0, 1.0, WHITE);
            if let Some(rgb) = sheet.shot.color(at.0, at.1) {
                let r = Rect {
                    x: 0.0,
                    y: SIDE,
                    w: SIDE,
                    h: 30.0,
                };
                let style = Text {
                    bold: true,
                    align: Align::Center,
                    ..Default::default()
                };
                c.text(&hex(rgb), r, &style);
            }
        })
    }

    /// `--probe-capture`: reads each screen, then opens the colour picker and the snip. Logs sizes
    /// and times only, and neither saves nor copies anything.
    pub fn probe() -> Result<()> {
        unsafe {
            CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        }
        for s in screens() {
            let start = Instant::now();
            let shot = shoot(s.area)?;
            let ms = start.elapsed().as_millis();
            let black = shot
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .all(|p| p[..3] == [0; 3]);
            crate::log(&format!(
                "screen {} x {}, scale {}, {ms} ms, all black: {black}",
                shot.w, shot.h, s.scale
            ));
        }
        let (_tx, rx) = channel();
        for kind in [Kind::Color, Kind::Snip] {
            let result = match select(kind, &rx, &mut Vec::new())? {
                None => "cancelled".into(),
                Some(Picked::Color(_)) => "colour picked".into(),
                Some(Picked::Shot(s)) => {
                    let png = picture::screen_png(s.w as u32, s.h as u32, &s.pixels)?;
                    format!("snip {} x {}, PNG of {} bytes", s.w, s.h, png.len())
                }
            };
            crate::log(&format!("capture probe: {result}"));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn shot() -> Shot {
        Shot {
            w: 6,
            h: 5,
            pixels: (0..6 * 5 * 4).collect(),
        }
    }

    #[test]
    fn an_area_is_drawn_in_any_direction_and_stays_inside() {
        let expected = Some(Area {
            x: 2,
            y: 3,
            w: 9,
            h: 5,
        });
        assert_eq!(area((2, 3), (10, 7), 100, 50), expected);
        assert_eq!(area((10, 7), (2, 3), 100, 50), expected);
        let all = Some(Area {
            x: 0,
            y: 0,
            w: 100,
            h: 50,
        });
        assert_eq!(area((-20, -1), (i32::MAX, 50), 100, 50), all);
        assert_eq!(area((5, 5), (7, 40), 100, 50), None, "a click");
        assert_eq!(area((0, 0), (9, 9), 0, 0), None);
    }

    #[test]
    fn crops_and_colours() {
        let c = shot().crop(Area {
            x: 1,
            y: 2,
            w: 2,
            h: 2,
        });
        assert_eq!((c.w, c.h), (2, 2));
        assert_eq!(
            c.pixels,
            [
                52, 53, 54, 55, 56, 57, 58, 59, 76, 77, 78, 79, 80, 81, 82, 83
            ]
        );
        assert_eq!(c.color(0, 0), Some([54, 53, 52]));
        assert_eq!(c.color(2, 0), None);
        assert_eq!(c.color(0, -1), None);
        assert_eq!(hex([0, 171, 255]), "#00ABFF");
        let all = shot().crop(Area {
            x: 0,
            y: 0,
            w: 6,
            h: 5,
        });
        assert_eq!(all, shot());
    }

    #[test]
    fn a_file_is_never_replaced() {
        let dir = std::env::temp_dir().join(format!("orbit-capture-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.png", "a (2).png", "a (3).png"] {
            assert_eq!(create_new(&dir, "a", "png").unwrap().1, dir.join(name));
        }
        assert!(create_new(&dir.join("missing"), "a", "png").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn the_list_reads_back_and_ignores_the_rest() {
        let root = if cfg!(windows) { r"C:\" } else { "/" };
        let paths: Vec<PathBuf> = (0..KEPT + 3)
            .map(|i| Path::new(root).join(format!("é {i}.png")))
            .collect();
        let text = write_list(paths.iter().map(PathBuf::as_path));
        assert_eq!(read_list(text.as_bytes()), paths[..KEPT]);
        assert!(read_list(br#"{"captures":[1,"a.png",null]}"#).is_empty());
        assert!(read_list(b"nonsense").is_empty());
    }
}
