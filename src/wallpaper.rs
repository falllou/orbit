//! Silent video or drawing that moves behind the desktop icons, one per screen, off by default.
//!
//! It is a window of this app inside the desktop of Windows. The wallpaper chosen in Windows is
//! never changed: it is back as soon as that window is gone, crash included.
//!
//! All screens share one graphics device, and those with the same video share its decoder. The
//! thread sleeps until the next picture is due.

use crate::json::{Json, object, parse_json};
use crate::look::{Rgb, parse_rgb, rgb};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// For the file picker. Whether one plays depends on the codecs of Windows.
pub const TYPES: [&str; 7] = ["mp4", "mov", "mkv", "webm", "wmv", "avi", "m4v"];

const FILE: &str = "wallpaper.json";
/// Out of sight for this long, a wallpaper gives its memory back.
const KEEP: Duration = Duration::from_secs(60);
/// Between two pictures of a drawing.
const PACE: Duration = Duration::from_micros(33_333);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Fit {
    /// Covers the screen, and may lose its edges.
    #[default]
    Fill,
    /// Whole, with black bars.
    Whole,
}

/// What `wallpaper.hlsl` draws.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Scene {
    Rain,
    Waves,
    Particles,
}

impl Scene {
    /// The shader knows them by their place.
    pub const ALL: [Scene; 3] = [Scene::Rain, Scene::Waves, Scene::Particles];

    /// For the files and the settings window.
    pub fn word(self) -> &'static str {
        match self {
            Scene::Rain => "rain",
            Scene::Waves => "waves",
            Scene::Particles => "particles",
        }
    }

    pub fn from_word(word: &str) -> Option<Scene> {
        Scene::ALL.into_iter().find(|s| s.word() == word)
    }

    pub fn name(self, french: bool) -> &'static str {
        match (self, french) {
            (Scene::Rain, true) => "Pluie",
            (Scene::Rain, false) => "Rain",
            (Scene::Waves, true) => "Vagues",
            (Scene::Waves, false) => "Waves",
            (Scene::Particles, true) => "Particules",
            (Scene::Particles, false) => "Particles",
        }
    }

    fn colour(self) -> Rgb {
        match self {
            Scene::Rain => rgb(0x598cf2),
            Scene::Waves => rgb(0x1a99cc),
            Scene::Particles => rgb(0x9966ff),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Screen {
    /// `Display::id`.
    pub id: String,
    /// Shown instead of the video, which is kept for later.
    pub scene: Option<Scene>,
    /// Empty when none was ever chosen.
    pub video: PathBuf,
    pub fit: Fit,
    /// These three go from 0 to 2, 1 being the picture as it is.
    pub brightness: f32,
    pub saturation: f32,
    /// Of the drawing.
    pub speed: f32,
    /// Of the drawing, such as `#3b82f6`. Empty for its own.
    pub colour: String,
}

impl Screen {
    fn new(id: &str) -> Screen {
        Screen {
            id: id.into(),
            scene: None,
            video: PathBuf::new(),
            fit: Fit::Fill,
            brightness: 1.0,
            saturation: 1.0,
            speed: 1.0,
            colour: String::new(),
        }
    }

    /// The video to play, if it is one that shows.
    fn plays(&self) -> Option<&Path> {
        self.scene.is_none().then_some(&self.video)
    }

    /// No need to change the colours of the video.
    fn neutral(&self) -> bool {
        self.brightness == 1.0 && self.saturation == 1.0
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Settings {
    pub on: bool,
    pub plays_on_battery: bool,
    pub screens: Vec<Screen>,
}

impl Settings {
    pub fn load() -> Settings {
        use std::io::Read;
        let mut bytes = Vec::new();
        let read = crate::store::path(FILE)
            .and_then(|p| std::fs::File::open(p).ok())
            .map(|f| f.take(1 << 16).read_to_end(&mut bytes));
        match read {
            Some(Ok(_)) => Settings::parse(&bytes),
            _ => Settings::default(),
        }
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = crate::store::path(FILE).ok_or(std::io::ErrorKind::NotFound)?;
        crate::store::replace_file(&path, self.to_json().to_string().as_bytes())
    }

    fn parse(bytes: &[u8]) -> Settings {
        let Some(json) = parse_json(bytes) else {
            return Settings::default();
        };
        let amount = |s: &Json, key| s.number(key).map_or(1.0, |n| n.clamp(0.0, 2.0) as f32);
        Settings {
            on: json.bool("on") == Some(true),
            plays_on_battery: json.bool("battery") == Some(true),
            screens: json
                .list("screens")
                .iter()
                .filter_map(|s| {
                    let scene = s.str("scene").and_then(Scene::from_word);
                    let video = s.str("video").unwrap_or_default();
                    if scene.is_none() && video.is_empty() {
                        return None;
                    }
                    let colour = s.str("colour").filter(|c| parse_rgb(c).is_some());
                    Some(Screen {
                        id: s.str("id")?.into(),
                        scene,
                        video: video.into(),
                        fit: match s.str("fit") {
                            Some("whole") => Fit::Whole,
                            _ => Fit::Fill,
                        },
                        brightness: amount(s, "brightness"),
                        saturation: amount(s, "saturation"),
                        speed: amount(s, "speed"),
                        colour: colour.unwrap_or_default().into(),
                    })
                })
                .collect(),
        }
    }

    fn to_json(&self) -> Json {
        let screens = self.screens.iter().map(|s| {
            object([
                ("id", s.id.as_str().into()),
                ("scene", s.scene.map_or("", Scene::word).into()),
                ("video", (&*s.video.to_string_lossy()).into()),
                (
                    "fit",
                    match s.fit {
                        Fit::Fill => "fill",
                        Fit::Whole => "whole",
                    }
                    .into(),
                ),
                ("brightness", Json::Number(s.brightness as f64)),
                ("saturation", Json::Number(s.saturation as f64)),
                ("speed", Json::Number(s.speed as f64)),
                ("colour", s.colour.as_str().into()),
            ])
        });
        object([
            ("on", Json::Bool(self.on)),
            ("battery", Json::Bool(self.plays_on_battery)),
            ("screens", Json::Array(screens.collect())),
        ])
    }
}

/// Why a screen shows no wallpaper of ours.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    /// The file is gone or closed to this app.
    File,
    /// Windows has no codec for it.
    Codec,
    /// Windows was installed without its media features.
    Media,
    /// The graphics card or the desktop refused the window.
    Desktop,
}

impl Problem {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Problem::File, true) => "Vidéo introuvable ou illisible",
            (Problem::File, false) => "Video missing or unreadable",
            (Problem::Codec, true) => "Windows ne sait pas lire cette vidéo",
            (Problem::Codec, false) => "Windows cannot play this video",
            (Problem::Media, true) => "Les fonctions multimédias de Windows sont absentes",
            (Problem::Media, false) => "The media features of Windows are missing",
            (Problem::Desktop, true) => "Impossible d'afficher ce fond sur le bureau",
            (Problem::Desktop, false) => "This wallpaper cannot be shown on the desktop",
        }
    }
}

pub struct Texts {
    pub title: &'static str,
    pub whole: &'static str,
    pub brightness: &'static str,
    pub saturation: &'static str,
    pub battery: &'static str,
    /// Followed by the number of the screen.
    pub screen: &'static str,
}

pub fn texts(french: bool) -> Texts {
    if french {
        Texts {
            title: "Fond d'écran animé",
            whole: "Vidéo entière",
            brightness: "Luminosité",
            saturation: "Saturation",
            battery: "Lire aussi sur batterie",
            screen: "Écran",
        }
    } else {
        Texts {
            title: "Live wallpaper",
            whole: "Whole video",
            brightness: "Brightness",
            saturation: "Saturation",
            battery: "Also play on battery",
            screen: "Screen",
        }
    }
}

pub fn is_video(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| TYPES.iter().any(|t| e.eq_ignore_ascii_case(t)))
}

/// Left, top, right, bottom in pixels.
pub type Area = [i32; 4];

/// The part of the video to show, from 0 to 1, and where on a screen of this size.
fn placement(video: (u32, u32), screen: (i32, i32), fit: Fit) -> ([f32; 4], Area) {
    let (sw, sh) = (screen.0.max(1), screen.1.max(1));
    let all = ([0.0, 0.0, 1.0, 1.0], [0, 0, sw, sh]);
    if video.0 == 0 || video.1 == 0 {
        return all;
    }
    // How much wider than the screen the video is.
    let wider = (video.0 as f64 / video.1 as f64) / (sw as f64 / sh as f64);
    match fit {
        Fit::Fill => {
            let (w, h) = (1.0f64.min(1.0 / wider) as f32, 1.0f64.min(wider) as f32);
            let (x, y) = ((1.0 - w) / 2.0, (1.0 - h) / 2.0);
            ([x, y, x + w, y + h], all.1)
        }
        Fit::Whole => {
            let w = ((sw as f64 * wider.min(1.0)).round() as i32).max(1);
            let h = ((sh as f64 / wider.max(1.0)).round() as i32).max(1);
            let (x, y) = ((sw - w) / 2, (sh - h) / 2);
            (all.0, [x, y, x + w, y + h])
        }
    }
}

/// For the colour matrix of Direct2D: rows are what goes in, columns what comes out, and the last
/// row is added. The picture always comes out opaque.
fn colours(brightness: f32, saturation: f32) -> [[f32; 4]; 5] {
    const LIGHT: [f32; 3] = [0.2126, 0.7152, 0.0722];
    let row = |i: usize| {
        let from = brightness * LIGHT[i] * (1.0 - saturation);
        let mut row = [from, from, from, 0.0];
        row[i] += brightness * saturation;
        row
    };
    [row(0), row(1), row(2), [0.0; 4], [0.0, 0.0, 0.0, 1.0]]
}

/// Do these windows hide the desktop of this screen? A sliver left between two of them does not
/// count.
fn covered(desktop: Area, windows: &[Area]) -> bool {
    let size = |[l, t, r, b]: Area| (r - l) as i64 * (b - t) as i64;
    let mut left = vec![desktop];
    for &[l, t, r, b] in windows {
        left = left
            .into_iter()
            .flat_map(|a| {
                let (il, it) = (a[0].max(l), a[1].max(t));
                let (ir, ib) = (a[2].min(r), a[3].min(b));
                if il >= ir || it >= ib {
                    return vec![a];
                }
                [
                    [a[0], a[1], a[2], it],
                    [a[0], ib, a[2], a[3]],
                    [a[0], it, il, ib],
                    [ir, it, a[2], ib],
                ]
                .into_iter()
                .filter(|a| a[0] < a[2] && a[1] < a[3])
                .collect()
            })
            .collect();
    }
    left.into_iter().map(size).sum::<i64>() * 100 <= size(desktop)
}

/// The time between two pictures of a video, from those between the pictures that were shown. The
/// shortest is the right one: a picture that was missed makes the time look twice as long.
fn shorter(known: Option<Duration>, from: i64, to: i64) -> Option<Duration> {
    // In tenths of microseconds. A video that starts again goes back.
    let gap = u64::try_from(to - from).ok().filter(|g| *g > 0);
    let gap = gap.map(|g| Duration::from_nanos(g.saturating_mul(100)));
    known.into_iter().chain(gap).min()
}

/// How long to sleep after a picture: a little less than until the next, to be there for the
/// refresh of the screen that shows it.
fn rest(gap: Duration) -> Duration {
    gap.saturating_sub(Duration::from_millis(4))
}

/// Goes part of the way from `now` to `to`, the same after one long step as after many short ones.
fn ease(now: f32, to: f32, step: f32, speed: f32) -> f32 {
    to + (now - to) * (-step * speed).exp()
}

/// What Windows last said.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct World {
    locked: bool,
    dark: bool,
    battery: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Wanted {
    Play,
    /// In sight, but not moving.
    Still,
    /// Out of sight: also stopped, and freed after a while.
    Hidden,
}

fn wanted(world: World, covered: bool, plays_on_battery: bool) -> Wanted {
    if world.locked || world.dark || covered {
        Wanted::Hidden
    } else if world.battery && !plays_on_battery {
        Wanted::Still
    } else {
        Wanted::Play
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::ambience::Ambience;
    use crate::panel::{self, Waker};
    use crate::sound::Sound;
    use std::cell::{Cell, OnceCell};
    use std::rc::{Rc, Weak};
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, Once};
    use std::thread::JoinHandle;
    use std::time::Instant;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Direct3D::*;
    use windows::Win32::Graphics::Direct3D11::*;
    use windows::Win32::Graphics::Dwm::*;
    use windows::Win32::Graphics::Dxgi::Common::*;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Media::MediaFoundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::*;
    use windows::Win32::System::Power::*;
    use windows::Win32::System::RemoteDesktop::*;
    use windows::Win32::System::SystemServices::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BOOL, BSTR, HRESULT, HSTRING, Interface, PCSTR, PCWSTR, Result, s, w};
    use windows_core::implement;

    // Windows only allows `WS_EX_LAYERED` on a child window to programs that say they know
    // Windows 8 or later, and the desktop of Windows 11 24H2 asks for such a child:
    // `assets/logo/orbit.manifest` says so.

    /// One screen, to offer in the settings.
    #[derive(Clone, Debug, PartialEq)]
    pub struct Display {
        /// The same after a restart, or on another plug.
        pub id: String,
        /// As in the settings of Windows, from 1.
        pub number: u32,
        pub area: Area,
        /// Without the taskbar.
        work: Area,
    }

    pub fn displays() -> Vec<Display> {
        extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            // SAFETY: `data` is the list below, alive during the call.
            let list = unsafe { &mut *(data.0 as *mut Vec<Display>) };
            let mut info = MONITORINFOEXW::default();
            info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
            let mut device = DISPLAY_DEVICEW {
                cb: size_of::<DISPLAY_DEVICEW>() as u32,
                ..Default::default()
            };
            unsafe {
                if GetMonitorInfoW(m, (&raw mut info).cast()).as_bool() {
                    let name = PCWSTR(info.szDevice.as_ptr());
                    let flags = EDD_GET_DEVICE_INTERFACE_NAME;
                    let known = EnumDisplayDevicesW(name, 0, &mut device, flags).as_bool();
                    let name = text(&info.szDevice);
                    let digits = name.trim_start_matches(|c: char| !c.is_ascii_digit());
                    list.push(Display {
                        number: digits.parse().unwrap_or(list.len() as u32 + 1),
                        id: if known { text(&device.DeviceID) } else { name },
                        area: area(info.monitorInfo.rcMonitor),
                        work: area(info.monitorInfo.rcWork),
                    });
                }
            }
            true.into()
        }
        let mut list: Vec<Display> = vec![];
        let _ =
            unsafe { EnumDisplayMonitors(None, None, Some(each), LPARAM(&raw mut list as isize)) };
        list
    }

    impl Settings {
        /// The drawing of an ambience on every screen, with the light and the speed chosen here.
        pub fn scenery(&self, ambience: &Ambience) -> Settings {
            let mut all = self.clone();
            all.edit(None, |s| {
                (s.scene, s.colour) = (Some(ambience.scene), ambience.colour.into());
            });
            all
        }

        /// Changes one screen, or all those plugged in, and turns the wallpaper on.
        pub fn edit(&mut self, screen: Option<&str>, change: impl Fn(&mut Screen)) {
            for d in displays() {
                if screen.is_some_and(|s| s != d.id) {
                    continue;
                }
                let i = self.screens.iter().position(|s| s.id == d.id);
                let i = i.unwrap_or_else(|| {
                    self.screens.push(Screen::new(&d.id));
                    self.screens.len() - 1
                });
                change(&mut self.screens[i]);
            }
            self.on = true;
        }
    }

    fn text(units: &[u16]) -> String {
        let end = units.iter().position(|u| *u == 0).unwrap_or(units.len());
        String::from_utf16_lossy(&units[..end])
    }

    fn area(r: RECT) -> Area {
        [r.left, r.top, r.right, r.bottom]
    }

    fn class_of(window: HWND) -> String {
        let mut class = [0; 32];
        let n = unsafe { GetClassNameW(window, &mut class) } as usize;
        String::from_utf16_lossy(&class[..n])
    }

    #[derive(Clone, Debug, PartialEq)]
    pub struct Status {
        pub id: String,
        pub playing: bool,
        pub problem: Option<Problem>,
    }

    enum Order {
        Set(Settings),
        Stop,
    }

    pub struct Wallpaper {
        orders: Sender<Order>,
        waker: Option<Waker>,
        status: Arc<Mutex<Vec<Status>>>,
        thread: Option<JoinHandle<()>>,
    }

    impl Wallpaper {
        /// `notify` is called from the thread of the module when `status` changes.
        pub fn start(settings: Settings, notify: impl Fn() + Send + 'static) -> Wallpaper {
            let (orders, inbox) = channel();
            let (ready, waker) = channel();
            let status = Arc::new(Mutex::new(vec![]));
            let shared = status.clone();
            let thread = std::thread::spawn(move || {
                let waker = Waker::here();
                let _ = ready.send(waker);
                if let Err(e) = run(settings, inbox, waker, &shared, &notify) {
                    crate::log(&format!("wallpaper: {e}"));
                }
            });
            Wallpaper {
                orders,
                waker: waker.recv().ok(),
                status,
                thread: Some(thread),
            }
        }

        pub fn set(&self, settings: Settings) {
            self.order(Order::Set(settings));
        }

        /// One for each screen that has a wallpaper.
        pub fn status(&self) -> Vec<Status> {
            self.status.lock().map(|s| s.clone()).unwrap_or_default()
        }

        fn order(&self, order: Order) {
            let _ = self.orders.send(order);
            if let Some(w) = self.waker {
                w.wake();
            }
        }
    }

    impl Drop for Wallpaper {
        fn drop(&mut self) {
            self.order(Order::Stop);
            if let Some(t) = self.thread.take() {
                let _ = t.join();
            }
        }
    }

    /// Media Foundation, looked up when needed: a Windows "N" does not have it, and the whole app
    /// would not start there if it were linked.
    struct Media {
        shutdown: unsafe extern "system" fn() -> HRESULT,
        attributes: unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT,
        manager: unsafe extern "system" fn(*mut u32, *mut Option<IMFDXGIDeviceManager>) -> HRESULT,
        file: unsafe extern "system" fn(
            MF_FILE_ACCESSMODE,
            MF_FILE_OPENMODE,
            MF_FILE_FLAGS,
            PCWSTR,
            *mut Option<IMFByteStream>,
        ) -> HRESULT,
    }

    impl Media {
        fn start() -> Option<Media> {
            unsafe {
                let lib =
                    LoadLibraryExW(w!("mfplat.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32).ok()?;
                let find = |name: PCSTR| GetProcAddress(lib, name);
                // SAFETY: these are the documented signatures.
                let startup: unsafe extern "system" fn(u32, u32) -> HRESULT =
                    std::mem::transmute(find(s!("MFStartup"))?);
                let media = Media {
                    shutdown: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn() -> HRESULT,
                    >(find(s!("MFShutdown"))?),
                    attributes: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*mut Option<IMFAttributes>, u32) -> HRESULT,
                    >(find(s!("MFCreateAttributes"))?),
                    manager: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(
                            *mut u32,
                            *mut Option<IMFDXGIDeviceManager>,
                        ) -> HRESULT,
                    >(find(s!("MFCreateDXGIDeviceManager"))?),
                    file: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(
                            MF_FILE_ACCESSMODE,
                            MF_FILE_OPENMODE,
                            MF_FILE_FLAGS,
                            PCWSTR,
                            *mut Option<IMFByteStream>,
                        ) -> HRESULT,
                    >(find(s!("MFCreateFile"))?),
                };
                startup(MF_VERSION, MFSTARTUP_FULL).is_ok().then_some(media)
            }
        }
    }

    impl Drop for Media {
        fn drop(&mut self) {
            let _ = unsafe { (self.shutdown)() };
        }
    }

    /// Written by the threads of the player.
    #[derive(Default)]
    struct Signals {
        /// MF_MEDIA_ENGINE_ERR, 0 for none.
        error: AtomicU32,
        opened: AtomicBool,
    }

    #[implement(IMFMediaEngineNotify)]
    struct Listener(Arc<Signals>, Waker);

    impl IMFMediaEngineNotify_Impl for Listener_Impl {
        fn EventNotify(&self, event: u32, param: usize, _: u32) -> Result<()> {
            match MF_MEDIA_ENGINE_EVENT(event as i32) {
                MF_MEDIA_ENGINE_EVENT_ERROR => self.0.error.store((param as u32).max(1), Relaxed),
                MF_MEDIA_ENGINE_EVENT_LOADEDMETADATA => self.0.opened.store(true, Relaxed),
                _ => return Ok(()),
            }
            self.1.wake();
            Ok(())
        }
    }

    /// Where a window goes to be under the icons and over the wallpaper.
    struct Desktop {
        parent: HWND,
        /// The icons, when they share the parent: the window goes right under them.
        icons: Option<HWND>,
    }

    fn progman() -> Option<HWND> {
        unsafe { FindWindowW(w!("Progman"), None) }.ok()
    }

    impl Desktop {
        fn find() -> Option<Desktop> {
            extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
                let icons = w!("SHELLDLL_DefView");
                unsafe {
                    if FindWindowExW(Some(window), None, icons, None).is_ok() {
                        // The window that paints the wallpaper is the next one in the order.
                        if let Ok(w) = FindWindowExW(None, Some(window), w!("WorkerW"), None) {
                            *(data.0 as *mut HWND) = w;
                        }
                    }
                }
                true.into()
            }
            let progman = progman()?;
            unsafe {
                // Known by all wallpaper apps, documented nowhere: puts the icons in a layer of
                // their own, apart from the wallpaper.
                let (wide, one) = (WPARAM(0xD), LPARAM(1));
                SendMessageTimeoutW(progman, 0x052C, wide, one, SMTO_ABORTIFHUNG, 1000, None);
                let style = GetWindowLongW(progman, GWL_EXSTYLE) as u32;
                // Since Windows 11 24H2, all is inside Progman: the icons are a layered child, and
                // the wallpaper another one below.
                if style & WS_EX_NOREDIRECTIONBITMAP.0 != 0 {
                    let icons =
                        FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None).ok()?;
                    return Some(Desktop {
                        parent: progman,
                        icons: Some(icons),
                    });
                }
                let mut worker = HWND::default();
                let _ = EnumWindows(Some(each), LPARAM(&raw mut worker as isize));
                (!worker.is_invalid()).then_some(Desktop {
                    parent: worker,
                    icons: None,
                })
            }
        }
    }

    /// What the screens share. Gone with the last of them.
    struct Gpu {
        device: ID3D11Device,
        ctx: ID3D11DeviceContext,
        dxgi: IDXGIDevice,
        shader: OnceCell<Shader>,
    }

    struct Shader {
        vs: ID3D11VertexShader,
        ps: ID3D11PixelShader,
        params: ID3D11Buffer,
    }

    impl Gpu {
        fn new() -> Result<Gpu> {
            let open = |more| unsafe {
                let (mut device, mut ctx) = (None, None);
                D3D11CreateDevice(
                    None,
                    D3D_DRIVER_TYPE_HARDWARE,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT | more,
                    None,
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    Some(&mut ctx),
                )?;
                device.zip(ctx).ok_or(E_FAIL.into())
            };
            // Drawings do without the video part of the card.
            let (device, ctx): (ID3D11Device, _) = open(D3D11_CREATE_DEVICE_VIDEO_SUPPORT)
                .or_else(|_: windows::core::Error| open(D3D11_CREATE_DEVICE_FLAG(0)))?;
            // The player decodes with it on its own threads.
            unsafe {
                let _ = device
                    .cast::<ID3D11Multithread>()?
                    .SetMultithreadProtected(true);
            }
            let dxgi = device.cast()?;
            Ok(Gpu {
                device,
                ctx,
                dxgi,
                shader: OnceCell::new(),
            })
        }

        fn lost(&self) -> bool {
            unsafe { self.device.GetDeviceRemovedReason() }.is_err()
        }

        fn shader(&self) -> Result<&Shader> {
            if self.shader.get().is_none() {
                const SOURCE: &str = include_str!("wallpaper.hlsl");
                let vs = crate::render::compile(SOURCE, s!("vs"), s!("vs_4_0"))?;
                let ps = crate::render::compile(SOURCE, s!("ps"), s!("ps_4_0"))?;
                let (mut v, mut p, mut params) = (None, None, None);
                unsafe {
                    self.device.CreateVertexShader(&vs, None, Some(&mut v))?;
                    self.device.CreatePixelShader(&ps, None, Some(&mut p))?;
                    self.device.CreateBuffer(
                        &D3D11_BUFFER_DESC {
                            ByteWidth: size_of::<Params>() as u32,
                            Usage: D3D11_USAGE_DEFAULT,
                            BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
                            ..Default::default()
                        },
                        None,
                        Some(&mut params),
                    )?;
                }
                let _ = self.shader.set(Shader {
                    vs: v.ok_or(E_FAIL)?,
                    ps: p.ok_or(E_FAIL)?,
                    params: params.ok_or(E_FAIL)?,
                });
            }
            self.shader.get().ok_or(E_FAIL.into())
        }
    }

    /// As at the top of `wallpaper.hlsl`.
    #[repr(C)]
    struct Params {
        size: [f32; 2],
        time: f32,
        sound: f32,
        colour: Rgb,
        saturation: f32,
        mouse: [f32; 2],
        brightness: f32,
        scene: f32,
    }

    /// A file that plays, for all the screens that show it.
    struct Video {
        path: PathBuf,
        engine: IMFMediaEngine,
        signals: Arc<Signals>,
        playing: Cell<bool>,
        /// The time in the video of its last picture, and between two of them once known.
        last: Cell<i64>,
        gap: Cell<Option<Duration>>,
        due: Cell<Instant>,
        /// This turn brought a picture.
        new: Cell<bool>,
    }

    impl Video {
        fn open(
            media: &Media,
            gpu: &Gpu,
            path: &Path,
            waker: Waker,
        ) -> std::result::Result<Video, Problem> {
            // shortcut: a slow disk holds the desktop when another screen already has its
            // wallpaper, open files on another thread if a network folder makes the icons freeze
            let mut file = None;
            unsafe {
                (media.file)(
                    MF_ACCESSMODE_READ,
                    MF_OPENMODE_FAIL_IF_NOT_EXIST,
                    MF_FILEFLAGS_NONE,
                    PCWSTR(HSTRING::from(path).as_ptr()),
                    &mut file,
                )
            }
            .ok()
            .map_err(|_| Problem::File)?;
            let file = file.ok_or(Problem::File)?;
            Video::start(media, gpu, path, &file, waker).map_err(|e| {
                crate::log(&format!("wallpaper: {e}"));
                Problem::Desktop
            })
        }

        fn start(
            media: &Media,
            gpu: &Gpu,
            path: &Path,
            file: &IMFByteStream,
            waker: Waker,
        ) -> Result<Video> {
            unsafe {
                let mut attributes = None;
                (media.attributes)(&mut attributes, 3).ok()?;
                let attributes = attributes.ok_or(E_FAIL)?;
                let (mut token, mut manager) = (0, None);
                (media.manager)(&mut token, &mut manager).ok()?;
                let manager = manager.ok_or(E_FAIL)?;
                manager.ResetDevice(&gpu.device, token)?;
                let signals = Arc::new(Signals::default());
                let listener: IMFMediaEngineNotify = Listener(signals.clone(), waker).into();
                attributes.SetUnknown(&MF_MEDIA_ENGINE_CALLBACK, &listener)?;
                attributes.SetUnknown(&MF_MEDIA_ENGINE_DXGI_MANAGER, &manager)?;
                attributes.SetUINT32(
                    &MF_MEDIA_ENGINE_VIDEO_OUTPUT_FORMAT,
                    DXGI_FORMAT_B8G8R8A8_UNORM.0 as u32,
                )?;
                let factory: IMFMediaEngineClassFactory =
                    CoCreateInstance(&CLSID_MFMediaEngineClassFactory, None, CLSCTX_INPROC_SERVER)?;
                let mute = MF_MEDIA_ENGINE_FORCEMUTE.0 as u32;
                // From here on, dropping it closes the engine.
                let video = Video {
                    path: path.into(),
                    engine: factory.CreateInstance(mute, &attributes)?,
                    signals,
                    playing: Cell::new(false),
                    last: Cell::new(0),
                    gap: Cell::new(None),
                    due: Cell::new(Instant::now()),
                    new: Cell::new(false),
                };
                video.engine.SetLoop(true)?;
                let name = BSTR::from(&*path.to_string_lossy());
                let extended: IMFMediaEngineEx = video.engine.cast()?;
                extended.SetSourceFromByteStream(file, &name)?;
                Ok(video)
            }
        }

        fn play(&self, play: bool) -> Result<()> {
            if play != self.playing.get() {
                unsafe {
                    if play {
                        self.engine.Play()?;
                    } else {
                        self.engine.Pause()?;
                    }
                }
                self.playing.set(play);
                self.due.set(Instant::now());
            }
            Ok(())
        }

        /// Looks for a new picture, once it is time.
        fn tick(&self) {
            self.new.set(false);
            if !self.playing.get() || self.due.get() > Instant::now() {
                return;
            }
            let mut time = 0;
            // The wrapper hides the difference between "new" (S_OK) and "same" (S_FALSE).
            let new = unsafe {
                (Interface::vtable(&self.engine).OnVideoStreamTick)(
                    Interface::as_raw(&self.engine),
                    &mut time,
                )
            };
            if new == S_OK {
                self.new.set(true);
                self.gap
                    .set(shorter(self.gap.get(), self.last.replace(time), time));
                self.due
                    .set(Instant::now() + self.gap.get().map_or(Duration::ZERO, rest));
            }
        }
    }

    impl Drop for Video {
        fn drop(&mut self) {
            let _ = unsafe { self.engine.Shutdown() };
        }
    }

    /// Changes the colours of a video.
    struct Filter {
        ctx: ID2D1DeviceContext,
        /// The video as it comes.
        frame: ID3D11Texture2D,
        effect: ID2D1Effect,
    }

    impl Filter {
        fn new(gpu: &Gpu, size: (i32, i32), swap: &IDXGISwapChain1) -> Result<Filter> {
            unsafe {
                let mut frame = None;
                gpu.device.CreateTexture2D(
                    &D3D11_TEXTURE2D_DESC {
                        Width: size.0 as u32,
                        Height: size.1 as u32,
                        MipLevels: 1,
                        ArraySize: 1,
                        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        SampleDesc: DXGI_SAMPLE_DESC {
                            Count: 1,
                            Quality: 0,
                        },
                        Usage: D3D11_USAGE_DEFAULT,
                        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
                        ..Default::default()
                    },
                    None,
                    Some(&mut frame),
                )?;
                let frame = frame.ok_or(E_FAIL)?;
                let ctx = D2D1CreateDevice(&gpu.dxgi, None)?
                    .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?;
                let picture = ctx.CreateBitmapFromDxgiSurface(
                    &frame.cast::<IDXGISurface>()?,
                    Some(&opaque(D2D1_BITMAP_OPTIONS_NONE)),
                )?;
                let effect = ctx.CreateEffect(&CLSID_D2D1ColorMatrix)?;
                effect.SetInput(0, &picture, true);
                let back = ctx.CreateBitmapFromDxgiSurface(
                    &swap.GetBuffer::<IDXGISurface>(0)?,
                    Some(&opaque(
                        D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    )),
                )?;
                ctx.SetTarget(&back);
                Ok(Filter { ctx, frame, effect })
            }
        }

        fn set(&self, screen: &Screen) -> Result<()> {
            let m = colours(screen.brightness, screen.saturation);
            let bytes: Vec<u8> = m.iter().flatten().flat_map(|v| v.to_ne_bytes()).collect();
            unsafe {
                self.effect.SetValue(
                    D2D1_COLORMATRIX_PROP_COLOR_MATRIX.0 as u32,
                    D2D1_PROPERTY_TYPE_MATRIX_5X4,
                    &bytes,
                )
            }
        }

        fn draw(&self) -> Result<()> {
            unsafe {
                self.ctx.BeginDraw();
                self.ctx.DrawImage(
                    &self.effect.GetOutput()?,
                    None,
                    None,
                    D2D1_INTERPOLATION_MODE_NEAREST_NEIGHBOR,
                    D2D1_COMPOSITE_MODE_SOURCE_COPY,
                );
                self.ctx.EndDraw(None, None)
            }
        }
    }

    /// The window of one screen.
    struct Player {
        window: HWND,
        desktop: Desktop,
        gpu: Rc<Gpu>,
        /// None for a drawing.
        video: Option<Rc<Video>>,
        /// None while the colours are those of the video.
        filter: Option<Filter>,
        swap: IDXGISwapChain1,
        back: ID3D11Texture2D,
        target: ID3D11RenderTargetView,
        size: (i32, i32),
        drawn: bool,
        /// For a drawing: when the next picture is due, and what moves in it.
        due: Instant,
        last: Instant,
        mouse: [f32; 2],
        sound: f32,
    }

    fn opaque(bitmap: D2D1_BITMAP_OPTIONS) -> D2D1_BITMAP_PROPERTIES1 {
        D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_IGNORE,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: bitmap,
            ..Default::default()
        }
    }

    impl Player {
        fn open(
            gpu: Rc<Gpu>,
            video: Option<Rc<Video>>,
            screen: &Screen,
            place: Area,
        ) -> Result<Player> {
            let size = (place[2] - place[0], place[3] - place[1]);
            unsafe {
                let desktop = Desktop::find().ok_or(E_FAIL)?;
                let mut corner = [POINT {
                    x: place[0],
                    y: place[1],
                }];
                MapWindowPoints(None, Some(desktop.parent), &mut corner);
                let mut ex = WS_EX_NOACTIVATE;
                if desktop.icons.is_some() {
                    ex |= WS_EX_LAYERED;
                }
                let window = CreateWindowExW(
                    ex,
                    class(),
                    None,
                    WS_CHILD | WS_DISABLED | WS_CLIPSIBLINGS,
                    corner[0].x,
                    corner[0].y,
                    size.0,
                    size.1,
                    Some(desktop.parent),
                    None,
                    Some(GetModuleHandleW(None)?.into()),
                    None,
                )?;
                // From here on, dropping the parts closes them.
                let parts = || -> Result<_> {
                    if desktop.icons.is_some() {
                        SetLayeredWindowAttributes(window, COLORREF(0), 255, LWA_ALPHA)?;
                    }
                    let swap = gpu
                        .dxgi
                        .GetAdapter()?
                        .GetParent::<IDXGIFactory2>()?
                        .CreateSwapChainForHwnd(
                            &gpu.device,
                            window,
                            &DXGI_SWAP_CHAIN_DESC1 {
                                Width: size.0 as u32,
                                Height: size.1 as u32,
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                SampleDesc: DXGI_SAMPLE_DESC {
                                    Count: 1,
                                    Quality: 0,
                                },
                                BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
                                BufferCount: 2,
                                SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
                                AlphaMode: DXGI_ALPHA_MODE_IGNORE,
                                ..Default::default()
                            },
                            None,
                            None,
                        )?;
                    // Always the one to draw next.
                    let back: ID3D11Texture2D = swap.GetBuffer(0)?;
                    let mut target = None;
                    gpu.device
                        .CreateRenderTargetView(&back, None, Some(&mut target))?;
                    Ok((swap, back, target.ok_or(E_FAIL)?))
                }();
                let (swap, back, target) = parts.inspect_err(|_| {
                    let _ = DestroyWindow(window);
                })?;
                let now = Instant::now();
                let mut player = Player {
                    window,
                    desktop,
                    gpu,
                    video,
                    filter: None,
                    swap,
                    back,
                    target,
                    size,
                    drawn: false,
                    due: now,
                    last: now,
                    mouse: [0.0; 2],
                    sound: 0.0,
                };
                player.colour(screen)?;
                Ok(player)
            }
        }

        fn colour(&mut self, screen: &Screen) -> Result<()> {
            if self.video.is_none() || screen.neutral() {
                self.filter = None;
                return Ok(());
            }
            if self.filter.is_none() {
                self.filter = Some(Filter::new(&self.gpu, self.size, &self.swap)?);
            }
            self.filter.as_ref().map_or(Ok(()), |f| f.set(screen))
        }

        /// Draws the last picture of the video.
        fn show(&mut self, video: &Video, fit: Fit) -> Result<()> {
            unsafe {
                let (mut w, mut h) = (0, 0);
                video
                    .engine
                    .GetVideoAspectRatio(Some(&mut w), Some(&mut h))?;
                let (from, to) = placement((w, h), self.size, fit);
                if self.filter.is_none() && fit == Fit::Whole {
                    let black = [0.0, 0.0, 0.0, 1.0];
                    self.gpu.ctx.ClearRenderTargetView(&self.target, &black);
                }
                video.engine.TransferVideoFrame(
                    self.filter.as_ref().map_or(&self.back, |f| &f.frame),
                    Some(&MFVideoNormalizedRect {
                        left: from[0],
                        top: from[1],
                        right: from[2],
                        bottom: from[3],
                    }),
                    &RECT {
                        left: to[0],
                        top: to[1],
                        right: to[2],
                        bottom: to[3],
                    },
                    Some(&MFARGB {
                        rgbAlpha: 255,
                        ..Default::default()
                    }),
                )?;
            }
            if let Some(f) = &self.filter {
                f.draw()?;
            }
            self.present()
        }

        /// Draws the scene. `time` is the one of the scene, and moves on.
        fn draw(
            &mut self,
            screen: &Screen,
            scene: Scene,
            place: Area,
            time: &mut f64,
            sound: f32,
        ) -> Result<()> {
            // Goes on from where it was after a pause.
            let step = self.last.elapsed().min(PACE * 3).as_secs_f32();
            self.last = Instant::now();
            self.due = self.last + rest(PACE);
            // shortcut: jumps once every four hours, so that `f32` stays precise in the shader,
            // make the scenes repeat if it shows
            *time = (*time + (step * screen.speed) as f64) % 14_400.0;
            let (w, h) = (self.size.0 as f32, self.size.1 as f32);
            let mut at = POINT::default();
            // Fails while the PC is locked.
            if unsafe { GetCursorPos(&mut at) }.is_ok() {
                let to = [
                    ((at.x - place[0]) as f32 - w / 2.0) / h,
                    ((at.y - place[1]) as f32 - h / 2.0) / h,
                ];
                for (now, to) in self.mouse.iter_mut().zip(to) {
                    *now = ease(*now, to, step, 10.0);
                }
            }
            // Quick to rise, slow to fall.
            let speed = if sound > self.sound { 14.0 } else { 4.0 };
            self.sound = ease(self.sound, sound, step, speed);
            let params = Params {
                size: [w, h],
                time: *time as f32,
                sound: self.sound,
                colour: parse_rgb(&screen.colour).unwrap_or(scene.colour()),
                saturation: screen.saturation,
                mouse: self.mouse,
                brightness: screen.brightness,
                scene: scene as u8 as f32,
            };
            let shader = self.gpu.shader()?;
            let ctx = &self.gpu.ctx;
            unsafe {
                ctx.UpdateSubresource(&shader.params, 0, None, (&raw const params).cast(), 0, 0);
                // Presenting takes the target away.
                ctx.OMSetRenderTargets(Some(&[Some(self.target.clone())]), None);
                ctx.RSSetViewports(Some(&[D3D11_VIEWPORT {
                    Width: w,
                    Height: h,
                    MaxDepth: 1.0,
                    ..Default::default()
                }]));
                ctx.IASetPrimitiveTopology(D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
                ctx.VSSetShader(&shader.vs, None);
                ctx.PSSetShader(&shader.ps, None);
                ctx.PSSetConstantBuffers(0, Some(&[Some(shader.params.clone())]));
                ctx.Draw(3, 0);
            }
            self.present()
        }

        fn present(&mut self) -> Result<()> {
            // Never waits: the loop already follows the screen.
            unsafe { self.swap.Present(0, DXGI_PRESENT(0)).ok()? };
            if !self.drawn {
                self.drawn = true;
                // Only now, so that the desktop never flashes black.
                self.raise();
            }
            Ok(())
        }

        /// Shows the window right under the icons.
        fn raise(&self) {
            let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW;
            let under = self.desktop.icons.unwrap_or(HWND_TOP);
            let _ = unsafe { SetWindowPos(self.window, Some(under), 0, 0, 0, 0, flags) };
        }

        /// A new wallpaper or theme may put another window of Windows above.
        fn stay_above(&self) {
            let mut w = self.window;
            while let Ok(above) = unsafe { GetWindow(w, GW_HWNDPREV) } {
                if class_of(above) == "WorkerW" {
                    return self.raise();
                }
                w = above;
            }
        }
    }

    impl Drop for Player {
        fn drop(&mut self) {
            unsafe {
                let _ = DestroyWindow(self.window);
                // Asks the desktop to paint what the window hid.
                let flags = RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN;
                let _ = RedrawWindow(Some(self.desktop.parent), None, None, flags);
            }
        }
    }

    const LOOK: u8 = 1;
    const SCREENS: u8 = 2;
    const DESKTOP: u8 = 4;
    const RESTARTED: u8 = 8;
    const FOREGROUND: u8 = 16;

    thread_local! {
        static NEWS: Cell<u8> = const { Cell::new(0) };
        static WORLD: Cell<World> = const { Cell::new(World {
            locked: false,
            dark: false,
            battery: false,
        }) };
        static WAKER: Cell<Option<Waker>> = const { Cell::new(None) };
        static TASKBAR: Cell<u32> = const { Cell::new(0) };
    }

    fn tell(news: u8) {
        let old = NEWS.get();
        NEWS.set(old | news);
        if let (0, Some(w)) = (old, WAKER.get()) {
            w.wake();
        }
    }

    fn change(f: impl FnOnce(&mut World)) {
        let mut world = WORLD.get();
        f(&mut world);
        if world != WORLD.replace(world) {
            tell(LOOK);
        }
    }

    fn class() -> PCWSTR {
        static CLASS: Once = Once::new();
        let class = w!("orbit-wallpaper");
        CLASS.call_once(|| unsafe {
            RegisterClassW(&WNDCLASSW {
                lpfnWndProc: Some(wndproc),
                hInstance: GetModuleHandleW(None).unwrap_or_default().into(),
                lpszClassName: class,
                ..Default::default()
            });
        });
        class
    }

    /// For the videos, and for the hidden window that hears about the PC.
    extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        match msg {
            WM_ERASEBKGND => return LRESULT(1),
            WM_NCDESTROY => tell(DESKTOP),
            WM_DISPLAYCHANGE | WM_SETTINGCHANGE => tell(SCREENS),
            WM_WTSSESSION_CHANGE => match wp.0 as u32 {
                WTS_SESSION_LOCK => change(|w| w.locked = true),
                WTS_SESSION_UNLOCK => change(|w| w.locked = false),
                _ => {}
            },
            WM_POWERBROADCAST if wp.0 as u32 == PBT_POWERSETTINGCHANGE && lp.0 != 0 => {
                // SAFETY: Windows gives a POWERBROADCAST_SETTING, here always with a DWORD.
                let (setting, value) = unsafe {
                    let s = lp.0 as *const POWERBROADCAST_SETTING;
                    if (*s).DataLength < 4 {
                        return LRESULT(1);
                    }
                    (
                        (*s).PowerSetting,
                        (&raw const (*s).Data).cast::<u32>().read_unaligned(),
                    )
                };
                match setting {
                    GUID_SESSION_DISPLAY_STATUS => change(|w| w.dark = value == 0),
                    GUID_ACDC_POWER_SOURCE => change(|w| w.battery = value != 0),
                    _ => {}
                }
                return LRESULT(1);
            }
            m if m != 0 && m == TASKBAR.get() => tell(RESTARTED),
            _ => {}
        }
        unsafe { DefWindowProcW(hwnd, msg, wp, lp) }
    }

    extern "system" fn on_event(
        _: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        object: i32,
        child: i32,
        _: u32,
        _: u32,
    ) {
        // A window that is gone has no parent to ask for.
        let whole = |w| event == EVENT_OBJECT_DESTROY || unsafe { GetAncestor(w, GA_ROOT) } == w;
        if event == EVENT_SYSTEM_FOREGROUND {
            tell(FOREGROUND | LOOK);
        } else if NEWS.get() & LOOK == 0
            && (event < EVENT_OBJECT_CREATE
                || object == OBJID_WINDOW.0 && child == 0 && whole(window))
        {
            tell(LOOK);
        }
    }

    /// Only for the thread of the desktop.
    extern "system" fn on_desktop(
        _: HWINEVENTHOOK,
        _: u32,
        _: HWND,
        object: i32,
        _: i32,
        _: u32,
        _: u32,
    ) {
        if object == OBJID_WINDOW.0 {
            tell(DESKTOP);
        }
    }

    struct Hook(HWINEVENTHOOK);

    impl Hook {
        fn new(range: (u32, u32), call: WINEVENTPROC, thread: u32) -> Hook {
            let flags = WINEVENT_OUTOFCONTEXT;
            Hook(unsafe { SetWinEventHook(range.0, range.1, None, call, 0, thread, flags) })
        }

        /// The moves of the active window only: those of all windows would never stop.
        fn foreground() -> Option<Hook> {
            let thread = unsafe { GetWindowThreadProcessId(GetForegroundWindow(), None) };
            let range = (EVENT_OBJECT_LOCATIONCHANGE, EVENT_OBJECT_LOCATIONCHANGE);
            (thread != 0).then(|| Hook::new(range, Some(on_event), thread))
        }

        fn desktop() -> Option<Hook> {
            let thread = unsafe { GetWindowThreadProcessId(progman()?, None) };
            let range = (EVENT_OBJECT_CREATE, EVENT_OBJECT_REORDER);
            (thread != 0).then(|| Hook::new(range, Some(on_desktop), thread))
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }

    /// The hidden window that hears about the session, the power and the screens.
    struct Ear(HWND, Vec<HPOWERNOTIFY>);

    impl Ear {
        fn new() -> Result<Ear> {
            unsafe {
                TASKBAR.set(RegisterWindowMessageW(w!("TaskbarCreated")));
                let module = GetModuleHandleW(None)?.into();
                let window = CreateWindowExW(
                    WS_EX_TOOLWINDOW,
                    class(),
                    None,
                    WS_POPUP,
                    0,
                    0,
                    0,
                    0,
                    None,
                    None,
                    Some(module),
                    None,
                )?;
                let _ = WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION);
                // Windows answers at once with the present values.
                let power = [GUID_SESSION_DISPLAY_STATUS, GUID_ACDC_POWER_SOURCE]
                    .iter()
                    .filter_map(|g| {
                        let to = HANDLE(window.0);
                        RegisterPowerSettingNotification(to, g, DEVICE_NOTIFY_WINDOW_HANDLE).ok()
                    })
                    .collect();
                Ok(Ear(window, power))
            }
        }
    }

    impl Drop for Ear {
        fn drop(&mut self) {
            unsafe {
                for p in self.1.drain(..) {
                    let _ = UnregisterPowerSettingNotification(p);
                }
                let _ = WTSUnRegisterSessionNotification(self.0);
                let _ = DestroyWindow(self.0);
            }
        }
    }

    /// The windows that hide what is behind them.
    fn windows() -> Vec<Area> {
        extern "system" fn each(window: HWND, data: LPARAM) -> BOOL {
            // SAFETY: `data` is the list below, alive during the call.
            let list = unsafe { &mut *(data.0 as *mut Vec<Area>) };
            unsafe {
                if !IsWindowVisible(window).as_bool() || IsIconic(window).as_bool() {
                    return true.into();
                }
                let style = WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32);
                if style.contains(WS_EX_TRANSPARENT) {
                    return true.into();
                }
                if style.contains(WS_EX_LAYERED) {
                    let (mut alpha, mut flags) = (0, LAYERED_WINDOW_ATTRIBUTES_FLAGS(0));
                    // Fails for a window with a transparency of its own.
                    let known = GetLayeredWindowAttributes(
                        window,
                        None,
                        Some(&mut alpha),
                        Some(&mut flags),
                    );
                    let glass = flags.contains(LWA_ALPHA) && alpha < 255;
                    if known.is_err() || glass || flags.contains(LWA_COLORKEY) {
                        return true.into();
                    }
                }
                let mut cloaked = 0u32;
                let size = size_of::<u32>() as u32;
                let _ =
                    DwmGetWindowAttribute(window, DWMWA_CLOAKED, (&raw mut cloaked).cast(), size);
                if cloaked != 0 || matches!(class_of(window).as_str(), "Progman" | "WorkerW") {
                    return true.into();
                }
                let mut r = RECT::default();
                // Without the invisible borders that let the desktop show between two windows.
                if DwmGetWindowAttribute(
                    window,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    (&raw mut r).cast(),
                    size_of::<RECT>() as u32,
                )
                .is_err()
                {
                    let _ = GetWindowRect(window, &mut r);
                }
                if r.left < r.right && r.top < r.bottom {
                    list.push(area(r));
                }
            }
            true.into()
        }
        let mut list: Vec<Area> = vec![];
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut list as isize)) };
        list
    }

    /// Wakes the thread on time: the other waits of Windows may be 15 ms late.
    struct Alarm(Option<HANDLE>);

    impl Alarm {
        fn new() -> Alarm {
            let access = TIMER_ALL_ACCESS.0;
            // Before Windows 10 1803, only the ordinary kind exists.
            let timer = [CREATE_WAITABLE_TIMER_HIGH_RESOLUTION, 0]
                .into_iter()
                .find_map(|flags| {
                    unsafe { CreateWaitableTimerExW(None, None, flags, access) }.ok()
                });
            Alarm(timer)
        }

        /// Until then, or until a message comes.
        fn sleep(&self, until: Instant) {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            // Below zero: from now on, in tenths of microseconds.
            let due = -((left.as_nanos() / 100) as i64);
            let set = self
                .0
                .filter(|t| unsafe { SetWaitableTimer(*t, &due, 0, None, None, false) }.is_ok());
            let (timers, longest) = match &set {
                Some(t) => (Some(std::slice::from_ref(t)), INFINITE),
                None => (None, left.as_millis() as u32 + 1),
            };
            unsafe {
                MsgWaitForMultipleObjectsEx(timers, longest, QS_ALLINPUT, MWMO_INPUTAVAILABLE)
            };
        }
    }

    impl Drop for Alarm {
        fn drop(&mut self) {
            if let Some(t) = self.0 {
                let _ = unsafe { CloseHandle(t) };
            }
        }
    }

    /// A screen that is plugged in and has a wallpaper.
    struct Slot {
        screen: Screen,
        display: Display,
        player: Option<Player>,
        wanted: Wanted,
        hidden: Instant,
        /// The time in the drawing, or where the video was when it was freed.
        resume: f64,
        problem: Option<Problem>,
        failures: u8,
        retry: Option<Instant>,
        pictures: u32,
    }

    impl Slot {
        fn new(screen: Screen, display: Display) -> Slot {
            Slot {
                screen,
                display,
                player: None,
                wanted: Wanted::Hidden,
                hidden: Instant::now(),
                resume: 0.0,
                problem: None,
                failures: 0,
                retry: Some(Instant::now()),
                pictures: 0,
            }
        }

        fn free(&mut self) {
            if let Some(v) = self.player.take().and_then(|p| p.video.clone()) {
                let time = unsafe { v.engine.GetCurrentTime() };
                if time.is_finite() && time > 0.0 {
                    self.resume = time;
                }
            }
        }

        /// The desktop may not be ready yet, or the graphics card be starting again. What is wrong
        /// with the video itself does not change.
        fn fail(&mut self, problem: Problem) {
            self.free();
            self.failures += 1;
            self.retry = (problem == Problem::Desktop && self.failures < 6)
                .then(|| Instant::now() + Duration::from_secs(1 << self.failures));
            if self.retry.is_none() {
                self.problem = Some(problem);
            }
        }

        fn start_again(&mut self) {
            self.free();
            (self.problem, self.failures) = (None, 0);
            self.retry = Some(Instant::now());
        }

        fn open(&self, tools: &mut Tools, waker: Waker) -> std::result::Result<Player, Problem> {
            let failed = |e: windows::core::Error| {
                crate::log(&format!("wallpaper: {e}"));
                Problem::Desktop
            };
            let gpu = match tools.gpu.upgrade() {
                Some(gpu) => gpu,
                None => Rc::new(Gpu::new().map_err(failed)?),
            };
            tools.gpu = Rc::downgrade(&gpu);
            let video = match self.screen.plays() {
                None => None,
                Some(path) => {
                    let same = |v: &Rc<Video>| v.path == path;
                    let video = match tools.videos.iter().filter_map(Weak::upgrade).find(same) {
                        Some(video) => video,
                        None => {
                            let media = tools.media.get_or_insert_with(Media::start);
                            let media = media.as_ref().ok_or(Problem::Media)?;
                            Rc::new(Video::open(media, &gpu, path, waker)?)
                        }
                    };
                    tools.videos.retain(|v| v.strong_count() > 0);
                    tools.videos.push(Rc::downgrade(&video));
                    Some(video)
                }
            };
            Player::open(gpu, video, &self.screen, self.display.area).map_err(failed)
        }

        /// Frees or makes the player, and hears about its video.
        fn prepare(&mut self, tools: &mut Tools, waker: Waker) {
            if self.wanted == Wanted::Hidden && self.hidden.elapsed() >= KEEP {
                self.free();
            }
            if self.player.is_none() && self.wanted != Wanted::Hidden {
                if self.problem.is_some() || self.retry.is_some_and(|r| r > Instant::now()) {
                    return;
                }
                self.retry = None;
                match self.open(tools, waker) {
                    Ok(p) => self.player = Some(p),
                    Err(problem) => return self.fail(problem),
                }
            }
            let Some(p) = &self.player else {
                return;
            };
            if p.gpu.lost() {
                return self.fail(Problem::Desktop);
            }
            let Some(v) = &p.video else {
                return;
            };
            if v.signals.opened.swap(false, Relaxed) {
                if unsafe { v.engine.HasVideo() }.as_bool() {
                    let _ = unsafe { v.engine.SetCurrentTime(self.resume) };
                } else {
                    // Heard by all the screens that show it.
                    v.signals.error.store(u32::MAX, Relaxed);
                }
            }
            let error = v.signals.error.load(Relaxed);
            if error != 0 {
                crate::log(&format!("wallpaper: player error {error}"));
                self.fail(Problem::Codec);
            }
        }

        /// One picture is needed even to stay still.
        fn moves(&self) -> bool {
            match self.wanted {
                Wanted::Play => self.player.is_some(),
                Wanted::Still => self.player.as_ref().is_some_and(|p| !p.drawn),
                Wanted::Hidden => false,
            }
        }

        /// When to look for its next picture.
        fn due(&self) -> Option<Instant> {
            let p = self.player.as_ref().filter(|_| self.moves())?;
            Some(p.video.as_ref().map_or(p.due, |v| v.due.get()))
        }

        fn draw(&mut self, sound: f32) {
            if !self.moves() {
                return;
            }
            let Some(p) = &mut self.player else {
                return;
            };
            let done = match (p.video.clone(), self.screen.scene) {
                (Some(v), _) if v.new.get() => p.show(&v, self.screen.fit),
                (None, Some(scene)) if p.due <= Instant::now() => {
                    let place = self.display.area;
                    p.draw(&self.screen, scene, place, &mut self.resume, sound)
                }
                _ => return,
            };
            match done {
                Ok(()) => {
                    self.failures = 0;
                    self.pictures += 1;
                }
                Err(e) => {
                    crate::log(&format!("wallpaper: {e}"));
                    self.fail(Problem::Desktop);
                }
            }
        }
    }

    /// What the players are made with, each only when one needs it.
    #[derive(Default)]
    struct Tools {
        gpu: Weak<Gpu>,
        videos: Vec<Weak<Video>>,
        /// The inner one is missing from a Windows "N".
        media: Option<Option<Media>>,
    }

    /// Plays each video that a screen wants to see, and pauses the others.
    fn direct(slots: &mut [Slot]) {
        for i in 0..slots.len() {
            let Some(v) = slots[i].player.as_ref().and_then(|p| p.video.clone()) else {
                continue;
            };
            let shows = |s: &Slot| {
                let own = s.player.as_ref().and_then(|p| p.video.as_ref());
                s.moves() && own.is_some_and(|o| Rc::ptr_eq(o, &v))
            };
            if let Err(e) = v.play(slots.iter().any(shows)) {
                crate::log(&format!("wallpaper: {e}"));
                slots[i].fail(Problem::Desktop);
            }
        }
    }

    fn arrange(slots: &mut Vec<Slot>, settings: &Settings) {
        let mut old = std::mem::take(slots);
        for display in displays() {
            let Some(screen) = settings.screens.iter().find(|s| s.id == display.id) else {
                continue;
            };
            let same = old
                .iter()
                .position(|s| s.display.id == display.id && s.screen.plays() == screen.plays());
            let Some(i) = same else {
                slots.push(Slot::new(screen.clone(), display));
                continue;
            };
            let mut slot = old.swap_remove(i);
            if slot.display.area != display.area {
                slot.start_again();
            }
            if slot.screen != *screen {
                slot.screen = screen.clone();
                if let Some(p) = &mut slot.player {
                    let _ = p.colour(screen);
                    // Shows the change at once, even when still.
                    p.drawn = false;
                }
            }
            slot.display = display;
            slots.push(slot);
        }
    }

    fn run(
        mut settings: Settings,
        inbox: Receiver<Order>,
        waker: Waker,
        status: &Mutex<Vec<Status>>,
        notify: &dyn Fn(),
    ) -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        WAKER.set(Some(waker));
        let mut tools = Tools::default();
        let alarm = Alarm::new();
        // Only while a drawing moves.
        let mut sound: Option<Sound> = None;
        let mut turns = 0u32;
        let _ear = Ear::new()?;
        let _hooks = [
            (EVENT_SYSTEM_FOREGROUND, EVENT_SYSTEM_FOREGROUND),
            (EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND),
            (EVENT_SYSTEM_MINIMIZESTART, EVENT_SYSTEM_MINIMIZEEND),
            (EVENT_OBJECT_DESTROY, EVENT_OBJECT_HIDE),
            (EVENT_OBJECT_CLOAKED, EVENT_OBJECT_UNCLOAKED),
        ]
        .map(|range| Hook::new(range, Some(on_event), 0));
        let mut moves = Hook::foreground();
        let mut desktop = Hook::desktop();
        let mut slots = vec![];
        arrange(&mut slots, &settings);
        // Windows come in bursts of events: one look after each burst is enough.
        let mut look = Some(Instant::now());
        'all: loop {
            for order in inbox.try_iter() {
                match order {
                    Order::Stop => break 'all,
                    Order::Set(new) => {
                        settings = new;
                        arrange(&mut slots, &settings);
                        look = Some(Instant::now());
                    }
                }
            }
            let news = NEWS.take();
            if news & SCREENS != 0 {
                arrange(&mut slots, &settings);
            }
            if news & RESTARTED != 0 {
                desktop = Hook::desktop();
                slots.iter_mut().for_each(Slot::start_again);
            } else if news & DESKTOP != 0 {
                for slot in &mut slots {
                    match &slot.player {
                        Some(p) if !unsafe { IsWindow(Some(p.window)) }.as_bool() => {
                            slot.start_again();
                            // Explorer needs a moment to come back.
                            slot.retry = Some(Instant::now() + Duration::from_secs(1));
                        }
                        Some(p) if p.drawn => p.stay_above(),
                        _ => {}
                    }
                }
            }
            if news & FOREGROUND != 0 {
                moves = Hook::foreground();
            }
            let now = Instant::now();
            if news & (LOOK | SCREENS) != 0 && look.is_none() {
                look = Some(now + Duration::from_millis(150));
            }
            if look.is_some_and(|at| at <= now) {
                look = None;
                let (world, windows) = (WORLD.get(), windows());
                for slot in &mut slots {
                    let covered = covered(slot.display.work, &windows);
                    let new = wanted(world, covered, settings.plays_on_battery);
                    if new == Wanted::Hidden && slot.wanted != new {
                        slot.hidden = now;
                    }
                    slot.wanted = new;
                }
            }
            slots.iter_mut().for_each(|s| s.prepare(&mut tools, waker));
            // The first picture of the screen from which one is due.
            let now = Instant::now();
            if slots.iter().filter_map(Slot::due).any(|due| due <= now) {
                turns += 1;
                if unsafe { DwmFlush() }.is_err() {
                    std::thread::sleep(Duration::from_millis(16));
                }
            }
            let videos: Vec<_> = tools.videos.iter().filter_map(Weak::upgrade).collect();
            videos.iter().for_each(|v| v.tick());
            drop(videos);
            let draws =
                |s: &Slot| s.wanted == Wanted::Play && s.moves() && s.screen.scene.is_some();
            if !slots.iter().any(draws) {
                sound = None;
            } else if sound.is_none() {
                sound = Some(Sound::start());
            }
            let loud = sound.as_ref().map_or(0.0, |s| s.levels().now());
            slots.iter_mut().for_each(|s| s.draw(loud));
            direct(&mut slots);

            let new: Vec<Status> = slots
                .iter()
                .map(|s| Status {
                    id: s.screen.id.clone(),
                    playing: s.wanted == Wanted::Play && s.player.is_some(),
                    problem: s.problem,
                })
                .collect();
            let changed = status.lock().is_ok_and(|mut old| {
                *old != new && {
                    *old = new;
                    true
                }
            });
            if changed {
                notify();
            }

            let next = slots
                .iter()
                .filter_map(|s| match &s.player {
                    Some(_) if s.wanted == Wanted::Hidden => Some(s.hidden + KEEP),
                    None if s.wanted != Wanted::Hidden => s.retry,
                    _ => None,
                })
                .chain(look)
                .min();
            let picture = slots.iter().filter_map(Slot::due).min();
            let wait = if let Some(at) = picture {
                alarm.sleep(next.map_or(at, |n| n.min(at)));
                // Only takes the messages.
                Some(Duration::ZERO)
            } else {
                next.map(|at| at.saturating_duration_since(Instant::now()))
            };
            if panel::wait(wait).is_none() {
                break;
            }
        }
        for s in &slots {
            let (l, t, r, b) = s.display.area.into();
            let (n, problem) = (s.pictures, s.problem);
            crate::log(&format!(
                "wallpaper: screen {} {}x{}, {n} pictures, problem {problem:?}",
                s.display.number,
                r - l,
                b - t
            ));
        }
        crate::log(&format!("wallpaper: {turns} turns"));
        // The players use Media Foundation, so they go first.
        drop((slots, moves, desktop));
        drop(tools);
        Ok(())
    }

    /// `--probe-wallpaper <video, or rain, waves or particles>`: shows it on all screens for 20
    /// seconds, and saves nothing.
    pub fn probe() {
        let Some(what) = std::env::args_os()
            .skip_while(|a| a != "--probe-wallpaper")
            .nth(1)
        else {
            return crate::log("wallpaper: --probe-wallpaper needs a video or a scene");
        };
        let screens = displays()
            .into_iter()
            .map(|d| Screen {
                scene: what.to_str().and_then(Scene::from_word),
                video: what.clone().into(),
                ..Screen::new(&d.id)
            })
            .collect();
        let settings = Settings {
            on: true,
            plays_on_battery: true,
            screens,
        };
        let start = Instant::now();
        let (tell, changes) = channel();
        let wallpaper = Wallpaper::start(settings, move || {
            let _ = tell.send(());
        });
        while changes
            .recv_timeout(Duration::from_secs(20).saturating_sub(start.elapsed()))
            .is_ok()
        {
            let s: Vec<_> = wallpaper
                .status()
                .iter()
                .map(|s| (s.playing, s.problem))
                .collect();
            crate::log(&format!("wallpaper: {:?} {s:?}", start.elapsed()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_wide_video_fills_or_fits() {
        // Twice as wide as the screen.
        let (from, to) = placement((3840, 1080), (1920, 1080), Fit::Fill);
        assert_eq!((from, to), ([0.25, 0.0, 0.75, 1.0], [0, 0, 1920, 1080]));
        let (from, to) = placement((3840, 1080), (1920, 1080), Fit::Whole);
        assert_eq!((from, to), ([0.0, 0.0, 1.0, 1.0], [0, 270, 1920, 810]));
    }

    #[test]
    fn a_tall_video_fills_or_fits() {
        let (from, _) = placement((1080, 1920), (1920, 1080), Fit::Fill);
        assert_eq!((from[0], from[2]), (0.0, 1.0));
        assert!((from[3] - from[1] - 0.3164).abs() < 0.001);
        let (_, to) = placement((1080, 1920), (1920, 1080), Fit::Whole);
        assert_eq!(to, [656, 0, 1264, 1080]);
    }

    #[test]
    fn odd_sizes_do_not_panic() {
        for video in [(0, 0), (1, u32::MAX), (u32::MAX, 1)] {
            for screen in [(0, 0), (1920, 1080), (-5, 3)] {
                for fit in [Fit::Fill, Fit::Whole] {
                    let (from, to) = placement(video, screen, fit);
                    assert!(from.iter().all(|v| (0.0..=1.0).contains(v)), "{from:?}");
                    assert!(to[0] < to[2] && to[1] < to[3], "{to:?}");
                }
            }
        }
    }

    fn paint(m: [[f32; 4]; 5], c: [f32; 3]) -> [f32; 4] {
        std::array::from_fn(|o| (0..3).map(|i| c[i] * m[i][o]).sum::<f32>() + m[3][o] + m[4][o])
    }

    #[test]
    fn colours_change_as_asked() {
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-5);
        let c = [0.2, 0.6, 0.4];
        assert!(near(paint(colours(1.0, 1.0), c), [0.2, 0.6, 0.4, 1.0]));
        assert!(near(paint(colours(0.5, 1.0), c), [0.1, 0.3, 0.2, 1.0]));
        let [r, g, b, _] = paint(colours(1.0, 0.0), c);
        assert!((r - g).abs() < 1e-5 && (g - b).abs() < 1e-5, "grey");
        let white = paint(colours(1.0, 2.0), [1.0; 3]);
        assert!(near(white, [1.0; 4]), "white stays white: {white:?}");
    }

    #[test]
    fn the_desktop_is_covered_by_what_is_over_it() {
        let desk = [0, 0, 1920, 1040];
        assert!(!covered(desk, &[]));
        assert!(covered(desk, &[[-8, -8, 1928, 1048]]), "maximised");
        assert!(covered(desk, &[[0, 0, 960, 1040], [960, 0, 1920, 1040]]));
        assert!(
            covered(desk, &[[0, 0, 959, 1040], [961, 0, 1920, 1040]]),
            "sliver"
        );
        assert!(!covered(desk, &[[0, 0, 960, 1040]]));
        assert!(!covered(
            desk,
            &[[200, 200, 800, 800], [300, 300, 1920, 1040]]
        ));
        assert!(!covered(desk, &[[1920, 0, 3840, 1080]]), "another screen");
        assert!(covered([-1920, 0, 0, 1080], &[[-1920, 0, 0, 1080]]));
    }

    #[test]
    fn it_only_plays_when_seen() {
        let on = World::default();
        let battery = World {
            battery: true,
            ..on
        };
        assert_eq!(wanted(on, false, false), Wanted::Play);
        assert_eq!(wanted(on, true, true), Wanted::Hidden);
        assert_eq!(
            wanted(World { locked: true, ..on }, false, true),
            Wanted::Hidden
        );
        assert_eq!(
            wanted(World { dark: true, ..on }, false, true),
            Wanted::Hidden
        );
        assert_eq!(
            wanted(battery, false, false),
            Wanted::Still,
            "in sight: not freed"
        );
        assert_eq!(wanted(battery, false, true), Wanted::Play);
        assert_eq!(wanted(battery, true, false), Wanted::Hidden);
    }

    #[test]
    fn settings_survive_a_round_trip() {
        let s = Settings {
            on: true,
            plays_on_battery: true,
            screens: vec![Screen {
                id: r"\\?\DISPLAY#ABC#4&1".into(),
                scene: Some(Scene::Waves),
                video: r#"C:\Vidéos\"été" #1.mp4"#.into(),
                fit: Fit::Whole,
                brightness: 0.5,
                saturation: 1.5,
                speed: 0.25,
                colour: "#3b82f6".into(),
            }],
        };
        assert_eq!(Settings::parse(s.to_json().to_string().as_bytes()), s);
    }

    #[test]
    fn hostile_settings_are_harmless() {
        for bad in ["", "{", "[]", r#"{"on":3,"screens":[1,{"id":"a"}]}"#] {
            assert_eq!(Settings::parse(bad.as_bytes()), Settings::default());
        }
        let s = Settings::parse(br#"{"screens":[{"id":"a","video":"b","brightness":1e99}]}"#);
        assert_eq!(s.screens[0].brightness, 2.0);
    }

    #[test]
    fn files_of_older_versions_keep_their_video() {
        let s = Settings::parse(br#"{"on":true,"screens":[{"id":"a","video":"b"}]}"#);
        let old = Screen {
            video: "b".into(),
            ..Screen::new("a")
        };
        assert_eq!(s.screens, [old]);
        // Neither a video nor a scene this version knows.
        let s = Settings::parse(br#"{"screens":[{"id":"a","scene":"snow","video":""}]}"#);
        assert_eq!(s.screens, []);
    }

    #[test]
    fn the_shader_knows_scenes_by_their_place() {
        for (i, scene) in Scene::ALL.into_iter().enumerate() {
            assert_eq!(scene as usize, i);
            assert_eq!(Scene::from_word(scene.word()), Some(scene));
        }
    }

    #[test]
    fn a_missed_picture_does_not_slow_the_video() {
        let ms = |n| Some(Duration::from_millis(n));
        assert_eq!(shorter(None, 0, 660_000), ms(66));
        assert_eq!(shorter(ms(66), 660_000, 990_000), ms(33));
        assert_eq!(shorter(ms(33), 990_000, 1_650_000), ms(33));
        // The video starts again.
        assert_eq!(shorter(ms(33), 1_650_000, 0), ms(33));
        assert_eq!(shorter(None, 5, 5), None);
        assert_eq!(rest(Duration::from_millis(1)), Duration::ZERO);
    }

    #[test]
    fn easing_does_not_depend_on_the_pace() {
        let twice = ease(ease(0.0, 1.0, 0.1, 5.0), 1.0, 0.1, 5.0);
        assert!((twice - ease(0.0, 1.0, 0.2, 5.0)).abs() < 1e-6);
        assert!(twice > 0.0 && twice < 1.0);
    }

    #[test]
    fn videos_are_known_by_their_name() {
        assert!(is_video(Path::new("C:/a/b.MP4")) && is_video(Path::new("x.webm")));
        assert!(!is_video(Path::new("mp4")) && !is_video(Path::new("a.mp3")));
    }
}
