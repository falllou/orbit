//! Windows, input and the main loop.
//!
//! Two windows: `view` draws and lets every click through; `input` is invisible, exactly as large
//! as the island, and receives the pointer. So the picture never jumps when the island resizes,
//! and the space around the island never steals a click.

use crate::agents;
use crate::alerts::{self, Piles, Shown};
use crate::ambience;
use crate::bubble::{self, Bubble};
use crate::clipboard::{self, Clipboard, Content, Kind, Snippet};
use crate::codes;
use crate::config::{self, Config};
use crate::cover::{self, Cover};
use crate::diagnostic;
use crate::extras::Do;
use crate::home::{Button, Home, Square};
use crate::hub::{self, Act, Group, Hub, Item};
use crate::icons;
use crate::install;
use crate::json::Json;
use crate::launcher;
use crate::levels::{Change, Levels};
use crate::logic::{self, Grid, Hit, Spring, TABS, Tab};
use crate::look::{Fill, GlassWatch, Look, Theme};
use crate::lyrics::{self, Lyrics};
use crate::media::{Media, Track};
use crate::menu::{self, Item as Choice};
use crate::music::{self, Visual};
use crate::notifications::{self, Access, Notifications};
use crate::ocr;
use crate::panel::Canvas;
use crate::panes::{self, Board, Cell, Center, FocusAct, Pane, PaneAct, Peek};
use crate::paste;
use crate::phone;
use crate::pick_app;
use crate::privacy::{Privacy, Sensor};
use crate::prompt;
use crate::render::{
    Card, Flash, Kind as RowKind, Labels, Message, Note, Picture, Renderer, Row, Scene,
};
use crate::rest::Rest;
use crate::settings::{self, Section, Window};
use crate::shelf::{self, DragEvent, DropZone, ScreenshotWatch, Shelf};
use crate::sound::{self, Sound};
use crate::start;
use crate::startup;
use crate::store;
use crate::thumbs::{Source, Thumbs};
use crate::tray_icon::{self, TrayIcon};
use crate::wallpaper;
use crate::when;
use crate::widgets;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::LazyLock;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmFlush, DwmGetWindowAttribute};
use windows::Win32::Media::Audio::{PlaySoundW, SND_ALIAS, SND_ASYNC};
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::System::Ole::OleInitialize;
use windows::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification,
};
use windows::Win32::System::Shutdown::LockWorkStation;
use windows::Win32::System::SystemInformation::GetLocalTime;
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::Accessibility::{HWINEVENTHOOK, SetWinEventHook, UnhookWinEvent};
use windows::Win32::UI::Controls::WM_MOUSELEAVE;
use windows::Win32::UI::HiDpi::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::{
    ABM_NEW, ABM_REMOVE, ABN_FULLSCREENAPP, APPBARDATA, QUNS_ACCEPTS_NOTIFICATIONS, QUNS_BUSY,
    QUNS_QUIET_TIME, QUNS_RUNNING_D3D_FULL_SCREEN, SHAppBarMessage, SHQueryUserNotificationState,
    ShellExecuteW,
};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, HSTRING, PCWSTR, Result, w};

const WM_CHANGED: u32 = WM_APP;
const WM_APPBAR: u32 = WM_APP + 1;
static SHELL_STARTED: LazyLock<u32> =
    LazyLock::new(|| unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
/// Time Windows takes to update its full screen state once the active window changed.
const SETTLE: Duration = Duration::from_secs(1);
/// In the order of `Texts::kinds`.
const KINDS: [Option<Kind>; 5] = [
    None,
    Some(Kind::Text),
    Some(Kind::Link),
    Some(Kind::Image),
    Some(Kind::Files),
];
/// The filter of the copies that shows the kept texts, after `KINDS`.
const KEPT: usize = KINDS.len();
/// Height of what remains of an island hidden until the pointer comes.
const STRIP: f32 = 3.0;
const CLOSE_DELAY: Duration = Duration::from_millis(220);
/// Time for a window to finish appearing, closing or moving.
const LOOK: Duration = Duration::from_millis(250);
/// Over a window, a pointer that only passes must not open the island.
const HANDLE_DELAY: u64 = 300;
/// Closed for this long, the island gives back memory: sooner, the next opening would be slower.
const TRIM: Duration = Duration::from_secs(5);
/// Time for a graphics driver that fails to be back.
const DRIVER: Duration = Duration::from_secs(60);
const FLASH: Duration = Duration::from_millis(1800);
/// Pace of the readings while Windows shows a notification: it does not signal the ones that join.
const TOAST: Duration = Duration::from_secs(1);
/// Longer: there is a sentence to read.
const NOTICE: Duration = Duration::from_secs(5);
/// A login code stays at least this long: the time to reach it.
const CODE: Duration = Duration::from_secs(10);
/// How long lyrics stay where the user scrolled them.
const READING: Duration = Duration::from_secs(5);
/// Pixels the pointer moves with the button down before a click becomes a drag.
const DRAG_START: f32 = 6.0;
/// How far the pointer may move under a card that got lower, before it is out of the island.
const AWAY: f32 = 40.0;
/// Pace at which the end of a drag is looked for, only during one: no event tells it for sure.
const CARRY: Duration = Duration::from_millis(100);

enum Event {
    Move(f32, f32),
    Leave,
    Down(f32, f32),
    Click(f32, f32),
    Menu(f32, f32),
    /// The Delete key, while it is held for the notification under the pointer.
    Delete,
    /// Wheel movement, down is positive: 120 for one notch, less from a touchpad.
    Wheel(i32),
    Drag(DragEvent),
    /// The active app starts to drag something.
    Carried,
    Screen,
    /// Explorer started again, or our bar asks for the icons.
    Shell,
    /// The icon of ORBIT by the clock: its menu (true) or a click on it.
    Tray(bool),
    /// A full screen app came to the front (true) or left it.
    FullScreen(bool),
    /// Another window became the active one.
    Foreground,
    /// The session was locked (true) or unlocked.
    Locked(bool),
    /// Windows turned its animations on or off.
    Animations,
    /// The active window moved or changed size.
    Moved,
    /// Windows shows (true) or takes away its notifications.
    Toast(bool),
    /// A background module has news.
    Changed,
}

/// What the background modules tell the window.
enum News {
    Level(Change),
    Screenshot(PathBuf),
    /// What was read in a copied image.
    Text(std::result::Result<String, ocr::Failure>),
    /// A copied text to keep under a name.
    Keep(Snippet),
    /// Notifications that just arrived.
    Notices(Vec<u32>),
    Hub(hub::News),
    Settings(settings::Event),
    /// The city of the weather.
    City(String),
}

thread_local! {
    // The window procedure only queues: Windows may call it while the loop is busy.
    static EVENTS: RefCell<Vec<Event>> = const { RefCell::new(Vec::new()) };
}

/// Asks for one `Event::Leave`: at once if the pointer is already elsewhere.
fn track_leave(hwnd: HWND) {
    let mut track = TRACKMOUSEEVENT {
        cbSize: size_of::<TRACKMOUSEEVENT>() as u32,
        dwFlags: TME_LEAVE,
        hwndTrack: hwnd,
        dwHoverTime: 0,
    };
    let _ = unsafe { TrackMouseEvent(&mut track) };
}

extern "system" fn on_foreground(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    if event == EVENT_SYSTEM_FOREGROUND {
        EVENTS.with_borrow_mut(|q| q.push(Event::Foreground));
    } else if object == OBJID_WINDOW.0 && window == unsafe { GetForegroundWindow() } {
        EVENTS.with_borrow_mut(|q| {
            if !q.iter().any(|e| matches!(e, Event::Moved)) {
                q.push(Event::Moved);
            }
        });
    }
}

/// The shell shows the picture of what is dragged in a window of its own class. Windows has events
/// for a drag, but does not send them.
extern "system" fn on_shown(
    _: HWINEVENTHOOK,
    _: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let mut class = [0; 16];
    if object == OBJID_WINDOW.0 {
        let n = unsafe { GetClassNameW(window, &mut class) } as usize;
        if String::from_utf16_lossy(&class[..n]) == "SysDragImage" {
            EVENTS.with_borrow_mut(|q| q.push(Event::Carried));
        }
    }
}

/// A button of the mouse is down, whatever the window.
fn mouse_held() -> bool {
    [VK_LBUTTON, VK_RBUTTON]
        .into_iter()
        .any(|k| unsafe { GetAsyncKeyState(k.0.into()) } < 0)
}

/// Windows only tells packaged apps about new notifications, but their window can be seen by all.
extern "system" fn on_uncloaked(
    _: HWINEVENTHOOK,
    event: u32,
    window: HWND,
    object: i32,
    _: i32,
    _: u32,
    _: u32,
) {
    let mut class = [0; 32];
    let n = unsafe { GetClassNameW(window, &mut class) } as usize;
    if object == OBJID_WINDOW.0
        && String::from_utf16_lossy(&class[..n]) == "Windows.UI.Core.CoreWindow"
    {
        EVENTS.with_borrow_mut(|q| q.push(Event::Toast(event == EVENT_OBJECT_UNCLOAKED)));
    }
}

struct Hook(HWINEVENTHOOK);

impl Drop for Hook {
    fn drop(&mut self) {
        let _ = unsafe { UnhookWinEvent(self.0) };
    }
}

extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
    let push = |e| EVENTS.with_borrow_mut(|q| q.push(e));
    let point = || {
        (
            (lp.0 & 0xffff) as i16 as f32,
            ((lp.0 >> 16) & 0xffff) as i16 as f32,
        )
    };
    match msg {
        WM_MOUSEMOVE => {
            track_leave(hwnd);
            push(Event::Move(point().0, point().1));
        }
        WM_MOUSELEAVE => push(Event::Leave),
        WM_LBUTTONUP => {
            let _ = unsafe { ReleaseCapture() };
            track_leave(hwnd);
            push(Event::Click(point().0, point().1));
        }
        WM_LBUTTONDOWN => {
            // A fast drag may leave the island before its first move is seen.
            unsafe { SetCapture(hwnd) };
            push(Event::Down(point().0, point().1));
        }
        WM_RBUTTONUP => push(Event::Menu(point().0, point().1)),
        WM_HOTKEY => push(Event::Delete),
        WM_MOUSEWHEEL => push(Event::Wheel(-((wp.0 >> 16) as u16 as i16 as i32))),
        // Queued like the rest: the loop of a menu or a drag dispatches it too.
        WM_CHANGED => EVENTS.with_borrow_mut(|q| {
            if !q.iter().any(|e| matches!(e, Event::Changed)) {
                q.push(Event::Changed);
            }
        }),
        WM_APPBAR if wp.0 as u32 == ABN_FULLSCREENAPP => push(Event::FullScreen(lp.0 != 0)),
        WM_APPBAR => {}
        tray_icon::MESSAGE => match lp.0 as u32 & 0xffff {
            tray_icon::MENU => push(Event::Tray(true)),
            what if tray_icon::CHOSEN.contains(&what) => push(Event::Tray(false)),
            _ => {}
        },
        WM_DISPLAYCHANGE | WM_DPICHANGED => push(Event::Screen),
        WM_WTSSESSION_CHANGE if wp.0 as u32 == WTS_SESSION_LOCK => push(Event::Locked(true)),
        WM_WTSSESSION_CHANGE if wp.0 as u32 == WTS_SESSION_UNLOCK => push(Event::Locked(false)),
        WM_SETTINGCHANGE if wp.0 as u32 == SPI_SETCLIENTAREAANIMATION.0 => push(Event::Animations),
        WM_MOUSEACTIVATE => return LRESULT(MA_NOACTIVATE as isize),
        WM_QUERYENDSESSION => return LRESULT(1),
        // Windows ends the process once this returns.
        WM_ENDSESSION if wp.0 != 0 => hub::end(),
        WM_DESTROY => unsafe {
            SHAppBarMessage(ABM_REMOVE, &mut appbar(hwnd));
            PostQuitMessage(0)
        },
        _ if msg == *SHELL_STARTED => push(Event::Shell),
        _ => return unsafe { DefWindowProcW(hwnd, msg, wp, lp) },
    }
    LRESULT(0)
}

struct Texts {
    nothing: Note,
    labels: Labels,
    tabs: [&'static str; TABS.len()],
    loading: &'static str,
    instrumental: &'static str,
    no_lyrics: &'static str,
    lyrics_failed: &'static str,
    untimed: &'static str,
    no_copies: Note,
    no_kind: Note,
    no_kept: Note,
    ask_notices: Note,
    loading_notices: Note,
    no_notices: Note,
    notices_refused: Note,
    no_files: Note,
    no_agents: Note,
    take_all: &'static str,
    not_taken: &'static str,
    /// Names of the kinds of copies, the last one for kept texts.
    copies: [&'static str; 5],
    signs: &'static str,
    files: &'static str,
    bar: &'static str,
    visual: &'static str,
    cover_color: &'static str,
    copied: &'static str,
    copy_code: &'static str,
    /// Claude, then Codex.
    connected: [&'static str; 2],
    read_done: &'static str,
    read_nothing: &'static str,
    read_failed: &'static str,
    read_language: &'static str,
    volume: &'static str,
    muted: &'static str,
    brightness: &'static str,
    plugged: &'static str,
    unplugged: &'static str,
    locks: [&'static str; 3],
    on_off: [&'static str; 2],
    sensors: [&'static str; 3],
    open_app: &'static str,
    delete_notice: &'static str,
    delete_app: &'static str,
    pin: &'static str,
    unpin: &'static str,
    keep: &'static str,
    kept: &'static str,
    forget_kept: &'static str,
    stop_film: &'static str,
    read: &'static str,
    kind: &'static str,
    kinds: [&'static str; 5],
    delete: &'static str,
    clear: &'static str,
    copy: &'static str,
    copy_all: &'static str,
    to_phone: &'static str,
    settings: &'static str,
    quit: &'static str,
}

fn french() -> bool {
    // The low ten bits hold the language; 0x0c is French.
    (unsafe { GetUserDefaultUILanguage() } & 0x3ff) == 0x0c
}

const fn note(title: &'static str, hint: &'static str) -> Note {
    let ask = false;
    Note { title, hint, ask }
}

fn texts() -> Texts {
    if french() {
        Texts {
            nothing: note(
                "Aucune lecture en cours",
                "Lance un morceau, il s'affiche ici",
            ),
            labels: Labels {
                settings: "Réglages",
                chips: ["Tout", "Textes", "Liens", "Images", "Fichiers", "Gardés"],
                clear: "Vider",
                clear_all: "Tout effacer",
                notices: "alertes",
                to_phone: "Envoyer au téléphone",
                quick: ["Capturer", "Découper", "Filmer"],
                stop: "Arrêter",
                add: "Ajouter",
            },
            tabs: [
                "Musique",
                "Sites",
                "Alertes",
                "Agents",
                "Fichiers",
                "Copies",
                "Accueil",
                "Contrôles",
                "Outils",
                "Téléphone",
                "Appels",
                "Paroles",
                "Journée",
            ],
            loading: "Recherche des paroles…",
            instrumental: "Morceau instrumental",
            no_lyrics: "Paroles introuvables",
            lyrics_failed: "Service de paroles injoignable",
            untimed: "Paroles non synchronisées",
            no_copies: note(
                "Rien de copié pour l'instant",
                "Tes prochaines copies restent ici",
            ),
            no_kind: note("Rien de ce type", "Choisis un autre filtre"),
            no_kept: note(
                "Aucun texte gardé",
                "Clic droit sur une copie pour lui donner un nom",
            ),
            ask_notices: Note {
                ask: true,
                ..note("Tes alertes au même endroit", "Montrer les notifications")
            },
            loading_notices: note("Un instant…", "Windows doit donner son accord"),
            no_notices: note("Aucune notification", "Tu es à jour"),
            notices_refused: note("Accès refusé", "À permettre dans les paramètres de Windows"),
            no_files: note("Pose tes fichiers ici", "Tu les reprendras quand tu veux"),
            no_agents: note(
                "Tes agents de code, d'un coup d'œil",
                "Relie-les une fois : ils te préviennent ici",
            ),
            take_all: "Tout prendre",
            not_taken: "Un fichier est introuvable",
            copies: ["Texte", "Lien", "Image", "Fichiers", "Gardé"],
            signs: "caractères",
            files: "fichiers",
            bar: "Progression",
            visual: "Son en images",
            cover_color: "Couleurs de la pochette",
            copied: "Copié",
            copy_code: "Copier le code",
            connected: [
                "Claude connecté : ouvre une nouvelle session",
                "Codex connecté : tape /hooks dans Codex",
            ],
            read_done: "Texte copié",
            read_nothing: "Aucun texte dans cette image",
            read_failed: "Image illisible",
            read_language: "Reconnaissance de texte absente de Windows",
            volume: "Volume",
            muted: "Muet",
            brightness: "Luminosité",
            plugged: "Sur secteur",
            unplugged: "Sur batterie",
            locks: ["Verr. Maj", "Verr. Num", "Arrêt défil."],
            on_off: ["désactivé", "activé"],
            sensors: ["Micro", "Caméra", "Capture"],
            open_app: "Ouvrir l'app",
            delete_notice: "Supprimer, aussi dans Windows",
            delete_app: "Supprimer toutes celles de cette app",
            pin: "Épingler",
            unpin: "Détacher",
            keep: "Garder ce texte…",
            kept: "Textes gardés",
            forget_kept: "Oublier un texte gardé",
            stop_film: "Arrêter le film",
            read: "Copier le texte de l'image",
            kind: "Afficher",
            kinds: ["Tout", "Textes", "Liens", "Images", "Fichiers"],
            delete: "Supprimer de la liste",
            clear: "Tout effacer sauf les épingles",
            copy: "Copier le fichier",
            copy_all: "Copier tous les fichiers",
            to_phone: "Envoyer au téléphone",
            settings: "Réglages…",
            quit: "Quitter",
        }
    } else {
        Texts {
            nothing: note("Nothing is playing", "Start a song and it shows here"),
            labels: Labels {
                settings: "Settings",
                chips: ["All", "Text", "Links", "Images", "Files", "Kept"],
                clear: "Clear",
                clear_all: "Clear all",
                notices: "alerts",
                to_phone: "Send to the phone",
                quick: ["Capture", "Snip", "Record"],
                stop: "Stop",
                add: "Add",
            },
            tabs: [
                "Music", "Sites", "Alerts", "Agents", "Files", "Copies", "Home", "Controls",
                "Tools", "Phone", "Calls", "Lyrics", "Day",
            ],
            loading: "Looking for lyrics…",
            instrumental: "Instrumental track",
            no_lyrics: "No lyrics found",
            lyrics_failed: "Lyrics service unreachable",
            untimed: "Lyrics without timing",
            no_copies: note("Nothing copied yet", "Your next copies stay here"),
            no_kind: note("None of this kind", "Choose another filter"),
            no_kept: note("No kept text", "Right-click a copy to give it a name"),
            ask_notices: Note {
                ask: true,
                ..note("Your alerts in one place", "Show notifications")
            },
            loading_notices: note("One moment…", "Windows has to agree"),
            no_notices: note("No notifications", "You are up to date"),
            notices_refused: note("Access refused", "Allow it in Windows settings"),
            no_files: note("Drop your files here", "Take them back whenever you like"),
            no_agents: note(
                "Your coding agents at a glance",
                "Connect them once: they call you here",
            ),
            take_all: "Take them all",
            not_taken: "A file could not be found",
            copies: ["Text", "Link", "Image", "Files", "Kept"],
            signs: "characters",
            files: "files",
            bar: "Progress",
            visual: "Sound",
            cover_color: "Colours of the cover",
            copied: "Copied",
            copy_code: "Copy code",
            connected: [
                "Claude connected: open a new session",
                "Codex connected: type /hooks in Codex",
            ],
            read_done: "Text copied",
            read_nothing: "No text in this image",
            read_failed: "Image could not be read",
            read_language: "No text recognition in Windows",
            volume: "Volume",
            muted: "Muted",
            brightness: "Brightness",
            plugged: "Plugged in",
            unplugged: "On battery",
            locks: ["Caps Lock", "Num Lock", "Scroll Lock"],
            on_off: ["off", "on"],
            sensors: ["Microphone", "Camera", "Capture"],
            open_app: "Open the app",
            delete_notice: "Remove, in Windows too",
            delete_app: "Remove all of this app",
            pin: "Pin",
            unpin: "Unpin",
            keep: "Keep this text…",
            kept: "Kept texts",
            forget_kept: "Forget a kept text",
            stop_film: "Stop recording",
            read: "Copy the text in the image",
            kind: "Show",
            kinds: ["Everything", "Text", "Links", "Images", "Files"],
            delete: "Remove from the list",
            clear: "Clear all but pins",
            copy: "Copy the file",
            copy_all: "Copy all files",
            to_phone: "Send to the phone",
            settings: "Settings…",
            quit: "Quit",
        }
    }
}

/// The settings of the island, read again after each change.
struct Settings {
    island: config::Island,
    music: music::Style,
    music_apps: music::Filter,
    /// The last one seen.
    tab: Tab,
    /// Open on it, or on the music while it plays, instead of the home.
    open_last: bool,
    open_music: bool,
    home: Home,
    /// The wheel changes the tab.
    wheel_tabs: bool,
    /// The wanted ones, in order.
    tabs: Vec<Tab>,
    screenshots: bool,
    notices: bool,
    notice_time: Duration,
    /// Say how long ago a notification came.
    ago: bool,
    /// Columns of the list of copies.
    columns: usize,
    /// Hide the volume bubble of Windows.
    bubble: bool,
    /// Show the calls of the apps.
    calls: bool,
    /// Follow the sessions of the cloud.
    cloud: bool,
    scripts: bool,
    agents: bool,
    chat: bool,
    /// Still encrypted.
    chat_key: Option<String>,
}

impl Settings {
    fn read(config: &Config) -> Settings {
        let on = |id| config.bool(id, false);
        let tab = config.text(config::TAB, "");
        let tabs = config.tabs();
        let (music_apps, music) = config.music();
        Settings {
            island: config.island(),
            music,
            music_apps,
            tab: (tabs.iter().copied())
                .find(|t| config::TAB_WORDS[*t as usize] == tab)
                .unwrap_or_default(),
            open_last: on(config::OPEN_LAST),
            open_music: on(config::OPEN_MUSIC),
            home: config.home(),
            wheel_tabs: config.bool(config::WHEEL_TABS, true),
            tabs,
            screenshots: on(config::SCREENSHOTS),
            notices: config.notices_on(),
            notice_time: Duration::from_secs(config.notice_seconds()),
            ago: config.notice_ago(),
            columns: config.columns(),
            bubble: on(config::BUBBLE),
            calls: config.calls_on(),
            cloud: config.bool(config::CLOUD, true),
            scripts: on(config::SCRIPTS),
            agents: on(config::AGENTS),
            chat: on(config::CHAT),
            chat_key: config.sealed(config::CHAT_KEY),
        }
    }

    fn glass(&self) -> bool {
        self.island.theme.is_glass()
    }
}

struct App {
    view: HWND,
    input: HWND,
    renderer: Option<Renderer>,
    media: Media,
    /// Only while a visualiser shows and the music plays.
    sound: Option<Sound>,
    config: Config,
    settings: Settings,
    /// The settings window, while it is open.
    window: Option<Window>,
    texts: Texts,
    /// The theme, and what tells the next start if this one died in glass.
    look: Look,
    glass_watch: GlassWatch,
    spring: Spring,
    /// Height of the open card: each tab has its own.
    tall: Spring,
    origin: POINT,
    scale: f32,
    tab: Tab,
    /// What the open tab shows, when `panes` draws it: a click is for what was drawn.
    pane: Option<Pane>,
    /// `None` in a demo.
    board: Option<Board>,
    /// A call rings: the island opened by itself.
    ringing: bool,
    /// The user wants the music back during a call, until the island closes.
    over_call: bool,
    /// The list of devices that is unfolded.
    devices: Option<panes::Side>,
    /// What the clipboard tab is limited to: a place in `KINDS`, or `KEPT`.
    chip: usize,
    /// First visible line of the open list.
    first: usize,
    hidden: bool,
    /// An app has the screen of the island for itself.
    full: bool,
    cover: Cover,
    locked: bool,
    rest: Rest,
    /// The theme needs the graphics card, which failed: the processor draws, in black.
    software: bool,
    /// When to try the graphics card once more.
    card_at: Option<Instant>,
    /// When to give back the memory the last opening took.
    trim_at: Option<Instant>,
    /// When to check that the full screen app is still there.
    check_at: Instant,
    /// Wheel movement too small for a line yet.
    wheel: i32,
    turn: logic::TabWheel,
    /// Where the pointer last was in the open card, from the corner of the input window.
    pointer: Option<(f32, f32)>,
    /// Something is dragged on the screen: when to check that it still is.
    carried: Option<Instant>,
    /// The lyrics line the list last moved to.
    sung: Option<usize>,
    reading_until: Instant,
    hover: Option<Hit>,
    /// Where the left button went down, until it becomes a click or a drag.
    down: Option<(f32, f32)>,
    flash: Option<(Flash, Instant)>,
    /// The login code a click copies, shown by the flash that ends at this time.
    code: Option<(String, Instant)>,
    plugged: Option<bool>,
    sensors: Vec<(Sensor, String)>,
    /// `None` in a demo: its pictures must not show what the user copied.
    clipboard: Option<Clipboard>,
    levels: Levels,
    privacy: Privacy,
    /// `None` while the user has not asked for lyrics: nothing contacts the network.
    lyrics: Option<Lyrics>,
    shelf: Option<Shelf>,
    /// `None` while the user has not asked for them.
    notices: Option<(Notifications, Hook)>,
    piles: Piles,
    /// The Delete key is held for the notification under the pointer.
    deleting: bool,
    thumbs: Thumbs,
    bubble: Option<Bubble>,
    /// `None` in a demo.
    hub: Option<Hub>,
    /// The same.
    tray: Option<TrayIcon>,
    /// Hidden for a capture: whether to stay so after it.
    capturing: Option<bool>,
    /// The last `Hub::status`.
    status: Option<String>,
    /// The closed island would be over a window.
    covering: bool,
    /// When to look at what is under the island.
    look_at: Option<Instant>,
    /// Tells when the active window moves.
    moves: Option<Hook>,
    /// Tells when the active app starts a drag.
    drags: Option<Hook>,
    /// When to read the notifications again, and how many times at most.
    toast: Option<(Instant, u8)>,
    screenshots: Option<ScreenshotWatch>,
    news: Receiver<News>,
    tell: Sender<News>,
    /// Released before its window.
    drop_zone: Option<DropZone>,
    /// When to open (true) or close (false), once the pointer has settled.
    pending: Option<(bool, Instant)>,
    retry_at: Instant,
    demo: Option<Demo>,
    dirty: bool,
}

/// `--demo`: opens and closes by itself, logs frame times and saves pictures, then quits.
struct Demo {
    next: Instant,
    step: u32,
    frames: Vec<f32>,
}

fn create(ex: WINDOW_EX_STYLE, class: PCWSTR) -> Result<HWND> {
    unsafe {
        let ex = ex | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let module = GetModuleHandleW(None)?;
        CreateWindowExW(
            ex,
            class,
            w!("ORBIT"),
            WS_POPUP,
            0,
            0,
            1,
            1,
            None,
            None,
            Some(module.into()),
            None,
        )
    }
}

pub fn show_error(e: &Error) {
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(e.to_string()),
            w!("ORBIT"),
            MB_ICONERROR,
        )
    };
}

pub fn run() -> Result<()> {
    let demo = std::env::args().any(|a| a == "--demo");
    let mut config = Config::load(store::path(""));
    if config.locked() {
        crate::log("settings not read: nothing will be saved");
    }
    unsafe {
        let _single = CreateMutexW(None, false, w!("Local\\ilot-single-instance"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS && !demo {
            crate::log("already running");
            return Ok(());
        }
        if !demo {
            startup::first_time();
        }
        let glass_watch = GlassWatch::start();
        if glass_watch.crashed() && config.island().theme.is_glass() {
            crate::log("the last run ended badly in glass: back to black");
            config.set(config::THEME, Theme::Black.id().into());
            let _ = config.save();
        }
        let settings = Settings::read(&config);
        // Also initialises COM; drag and drop needs it.
        OleInitialize(None)?;
        let class = w!("ilot");
        let wc = WNDCLASSW {
            lpfnWndProc: Some(wndproc),
            hInstance: GetModuleHandleW(None)?.into(),
            hCursor: LoadCursorW(None, IDC_ARROW)?,
            lpszClassName: class,
            ..Default::default()
        };
        RegisterClassW(&wc);
        let view = create(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT,
            class,
        )?;
        SetLayeredWindowAttributes(view, COLORREF(0), 255, LWA_ALPHA)?;
        let input = create(WS_EX_LAYERED, class)?;
        // Alpha 1 of 255: invisible, yet Windows still gives it the pointer.
        SetLayeredWindowAttributes(input, COLORREF(0), 1, LWA_ALPHA)?;

        let wake = wake(view);
        let (tell, news) = channel();
        let level = tell.clone();
        let shelf = (!demo)
            .then(Shelf::load)
            .and_then(|s| s.inspect_err(|e| crate::log(&format!("shelf: {e}"))).ok());
        let now = Instant::now();
        let mut app = App {
            view,
            input,
            renderer: None,
            media: Media::start(settings.music_apps.clone(), wake),
            sound: None,
            clipboard: (!demo).then(|| Clipboard::start(wake)),
            levels: Levels::start(move |change| {
                let _ = level.send(News::Level(change));
                wake();
            }),
            privacy: Privacy::start(wake),
            lyrics: None,
            shelf,
            screenshots: None,
            notices: None,
            piles: Piles::default(),
            deleting: false,
            thumbs: Thumbs::start(wake),
            bubble: None,
            hub: None,
            tray: None,
            capturing: None,
            status: None,
            covering: false,
            look_at: Some(now),
            moves: None,
            drags: None,
            toast: None,
            news,
            tell,
            drop_zone: None,
            tab: settings.tab,
            pane: None,
            board: (!demo).then(|| Board::new(french(), wake)),
            ringing: false,
            over_call: false,
            devices: None,
            chip: 0,
            first: 0,
            hidden: false,
            full: false,
            cover: Cover::Usual,
            locked: false,
            rest: Rest::new(french()),
            software: false,
            card_at: None,
            trim_at: None,
            check_at: now,
            wheel: 0,
            turn: Default::default(),
            pointer: None,
            carried: None,
            sung: None,
            reading_until: now,
            down: None,
            flash: None,
            code: None,
            plugged: None,
            sensors: vec![],
            config,
            settings,
            window: None,
            texts: texts(),
            look: Look::new(Theme::Black, None),
            glass_watch,
            spring: Spring::default(),
            tall: Spring::default(),
            origin: POINT::default(),
            scale: 1.0,
            hover: None,
            pending: None,
            retry_at: now,
            demo: demo.then(|| Demo {
                next: now + Duration::from_secs(2),
                step: 0,
                frames: vec![],
            }),
            dirty: true,
        };
        app.set_theme();
        app.set_still();
        app.set_rest();
        app.place()?;
        app.hide_from_captures();
        if app.demo.is_none() {
            agents::check_connection();
            startup::follow();
            crate::windows_search::follow();
            let (tell, wake) = (std::sync::Mutex::new(app.tell.clone()), wake);
            app.hub = Some(Hub::start(french(), move |news| {
                let _ = tell.lock().unwrap().send(News::Hub(news));
                wake();
            }));
            app.set_still();
            app.tray = Some(TrayIcon::new(view));
        }
        // In case an island that was killed left it hidden.
        std::thread::spawn(bubble::restore);
        app.start_optional();
        SHAppBarMessage(ABM_NEW, &mut appbar(view));
        let _ = WTSRegisterSessionNotification(view, NOTIFY_FOR_THIS_SESSION);
        SetWinEventHook(
            EVENT_SYSTEM_FOREGROUND,
            EVENT_SYSTEM_FOREGROUND,
            None,
            Some(on_foreground),
            0,
            0,
            WINEVENT_OUTOFCONTEXT,
        );
        app.follow_foreground();
        // Windows only reports changes: a game may already be there.
        let full_screen = matches!(
            SHQueryUserNotificationState(),
            Ok(QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN)
        );
        app.full = full_screen && app.demo.is_none() && app.same_screen();
        app.choose_cover();
        app.hide(app.cover == Cover::Hidden);
        let done = app.main_loop();
        hub::end();
        done
    }
}

/// Registers the window to hear about full screen apps, without reserving any space.
fn appbar(view: HWND) -> APPBARDATA {
    APPBARDATA {
        cbSize: size_of::<APPBARDATA>() as u32,
        hWnd: view,
        uCallbackMessage: WM_APPBAR,
        ..Default::default()
    }
}

/// Is there a window of an app, seen on the screen, over a part of `place`?
fn window_over(place: &RECT) -> bool {
    extern "system" fn each(window: HWND, data: LPARAM) -> windows::core::BOOL {
        let (place, found) = unsafe { &mut *(data.0 as *mut (RECT, bool)) };
        let style = unsafe { GetWindowLongW(window, GWL_EXSTYLE) } as u32;
        // Other bars, overlays and the desktop icons are not in the way.
        let app = style & (WS_EX_TOOLWINDOW | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE).0 == 0;
        let shown = unsafe { IsWindowVisible(window).as_bool() && !IsIconic(window).as_bool() };
        if !app || !shown {
            return true.into();
        }
        let mut r = RECT::default();
        let mut cloaked = 0u32;
        let mut class = [0; 16];
        unsafe {
            let _ = GetWindowRect(window, &mut r);
            // On another virtual desktop, or a suspended app: visible, but not on the screen.
            let _ = DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            let n = GetClassNameW(window, &mut class) as usize;
            let desktop = matches!(
                String::from_utf16_lossy(&class[..n]).as_str(),
                "Progman" | "WorkerW"
            );
            *found = cloaked == 0
                && !desktop
                && r.left < place.right
                && r.right > place.left
                && r.top < place.bottom
                && r.bottom > place.top;
        }
        (!*found).into()
    }
    let mut data = (*place, false);
    // It reports an error when stopped early, which is how a window is found.
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut data as isize)) };
    data.1
}

fn launch(app_id: &str) {
    // Windows does not always tell which app a notification is from.
    if app_id.is_empty() {
        return;
    }
    open(format!("shell:AppsFolder\\{app_id}").as_ref());
}

/// Opens a file, a folder or an app as a double click would.
pub fn open(target: &std::ffi::OsStr) {
    let target = HSTRING::from(target);
    let done = unsafe { ShellExecuteW(None, w!("open"), &target, None, None, SW_SHOWNORMAL) };
    if done.0 as usize <= 32 {
        crate::log(&format!("not opened: {}", done.0 as usize));
    }
}

/// A callback that wakes the main loop from any thread.
fn wake(view: HWND) -> impl Fn() + Copy + Send + 'static {
    let target = view.0 as usize;
    move || {
        let _ = unsafe { PostMessageW(Some(HWND(target as _)), WM_CHANGED, WPARAM(0), LPARAM(0)) };
    }
}

/// A window of this program has the keyboard.
fn in_front() -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut process)) };
    process == std::process::id()
}

pub fn file_name(path: &std::path::Path) -> String {
    path.file_name()
        .unwrap_or(path.as_os_str())
        .to_string_lossy()
        .into_owned()
}

fn local_time() -> (String, u64) {
    let t = unsafe { GetLocalTime() };
    (
        format!("{:02}:{:02}", t.wHour, t.wMinute),
        60 - t.wSecond.min(59) as u64,
    )
}

impl App {
    /// (Re)creates the drawing for the screen of the island.
    fn place(&mut self) -> Result<()> {
        unsafe {
            let i = &self.settings.island;
            let screen = screen(&i.screen);
            self.scale = dpi_at(&screen)? as f32 / 96.0 * i.open_size;
            let (w, h) = (logic::VIEW_W * self.scale, logic::VIEW_H * self.scale);
            let wide = screen.right - screen.left;
            self.origin = POINT {
                x: screen.left + logic::view_x(wide, w.ceil() as i32, i.side),
                y: screen.top,
            };
            let flags = SWP_NOACTIVATE;
            SetWindowPos(
                self.view,
                Some(HWND_TOPMOST),
                self.origin.x,
                self.origin.y,
                w.ceil() as i32,
                h.ceil() as i32,
                flags,
            )?;
        }
        // The old one must go first: a window accepts a single composition target.
        self.renderer = None;
        let card = needs_card(&self.settings.island.look);
        let renderer = Renderer::new(self.view, self.origin, self.scale, card)?;
        let software = card && renderer.software();
        self.renderer = Some(renderer);
        if software != self.software {
            self.software = software;
            self.card_at = software.then(|| Instant::now() + DRIVER);
            self.set_theme();
        }
        self.place_input();
        self.look_at = Some(Instant::now());
        self.dirty = true;
        Ok(())
    }

    fn has_media(&self) -> bool {
        self.media.track.lock().unwrap().is_some()
    }

    /// Size of the closed island next to that of the open one, which the drawing is made for.
    fn closed_scale(&self) -> f32 {
        self.settings.island.size / self.settings.island.open_size
    }

    /// Before the size the user chose.
    fn natural_size(&self, flash: Option<&str>) -> (f32, f32) {
        let busy = self.has_media() || self.status.is_some();
        let (w, h) = logic::closed_size(busy, flash);
        let rests = !busy && flash.is_none();
        (if rests { self.rest.shown().width() } else { w }, h)
    }

    fn closed_size(&self, flash: Option<&str>) -> (f32, f32) {
        logic::resized(self.natural_size(flash), self.closed_scale())
    }

    fn shape(&self, progress: f32, closed: (f32, f32), height: f32) -> (logic::Rect, f32) {
        let i = &self.settings.island;
        let gap = i.gap / i.open_size;
        logic::island(progress, closed, height, i.notch, i.side, gap)
    }

    fn island(&self, progress: f32, height: f32) -> (logic::Rect, f32) {
        let flash = self.flash.as_ref().map(|f| &*f.0.text);
        let closed = if self.shrunk() {
            logic::HANDLE
        } else {
            self.closed_size(flash)
        };
        self.shape(progress, closed, height)
    }

    /// Of the card once open on this tab.
    fn height(&self) -> f32 {
        if let Some(pane) = &self.pane {
            return pane.height(logic::CARD_W);
        }
        let power = || self.hub.as_ref().and_then(Hub::powers).is_some();
        match self.tab {
            Tab::Controls if !power() => logic::NO_POWER,
            tab => logic::card_height(tab, &self.grid(), self.count()),
        }
    }

    /// Reduced to a handle, to leave the window below usable. An indicator still shows whole.
    fn shrunk(&self) -> bool {
        self.cover == Cover::Line
            || self.covering && !self.settings.island.away && self.flash.is_none()
    }

    /// Those that are wanted. Some are only offered once turned on.
    fn tabs(&self) -> Vec<Tab> {
        let mut tabs = self.settings.tabs.clone();
        tabs.retain(|t| match t {
            Tab::Day | Tab::Controls | Tab::Tools => self.hub.is_some(),
            t if t.is_pane() => self.hub.is_some(),
            Tab::Agents => self.settings.agents || self.settings.scripts,
            _ => true,
        });
        logic::centred(tabs)
    }

    /// Hears the moves of the active window only: those of all windows would never stop.
    fn follow_foreground(&mut self) {
        let window = unsafe { GetForegroundWindow() };
        let mut process = 0;
        let thread = unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        self.moves = None;
        self.drags = None;
        // shortcut: a drag from a window that is not the active one is only seen over the island
        // itself, hear all processes if that shows
        if self.drop_zone.is_some() && process != std::process::id() && process != 0 {
            self.drags = Some(Hook(unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_SHOW,
                    EVENT_OBJECT_SHOW,
                    None,
                    Some(on_shown),
                    process,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            }));
        }
        if thread != 0 && process != std::process::id() {
            self.moves = Some(Hook(unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_LOCATIONCHANGE,
                    EVENT_OBJECT_LOCATIONCHANGE,
                    None,
                    Some(on_foreground),
                    process,
                    thread,
                    WINEVENT_OUTOFCONTEXT,
                )
            }));
        }
    }

    /// Is a window under the place of the closed island?
    // shortcut: a window that closes or moves without being the active one is seen at the next
    // change of active window, hear all windows if that shows
    fn look(&mut self) {
        let (r, _) = self.shape(0.0, self.closed_size(None), 0.0);
        let place = RECT {
            left: self.origin.x + (r.x * self.scale) as i32,
            top: self.origin.y,
            right: self.origin.x + ((r.x + r.w) * self.scale) as i32,
            bottom: self.origin.y + ((r.y + r.h) * self.scale) as i32,
        };
        let covering = self.demo.is_none() && self.cover != Cover::Whole && window_over(&place);
        if covering != self.covering {
            self.covering = covering;
            self.place_input();
            self.dirty = true;
        }
    }

    /// The active window is on the screen of the island.
    fn same_screen(&self) -> bool {
        use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromWindow};
        unsafe {
            let screen = |w| MonitorFromWindow(w, MONITOR_DEFAULTTOPRIMARY);
            screen(GetForegroundWindow()) == screen(self.view)
        }
    }

    /// Out of the screen while closed. An indicator still comes in.
    fn stowed(&self) -> bool {
        self.settings.island.away && self.flash.is_none() && self.cover != Cover::Whole
    }

    /// The visualiser is in sight, and has something to follow.
    fn sounds(&self, track: Option<&Track>) -> bool {
        let place = if self.spring.pos > 0.0 || self.spring.moving() {
            self.tab == Tab::Music && self.pane.is_none()
        } else {
            !self.out() && self.flash.is_none() && self.status.is_none()
        };
        self.settings.music.visual != Visual::None
            && !self.hidden
            && !self.look.still
            && place
            && track.is_some_and(|t| t.playing)
    }

    /// Nothing to see: no need to follow the screen behind.
    fn out(&self) -> bool {
        (self.stowed() || self.shrunk()) && self.spring.pos == 0.0 && !self.spring.moving()
    }

    fn place_input(&self) {
        let mut r = self.island(self.spring.target, self.height()).0;
        if self.spring.target > 0.0 {
            // A card that gets lower must not close because the pointer did not follow it.
            let pointer = self.pointer.map_or(0.0, |p| p.1 / self.scale + 1.0);
            r.h = r.h.max(pointer - r.y);
        } else {
            if self.carried.is_some() {
                let closed = self.shape(0.0, self.closed_size(None), 0.0).0;
                r = logic::drop_rect(closed, self.settings.island.side);
            } else if self.stowed() {
                (r.y, r.h) = (0.0, STRIP);
            } else if self.covering && self.code().is_none() {
                // Also under an indicator: it passes over the title bar without taking its clicks.
                r = self.shape(0.0, logic::HANDLE, 0.0).0;
            }
        }
        let s = self.scale;
        // Open, it reaches the screen edge, so a pointer thrown to the top stays inside.
        let top = if self.spring.target > 0.0 { 0.0 } else { r.y };
        let x = self.origin.x + (r.x * s) as i32;
        let y = self.origin.y + (top * s) as i32;
        let (w, h) = ((r.w * s) as i32, ((r.y + r.h - top) * s) as i32);
        let _ = unsafe { SetWindowPos(self.input, Some(HWND_TOPMOST), x, y, w, h, SWP_NOACTIVATE) };
    }

    fn set_theme(&mut self) {
        let still = self.look.still;
        let island = &self.settings.island;
        ambience::set(island.ambience, island.scenery);
        if let Some(h) = &self.hub {
            h.ambience_changed();
        }
        let chosen = island.look;
        self.look = chosen;
        if self.software {
            self.look = Look::new(Theme::Black, chosen.accent);
            (self.look.corners, self.look.speed) = (chosen.corners, chosen.speed);
        }
        self.look.still = still;
        self.glass_watch.set(self.glass());
    }

    fn glass(&self) -> bool {
        self.settings.glass() && !self.software
    }

    fn set_still(&mut self) {
        let mut animate = windows::core::BOOL(1);
        let _ = unsafe {
            SystemParametersInfoW(
                SPI_GETCLIENTAREAANIMATION,
                0,
                Some((&raw mut animate).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )
        };
        self.look.still = self.settings.island.still || !animate.as_bool();
        if let Some(h) = &self.hub {
            h.set_still(self.look.still);
        }
    }

    fn set_rest(&mut self) {
        let i = &self.settings.island;
        self.rest.set(i.rest, &i.city);
        if let Some(b) = &mut self.board {
            b.set_city(&i.city);
        }
    }

    /// What it shows at rest is on the screen: otherwise there is no need to read it again.
    fn resting(&self) -> bool {
        !self.locked
            && !self.hidden
            && self.spring.target == 0.0
            && !self.out()
            && self.status.is_none()
            && !self.has_media()
    }

    /// Follows the active app: hides, leaves a line, or comes back.
    fn choose_cover(&mut self) {
        let i = &self.settings.island;
        let app = (self.demo.is_none() && self.same_screen())
            .then(widgets::active_app)
            .flatten()
            .map_or(String::new(), |a| a.0);
        let cover = cover::choose(self.full, i.line, &app, &i.shown_over, &i.hidden_over);
        self.check_at = Instant::now() + Duration::from_secs(60);
        let hidden = cover == Cover::Hidden;
        if cover != self.cover || hidden != self.hidden {
            self.cover = cover;
            self.hide(hidden);
        }
    }

    /// As the user chose. Glass reads the screen behind it, so it must not see itself.
    fn hide_from_captures(&self) {
        let mode = if self.settings.island.captured {
            WDA_NONE
        } else {
            WDA_EXCLUDEFROMCAPTURE
        };
        if let Err(e) = unsafe { SetWindowDisplayAffinity(self.view, mode) } {
            crate::log(&format!("capture exclusion: {e}"));
        }
    }

    /// Leaves the screen to a full screen app: nothing is drawn or captured meanwhile.
    fn hide(&mut self, hidden: bool) {
        self.hidden = hidden;
        self.check_at = Instant::now() + Duration::from_secs(60);
        let line = self.cover == Cover::Line;
        if hidden || line {
            self.pending = None;
            self.set_open(false);
            self.spring.snap();
            if let Some(r) = &mut self.renderer {
                r.stop_capture();
            }
        }
        self.carried = None;
        self.look_at = Some(Instant::now() + LOOK);
        let show = if hidden { SW_HIDE } else { SW_SHOWNOACTIVATE };
        let _ = unsafe { ShowWindow(self.view, show) };
        let _ = unsafe { ShowWindow(self.input, if line { SW_HIDE } else { show }) };
        self.place_input();
        self.dirty = true;
    }

    fn set_open(&mut self, open: bool) {
        if open && self.spring.target == 0.0 && self.spring.pos == 0.0 {
            let s = &self.settings;
            let last = s.open_last.then_some(s.tab);
            let music = s.open_music && self.plays();
            self.tab = logic::opening(&self.tabs(), last, music);
        }
        if !open {
            self.pointer = None;
            if self.settings.open_last && self.settings.tab != self.tab && self.demo.is_none() {
                self.settings.tab = self.tab;
                self.keep(config::TAB, config::TAB_WORDS[self.tab as usize].into());
            }
        }
        self.spring.target = open as u8 as f32;
        if open
            && self.hub.as_mut().is_some_and(Hub::newly_asked)
            && self.tabs().contains(&Tab::Agents)
        {
            self.tab = Tab::Agents;
        }
        if open && (self.ringing || self.in_call()) && self.tabs().contains(&Tab::Music) {
            self.tab = Tab::Music;
        }
        self.over_call = false;
        self.rewind();
        self.down = None;
        self.show_modules();
        if open {
            self.refresh_notices();
            if let Some(shelf) = &mut self.shelf
                && let Err(e) = shelf.prune()
            {
                crate::log(&format!("shelf: {e}"));
            }
        } else {
            self.hover = None;
        }
        self.set_still();
        if self.look.still {
            self.spring.snap();
        }
        self.place_input();
        self.dirty = true;
    }

    fn plays(&self) -> bool {
        let track = self.media.track.lock().unwrap();
        track.as_ref().is_some_and(|t| t.playing)
    }

    /// The pointer moved in the open island. False once it is out of its card, which may have
    /// got lower under it.
    fn point(&mut self, x: f32, y: f32) -> bool {
        // A bar that is held may be left.
        if self.down.is_some() {
            return true;
        }
        let r = self.island(1.0, self.height()).0;
        if y <= (r.y + r.h) * self.scale {
            self.pointer = Some((x, y));
            return true;
        }
        (self.pointer).is_some_and(|p| (x - p.0).hypot(y - p.1) <= AWAY * self.scale)
    }

    fn leave(&mut self) {
        self.pending = Some((false, Instant::now() + CLOSE_DELAY));
        self.dirty |= self.hover.take().is_some();
        self.down = None;
        if self.pointer.take().is_some() {
            self.place_input();
        }
    }

    /// Pointer position of the input window, in card coordinates.
    fn card_point(&self, x: f32, y: f32) -> (f32, f32) {
        let r = self.island(1.0, self.height()).0;
        (x / self.scale, y / self.scale - r.y)
    }

    fn handle(&mut self, event: Event) -> Result<()> {
        let open = self.spring.target > 0.0;
        let event = match event {
            Event::Wheel(delta) if self.settings.island.wheel_reversed => Event::Wheel(-delta),
            event => event,
        };
        match event {
            // Queued before the windows were hidden.
            Event::Move(..)
            | Event::Down(..)
            | Event::Click(..)
            | Event::Menu(..)
            | Event::Delete
            | Event::Wheel(_)
            | Event::Drag(_)
            | Event::Carried
                if self.hidden || self.cover == Cover::Line => {}
            Event::Move(x, y) => {
                // A click copies the code: the card must not open under it.
                if !open && self.code().is_none() && self.pending.is_none_or(|p| !p.0) {
                    let mut delay = self.settings.island.delay;
                    if self.covering {
                        delay = delay.max(HANDLE_DELAY);
                    }
                    self.pending = Some((true, Instant::now() + Duration::from_millis(delay)));
                } else if open && !self.point(x, y) {
                    self.leave();
                } else if open {
                    self.pending = None;
                    if let Some((dx, dy)) = self.down
                        && !self.slides(dx, dy)
                        && (x - dx).hypot(y - dy) > DRAG_START * self.scale
                    {
                        self.down = None;
                        // The release may already be queued: a drag would then drop the file at once.
                        let held = unsafe { GetKeyState(VK_LBUTTON.0.into()) } < 0;
                        if held && let Some(Hit::Row(i)) = self.hit(dx, dy) {
                            self.drag_file(i);
                            return Ok(());
                        }
                    }
                    if let Some(from) = self.down
                        && self.slide(from, (x, y))
                    {
                        self.dirty = true;
                    }
                    let hover = self.hit(x, y);
                    self.dirty |= match (hover, self.hover) {
                        // Only what is under the pointer changes the drawing.
                        (Some(Hit::Pane(..)), Some(Hit::Pane(..))) => {
                            self.pane_act(hover) != self.pane_act(self.hover)
                        }
                        (new, old) => new != old,
                    };
                    self.hover = hover;
                }
            }
            Event::Leave if open => self.leave(),
            Event::Leave => {
                self.pending = None;
                self.down = None;
            }
            Event::Down(x, y) => self.down = Some((x, y)),
            Event::Click(x, y) if open => {
                // Without its press, this is the end of something else, such as a drag.
                if let Some(from) = self.down.take()
                    && !self.slide(from, (x, y))
                {
                    match self.hit(x, y) {
                        Some(hit) => self.press(hit, x, y),
                        // Not around the icons: a near miss must not turn them on.
                        None if self.tab == Tab::Notices
                            && self.notices.is_none()
                            && self.card_point(x, y).1 > logic::TOP =>
                        {
                            self.show_notices();
                        }
                        None => {}
                    }
                }
            }
            Event::Click(..) if let Some(code) = self.code().map(String::from) => {
                // Without its press, this is the end of a drag.
                if self.down.take().is_some() {
                    self.copy_code(code);
                }
            }
            Event::Click(..) => self.pending = Some((true, Instant::now())),
            Event::Menu(x, y) => {
                // Otherwise a closed island would open as soon as the menu closes.
                self.pending = None;
                self.down = None;
                match self.hit(x, y) {
                    // Also on an empty line: the kind shown is chosen there.
                    _ if open
                        && self.tab == Tab::Clipboard
                        && let Some(Hit::Row(i)) = self.place_at(x, y) =>
                    {
                        self.copy_menu(i)
                    }
                    Some(Hit::Row(i)) if open && self.tab == Tab::Shelf => self.file_menu(i),
                    Some(Hit::Row(i)) if open && self.tab == Tab::Notices => self.notice_menu(i),
                    Some(Hit::Row(i)) if open && self.item(i).is_some() => {
                        self.act_menu(self.item(i))
                    }
                    Some(Hit::Quick(i)) if open => {
                        self.act_menu(self.hub.as_ref().and_then(|h| h.quick(i)))
                    }
                    Some(Hit::Slot(i)) if open => {
                        self.act_menu(self.hub.as_ref().map(|h| h.slot(i)))
                    }
                    Some(Hit::Tool(_)) if open => {}
                    hit if open && let Some(PaneAct::Hub(act)) = self.pane_act(hit) => {
                        self.act_menu(Some(act))
                    }
                    _ => {}
                }
            }
            Event::Wheel(delta) if open => {
                let lines = logic::notches(&mut self.wheel, delta);
                if lines != 0 {
                    let icons = self.pointer.map(|p| self.card_point(p.0, p.1).1);
                    let used = icons.is_none_or(|y| y >= logic::TOP) && self.wheel_inside(lines);
                    if self.turn.turns(used, Instant::now()) && self.settings.wheel_tabs {
                        self.show(logic::beside(&self.tabs(), self.tab, lines > 0));
                    }
                }
                self.reading_until = Instant::now() + READING;
                // The pressed line is no longer under the pointer.
                self.down = None;
                self.dirty = true;
            }
            Event::Wheel(_) => {}
            Event::Delete => {
                if let (Some(Hit::Row(i)), Some((n, _))) = (self.hover, &self.notices)
                    && self.tab == Tab::Notices
                    && let Some(s) = self.notice(i)
                {
                    n.remove(s.notice.id);
                }
            }
            Event::Carried => {
                if self.drop_zone.is_some() && !self.full && mouse_held() {
                    self.carried = Some(Instant::now() + CARRY);
                    self.place_input();
                }
            }
            Event::Drag(DragEvent::Enter) => {
                // No move is told during a drag. The shelf may be lower than what was open.
                let mut p = POINT::default();
                if unsafe { GetCursorPos(&mut p) }.is_ok() {
                    let left = self.island(1.0, 0.0).0.x * self.scale;
                    let x = (p.x - self.origin.x) as f32 - left;
                    self.pointer = Some((x, (p.y - self.origin.y) as f32));
                }
                self.set_open(true);
                self.show(Tab::Shelf);
                self.place_input();
                self.pending = None;
            }
            Event::Drag(DragEvent::Other) => {
                if self.carried.take().is_some() {
                    self.place_input();
                }
            }
            Event::Drag(DragEvent::Leave) => {
                self.pointer = None;
                self.place_input();
                self.pending = Some((false, Instant::now() + CLOSE_DELAY));
            }
            Event::Drag(DragEvent::Drop(paths)) => {
                self.shelve(paths);
                // New files are at the end.
                self.first = self.scrolled(i32::MAX);
                // The pointer may already be elsewhere: any move over the island cancels this.
                self.pending = Some((false, Instant::now() + FLASH));
            }
            Event::Toast(shown) => {
                self.toast = shown.then(|| (Instant::now() + TOAST, 15));
                self.refresh_notices();
            }
            Event::Foreground => {
                self.check_at = self.check_at.min(Instant::now() + SETTLE);
                self.follow_foreground();
                self.follow_profile();
                let i = &self.settings.island;
                let rules = !i.shown_over.is_empty() || !i.hidden_over.is_empty();
                // A capture hides the island until its end.
                if rules && self.capturing.is_none() {
                    self.choose_cover();
                }
                self.look_at = Some(Instant::now() + LOOK);
            }
            Event::Locked(locked) => self.locked = locked,
            Event::Animations => self.set_still(),
            Event::Moved => self.look_at = Some(Instant::now() + LOOK),
            Event::FullScreen(on) => {
                self.full = on && self.demo.is_none() && self.same_screen();
                if self.capturing.is_some() {
                    self.hide(self.full);
                } else {
                    self.choose_cover();
                }
            }
            Event::Screen => {
                if let Err(e) = self.place() {
                    // The next drawing tries again.
                    crate::log(&format!("no drawing yet: {e}"));
                    self.dirty = true;
                }
            }
            // It forgot who wants to hear about full screen apps.
            Event::Shell => {
                unsafe { SHAppBarMessage(ABM_NEW, &mut appbar(self.view)) };
                if let Some(icon) = &self.tray {
                    icon.show();
                }
            }
            Event::Tray(true) => self.menu()?,
            Event::Tray(false) => self.open_settings(),
            Event::Changed => self.update(),
        }
        Ok(())
    }

    /// The control or the place of the list there, even an empty one.
    fn place_at(&self, x: f32, y: f32) -> Option<Hit> {
        let (x, y) = self.card_point(x, y);
        // The agents are only drawn so once there are some.
        if self.pane.is_some() && y >= logic::TOP {
            return Some(Hit::Pane(x, y));
        }
        let grid = self.grid();
        let tools = self.tools().len();
        match logic::hit(&self.tabs(), self.tab, &grid, tools, x, y)? {
            Hit::Page(next) if !self.more(&grid)[usize::from(next)] => grid.at(x, y).map(Hit::Row),
            Hit::Unfold(i) if self.group(i).is_none() => Some(Hit::Row(i)),
            hit => Some(hit),
        }
    }

    fn grid(&self) -> Grid {
        match &self.hub {
            Some(h) if self.tab == Tab::Controls => {
                Grid::controls(h.gauges(&self.levels).len(), h.is_unfolded())
            }
            _ => {
                let grid = Grid::new(
                    self.tab,
                    self.settings.columns > 1,
                    self.tab == Tab::Agents && no_agents(&self.items()),
                );
                // A message has the room of the whole list.
                if self.unfolded().is_some() {
                    return grid;
                }
                match self.tab {
                    Tab::Notices | Tab::Tools | Tab::Day => grid.fit(self.count()),
                    _ => grid,
                }
            }
        }
    }

    /// The buttons under the launcher.
    fn tools(&self) -> Vec<Item> {
        let hub = self.hub.as_ref().filter(|_| self.tab == Tab::Tools);
        hub.map_or(vec![], Hub::tools)
    }

    /// The list goes on before, and after what is shown.
    fn more(&self, grid: &Grid) -> [bool; 2] {
        if self.unfolded().is_some() {
            return [false; 2];
        }
        let after = grid.scroll(self.first, 1, self.count()) > self.first;
        [self.first > 0, after]
    }

    fn scrolled(&self, steps: i32) -> usize {
        if let Some(Pane::Sites(sites)) = &self.pane {
            return sites.scrolled(steps);
        }
        if let Some(Pane::Agents(agents)) = &self.pane {
            return agents.scrolled(steps);
        }
        self.grid().scroll(self.first, steps, self.count())
    }

    fn hit(&self, x: f32, y: f32) -> Option<Hit> {
        self.place_at(x, y).filter(|h| match h {
            Hit::Media(_) => self.has_media(),
            Hit::Row(_) if self.unfolded().is_some() => true,
            Hit::Row(i) => self.first + i < self.count(),
            Hit::Volume(_) | Hit::Mute => self.volume().is_some(),
            Hit::Gauge(i, _) => self.gauge(*i).is_some(),
            Hit::Power(_) => self.hub.as_ref().and_then(Hub::powers).is_some(),
            // It would also empty what is not shown.
            Hit::Clear => self.count() > 0 && (self.tab != Tab::Clipboard || self.chip == 0),
            Hit::Phone => self.to_phone() && self.count() > 0,
            Hit::Style => self.pane.is_none(),
            _ => true,
        })
    }

    /// Loudness, 0 to 1, and whether it is off.
    fn volume(&self) -> Option<(f32, bool)> {
        let volume = self.levels.state.lock().unwrap().volume?;
        Some((f32::from(volume.percent.min(100)) / 100.0, volume.muted))
    }

    fn gauge(&self, i: usize) -> Option<(Act, f32)> {
        let hub = self.hub.as_ref()?;
        hub.gauges(&self.levels).into_iter().nth(i)
    }

    fn to_phone(&self) -> bool {
        self.hub.as_ref().is_some_and(Hub::phone_on)
    }

    /// What the chevron of a tile opens.
    fn group(&self, i: usize) -> Option<Group> {
        self.items().into_iter().nth(self.first + i)?.group
    }

    /// The bar that a button pressed there moves.
    fn slides(&self, x: f32, y: f32) -> bool {
        matches!(self.hit(x, y), Some(Hit::Volume(_) | Hit::Gauge(..)))
    }

    /// Moves the bar the button went down on. The pointer may since have left it.
    fn slide(&mut self, from: (f32, f32), to: (f32, f32)) -> bool {
        let (x, y) = self.card_point(to.0, to.1);
        match self.hit(from.0, from.1) {
            Some(Hit::Volume(_)) => {
                let bar = logic::VOLUME;
                self.set_level(Act::Volume, (x - bar.x) / bar.w);
            }
            Some(Hit::Gauge(i, _)) => {
                let r = logic::gauge_rect(i);
                if let Some((act, _)) = self.gauge(i) {
                    self.set_level(act, 1.0 - (y - r.y) / r.h);
                }
            }
            _ => return false,
        }
        true
    }

    fn set_level(&mut self, act: Act, to: f32) {
        // Otherwise moving the bar would change nothing one can hear.
        if act == Act::Volume && to > 0.0 && self.volume().is_some_and(|v| v.1) {
            self.levels.set_muted(false);
        }
        match act {
            // Also in a demo, which has no hub.
            Act::Volume => self
                .levels
                .set_volume((to.clamp(0.0, 1.0) * 100.0).round() as u8),
            act => self.act(act, to),
        }
    }

    /// Gives the wheel to what is under the pointer, then to the list. False when none of them
    /// could move that way.
    fn wheel_inside(&mut self, lines: i32) -> bool {
        if self.wheel_level(lines) || self.wheel_notices(lines) {
            return true;
        }
        if self.unfolded().is_some() {
            return false;
        }
        let first = self.scrolled(lines);
        std::mem::replace(&mut self.first, first) != first
    }

    /// The wheel over a bar moves it. False when it is for the list.
    fn wheel_level(&mut self, lines: i32) -> bool {
        let (act, level) = match self.hover {
            Some(Hit::Volume(_) | Hit::Mute) => match self.volume() {
                Some((level, _)) => (Act::Volume, level),
                None => return false,
            },
            Some(Hit::Gauge(i, _)) => match self.gauge(i) {
                Some(gauge) => gauge,
                None => return false,
            },
            _ => return false,
        };
        if lines != 0 {
            self.set_level(act, level - lines as f32 * 0.05);
        }
        true
    }

    /// A click on the open card, at this point of the input window.
    fn press(&mut self, hit: Hit, x: f32, y: f32) {
        match hit {
            // Between the music and the call that took its place.
            Hit::Tab(i) if self.tabs()[i] == Tab::Music && self.tab == Tab::Music => {
                self.over_call = !self.over_call;
            }
            Hit::Tab(i) => self.show(self.tabs()[i]),
            Hit::Settings => {
                self.set_open(false);
                self.open_settings();
            }
            Hit::Media(action) => self.media.send(action),
            Hit::Mute => {
                let muted = self.volume().is_some_and(|v| v.1);
                self.levels.set_muted(!muted);
            }
            Hit::Style => self.style_menu(),
            Hit::Row(i) => self.pick(i, self.card_point(x, y).0),
            Hit::Unfold(i) => {
                if let Some(group) = self.group(i) {
                    self.first = 0;
                    self.act(Act::Expand(group), 0.0);
                }
            }
            Hit::Page(next) => {
                let step = self.grid().step();
                self.first = self.scrolled(if next { step } else { -step });
            }
            Hit::Chip(i) => {
                self.chip = i;
                self.rewind();
            }
            Hit::Layout => {
                let columns = if self.settings.columns > 1 {
                    "one"
                } else {
                    "two"
                };
                self.keep(config::COLUMNS, columns.into());
                self.renew(false);
                self.rewind();
            }
            Hit::Clear if self.tab == Tab::Notices => {
                if let Some((n, _)) = &self.notices {
                    let all: Vec<u32> =
                        (n.state.lock().unwrap().list.iter().map(|n| n.id)).collect();
                    all.into_iter().for_each(|id| n.remove(id));
                }
            }
            Hit::Clear => self.edit_copies(clipboard::Action::Clear),
            Hit::Phone => {
                let files = self.shelf.as_ref().map_or(&[][..], Shelf::items);
                if let Some(h) = &self.hub {
                    let files = files.iter().filter(|p| p.is_file());
                    files.for_each(|p| h.send_to_phone(p.clone()));
                }
            }
            Hit::Quick(i) => {
                if let Some(act) = self.hub.as_ref().and_then(|h| h.quick(i)) {
                    self.act(act, 0.0);
                }
            }
            Hit::Slot(i) => {
                if let Some(act) = self.hub.as_ref().map(|h| h.slot(i)) {
                    self.act(act, 0.0);
                }
            }
            Hit::Tool(i) => {
                if let Some(tool) = self.tools().into_iter().nth(i) {
                    self.first = 0;
                    self.act(tool.act, 0.0);
                }
            }
            Hit::Power(i) => {
                let modes = self.hub.as_ref().and_then(Hub::powers);
                if let Some(modes) = modes {
                    self.act(Act::Power(modes[i].0), 0.0);
                }
            }
            Hit::Pane(..) => {
                if let Some(act) = self.pane_act(Some(hit)) {
                    self.press_pane(act);
                }
            }
            // A bar is moved before this.
            Hit::Volume(_) | Hit::Gauge(..) => {}
        }
        self.dirty = true;
    }

    /// How the music is drawn.
    fn style_menu(&mut self) {
        let t = &self.texts;
        let now = self.settings.music;
        let french = french();
        let name = |fr: &str, en: &str| String::from(if french { fr } else { en });
        let bars = music::BARS.iter().enumerate();
        let bars = bars.map(|(i, b)| Choice::act(10 + i, name(b.2, b.3)).on(b.0 == now.bar));
        let visuals = music::VISUALS.iter().enumerate();
        let visuals =
            visuals.map(|(i, v)| Choice::act(20 + i, name(v.2, v.3)).on(v.0 == now.visual));
        let items = [
            Choice::sub(t.bar, bars.collect()).icon(icons::SLIDERS_HORIZONTAL),
            Choice::sub(t.visual, visuals.collect()).icon(icons::AUDIO_LINES),
            (Choice::act(1, t.cover_color).icon(icons::PALETTE)).on(now.cover_color),
        ];
        match self.popup(&items) {
            1 => self.keep(config::COVER_COLOR, Json::Bool(!now.cover_color)),
            n @ 10..20 => self.keep(config::BAR, music::BARS[n - 10].1.into()),
            n @ 20.. => self.keep(config::VISUAL, music::VISUALS[n - 20].1.into()),
            _ => return,
        }
        self.renew(false);
    }

    fn show(&mut self, tab: Tab) {
        self.tab = tab;
        self.show_modules();
        self.rewind();
        self.hover = None;
        self.dirty = true;
    }

    /// Tells the modules which tab is seen: they only work for that one.
    fn show_modules(&mut self) {
        let tab = (self.spring.target > 0.0).then_some(self.tab);
        let home = self.settings.home;
        if let Some(h) = &mut self.hub {
            h.home_quiet = home.button == Button::Quiet;
            h.show(tab);
        }
        if let Some(b) = &mut self.board {
            let load = home.squares.contains(&Square::Load);
            b.show(tab == Some(Tab::Board), load);
        }
        self.devices = None;
        self.refresh_pane();
    }

    /// A call goes on in an app of the PC.
    fn in_call(&self) -> bool {
        self.hub.as_ref().is_some_and(|h| h.in_call().1)
    }

    /// Opens on a call that rings, and closes after it.
    fn follow_ring(&mut self) {
        let rings = self.hub.as_ref().is_some_and(|h| h.in_call().0);
        if rings == std::mem::replace(&mut self.ringing, rings) {
            return;
        }
        if rings && !self.hidden && self.cover != Cover::Line {
            self.pending = None;
            self.set_open(true);
        } else if !rings && self.hover.is_none() {
            self.pending = Some((false, Instant::now() + CLOSE_DELAY));
        }
    }

    fn refresh_pane(&mut self) {
        if self.tab == Tab::Board {
            let cells = self.settings.home.squares.map(|s| self.cell(s));
            let center = self.center();
            let board = self.board.as_mut();
            self.pane = board.map(|b| Pane::Board(b.view(cells, center)));
            return;
        }
        let hub = self.hub.as_ref();
        let open = self.spring.target > 0.0;
        let place = open && self.tab == Tab::Music && !self.over_call;
        let call = hub.and_then(|h| h.call_pane(place));
        if let Some(h) = hub {
            h.see_call(matches!(call, Some(Pane::InCall(_))));
        }
        if call.is_some() {
            self.pane = call;
            return;
        }
        self.pane = match self.tab {
            Tab::Sites => hub.map(|h| Pane::Sites(h.sites_view(self.first))),
            Tab::Phone => hub.map(|h| Pane::Phone(h.phone_view())),
            Tab::Calls => hub.map(|h| Pane::Calls(h.calls_view(self.devices, &self.levels))),
            Tab::Agents => hub
                .and_then(|h| h.agents_view(self.first, self.look.still))
                .map(Pane::Agents),
            _ => None,
        };
    }

    /// What a square of the home shows now.
    fn cell(&self, square: Square) -> Cell {
        let Some((icon, tab)) = panes::peeked(square) else {
            return match square {
                Square::Focus => Cell::Focus,
                Square::Weather => Cell::Weather,
                Square::Load => Cell::Load,
                _ => Cell::Date,
            };
        };
        let t = &self.texts;
        let french = french();
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let of = |n: Note| (0, n.title.to_string(), n.hint.to_string());
        let mut playing = None;
        let (count, text, sub) = match square {
            Square::Music => match &*self.media.track.lock().unwrap() {
                Some(track) => {
                    playing = Some(track.playing);
                    (0, track.title.clone(), track.artist.clone())
                }
                None => of(t.nothing),
            },
            Square::Alerts => {
                let list = self.with_notices(|p, list| (list.len(), p.shown(list)));
                match list.and_then(|(n, piles)| Some((n, piles.into_iter().next()?.notice))) {
                    Some((n, last)) => {
                        let text = [&*last.app, &*last.title].into_iter();
                        let text = text.filter(|t| !t.is_empty()).collect::<Vec<_>>();
                        (n, text.join(" · "), last.body)
                    }
                    None => of(self.notices_note()),
                }
            }
            Square::Agents => (self.hub.as_ref().and_then(Hub::agents_glance))
                .unwrap_or_else(|| (0, say("Aucun agent", "No agent").into(), String::new())),
            Square::Day => {
                let hub = self.hub.as_ref();
                let items = hub.map_or(vec![], |h| h.items(tab, &self.levels));
                let find = |wanted: fn(&Item) -> bool| {
                    items.iter().find(|i| wanted(i)).map(|i| i.text.clone())
                };
                let event = find(|i| matches!(i.act, Act::Nothing | Act::Show(_)));
                let reminder = find(|i| matches!(i.act, Act::Extra(Do::Done(_))));
                let nothing = || say("Rien de prévu", "Nothing planned").into();
                (
                    0,
                    event.unwrap_or_else(nothing),
                    reminder.unwrap_or_default(),
                )
            }
            Square::Copies => {
                let history = self.clipboard.as_ref().map(|c| c.history.lock().unwrap());
                let entries = history.as_ref().map_or(&[][..], |h| &h.entries);
                match entries.first().map(|e| self.copy_row(e)) {
                    Some(row) if row.text.is_empty() => (entries.len(), row.badge, row.sub),
                    Some(row) => (entries.len(), row.text, row.sub),
                    None => of(t.no_copies),
                }
            }
            _ => {
                let files = self.shelf.as_ref().map_or(&[][..], Shelf::items);
                match files.last() {
                    Some(f) => (files.len(), file_name(f), String::new()),
                    None => of(t.no_files),
                }
            }
        };
        Cell::Tab(Peek {
            icon,
            name: t.tabs[tab as usize],
            count,
            text: logic::one_line(&text),
            sub: logic::one_line(&sub),
            playing,
            tab,
        })
    }

    /// The button in the middle of the home.
    fn center(&self) -> Center {
        let hub = self.hub.as_ref();
        let off = |icon, act| (icon, false, act);
        let act = |act| PaneAct::Hub(act);
        let (icon, on, act) = match self.settings.home.button {
            Button::Reminder => off(icons::ALARM_CLOCK, act(Act::Extra(Do::NewReminder))),
            Button::Alerts => {
                let some = self.with_notices(|_, list| !list.is_empty()) == Some(true);
                let icon = if some { icons::BELL_RING } else { icons::BELL };
                off(icon, PaneAct::Open(Tab::Notices))
            }
            Button::Mic => match hub.and_then(Hub::mic_off) {
                Some(true) => (icons::MIC_OFF, true, act(Act::Mic)),
                _ => off(icons::MIC, act(Act::Mic)),
            },
            Button::Mute => match self.volume() {
                Some((_, true)) => (icons::VOLUME_X, true, act(Act::MuteSound(false))),
                _ => off(icons::VOLUME_2, act(Act::MuteSound(true))),
            },
            Button::Play if self.plays() => off(icons::PAUSE, PaneAct::Play),
            Button::Play => off(icons::PLAY, PaneAct::Play),
            Button::Focus => {
                let on = self.board.as_ref().is_some_and(Board::counts);
                (icons::TIMER, on, PaneAct::Focus(FocusAct::Toggle))
            }
            Button::Quiet => match hub.and_then(Hub::quiet) {
                Some(true) => (icons::BELL_OFF, true, act(Act::Quiet(false))),
                _ => off(icons::MOON, act(Act::Quiet(true))),
            },
            Button::Screenshot => off(icons::CAMERA, act(Act::Screenshot)),
            Button::Snip => off(icons::SCISSORS, act(Act::Snip)),
            Button::Film => {
                let on = hub.is_some_and(Hub::filming);
                let icon = if on { icons::SQUARE } else { icons::VIDEO };
                (icon, on, act(Act::Film(false, false)))
            }
            Button::Color => off(icons::PIPETTE, act(Act::Color)),
            Button::Lock => off(icons::LOCK, PaneAct::Lock),
        };
        Center { icon, on, act }
    }

    /// What is there in the tab that `panes` draws.
    fn pane_act(&self, hit: Option<Hit>) -> Option<PaneAct> {
        match (&self.pane, hit) {
            (Some(pane), Some(Hit::Pane(x, y))) => pane.hit(logic::CARD_W, x, y),
            _ => None,
        }
    }

    fn press_pane(&mut self, act: PaneAct) {
        match act {
            PaneAct::Hub(act) => self.act(act, 0.0),
            PaneAct::Focus(act) => {
                if let Some(b) = &mut self.board {
                    b.act(act);
                }
            }
            PaneAct::Open(tab) => self.show(tab),
            PaneAct::Play => self.media.send(logic::Action::PlayPause),
            PaneAct::Lock => {
                self.set_open(false);
                if let Err(e) = unsafe { LockWorkStation() } {
                    crate::log(&format!("lock: {e}"));
                }
            }
            PaneAct::Pick(side) => {
                self.devices = (self.devices != Some(side)).then_some(side);
            }
            PaneAct::City => {
                let (tell, wake) = (self.tell.clone(), wake(self.view));
                panes::ask_city(french(), move |city| {
                    let _ = tell.send(News::City(city));
                    wake();
                });
            }
        }
    }

    /// The end of a round of the focus timer, or of its pause.
    fn ring(&mut self) {
        let Some(words) = (self.board.as_mut()).and_then(|b| b.rings().then(|| b.focus_words()))
        else {
            return;
        };
        let flags = SND_ALIAS | SND_ASYNC;
        let _ = unsafe { PlaySoundW(w!("Notification.Reminder"), None, flags) };
        let text = words.into();
        self.flash = Some((Flash { text, level: None }, Instant::now() + NOTICE));
        self.place_input();
        self.dirty = true;
    }

    /// Back to the first line; lyrics then find the current one again.
    fn rewind(&mut self) {
        self.first = 0;
        self.wheel = 0;
        self.sung = None;
        self.reading_until = Instant::now();
        self.piles = Piles::default();
    }

    fn items(&self) -> Vec<Item> {
        let hub = self.hub.as_ref();
        hub.map_or(vec![], |h| h.items(self.tab, &self.levels))
    }

    /// What a visible line does, for the tabs of the hub.
    fn item(&self, i: usize) -> Option<Act> {
        self.items().into_iter().nth(self.first + i).map(|i| i.act)
    }

    fn act(&mut self, act: Act, at: f32) {
        if let Act::Connect(agent) = act {
            let codex = agent == "codex";
            let done = self.connect_agent(codex, true);
            let good = self.texts.connected[usize::from(codex)];
            return self.say(done.map_or_else(|e| e.label(french()), |()| good).into());
        }
        if let Act::CopyText(text) = act {
            self.edit_copies(clipboard::Action::Copy(text));
            self.say(self.texts.copied.into());
            return;
        }
        if let Act::Paste = act {
            if let Some(c) = &self.clipboard {
                let (tell, wake) = (self.tell.clone(), wake(self.view));
                paste::open(c.clone(), french(), move |text| {
                    let _ = tell.send(News::Hub(hub::News::Say(text.into())));
                    wake();
                });
            }
            return;
        }
        if matches!(act, Act::Screenshot | Act::Snip | Act::Color) {
            // Out of the picture, for real once the screen was composed again.
            let before = self.hidden;
            self.capturing.get_or_insert(before);
            self.hide(true);
            let _ = unsafe { DwmFlush() };
        }
        let hub = self.hub.as_mut();
        if let Some(text) = hub.and_then(|h| h.act(act, at, &self.levels)) {
            self.say(text);
        }
        self.dirty = true;
    }

    fn act_menu(&mut self, act: Option<Act>) {
        let (Some(h), Some(act)) = (&self.hub, act) else {
            return;
        };
        let mut choices = h.menu(&act);
        if choices.is_empty() {
            return;
        }
        let lines = choices.iter().enumerate();
        let lines = lines.map(|(i, c)| Choice::act(i + 1, c.0.clone()).icon(hub::icon(&c.1)));
        let choice = self.popup(&lines.collect::<Vec<_>>());
        if choice > 0 {
            self.act(choices.swap_remove(choice - 1).1, 0.0);
        }
    }

    /// Lets the user choose an app of the Start menu for a place, or a file.
    fn app_menu(&self, place: usize, apps: Vec<launcher::Slot>) {
        let (tell, wake) = (self.tell.clone(), wake(self.view));
        let french = french();
        pick_app::open(place, apps, french, move |choice| {
            let done = move |slot| {
                let _ = tell.send(News::Hub(hub::News::Place(place, slot)));
                wake();
            };
            match choice {
                pick_app::Choice::App(slot) => done(slot),
                pick_app::Choice::File => launcher::browse(false, french, move |slot| {
                    if let Some(slot) = slot {
                        done(slot);
                    }
                }),
            }
        });
    }

    /// The login code in sight in the closed island.
    fn code(&self) -> Option<&str> {
        let (code, end) = self.code.as_ref()?;
        // Something else may have taken its place.
        (self.flash.as_ref()?.1 == *end).then_some(code)
    }

    fn copy_code(&mut self, code: String) {
        self.edit_copies(clipboard::Action::CopySecret(code));
        self.say(self.texts.copied.into());
        self.place_input();
        self.dirty = true;
    }

    /// Says something in the closed island. The open card would cover it.
    fn say(&mut self, text: String) {
        self.pending = Some((false, Instant::now()));
        let time = if text.chars().count() > 22 {
            NOTICE
        } else {
            FLASH
        };
        self.flash = Some((Flash { text, level: None }, Instant::now() + time));
    }

    fn hear(&mut self, news: hub::News) {
        match news {
            // Meant for the field that waits for a shortcut.
            hub::News::Press(action)
                if self.window.is_some() && (action != "paste" || in_front()) => {}
            hub::News::Press(action) => {
                if let Some(act) = self.hub.as_ref().map(|h| h.press(action)) {
                    self.act(act, 0.0);
                }
            }
            hub::News::Capture(event) => {
                if let Some(hidden) = self.capturing.take() {
                    self.hide(hidden);
                }
                if let Some(text) = self.hub.as_ref().and_then(|h| h.captured(event)) {
                    self.say(text);
                }
            }
            hub::News::Place(i, slot) => {
                if let Some(text) = self.hub.as_ref().and_then(|h| h.place(i, Some(slot))) {
                    self.say(text);
                }
            }
            hub::News::Apps(i, apps) => self.app_menu(i, apps),
            hub::News::Say(text) => self.say(text),
            hub::News::ChatClosed => {
                self.keep(config::CHAT, Json::Bool(false));
                self.renew(false);
            }
            hub::News::Phone(event) => {
                if let phone::Event::File { path, .. } = &event {
                    self.shelve(vec![path.clone()]);
                }
                if let Some(text) = self.hub.as_ref().and_then(|h| h.phoned(event)) {
                    self.say(logic::one_line(&text));
                }
            }
            hub::News::Extra(what) => self.act(Act::Extra(what), 0.0),
            hub::News::Changed => {
                if let Some(h) = &self.hub {
                    h.agenda_changed();
                }
            }
        }
    }

    /// Lines in the open list.
    fn count(&self) -> usize {
        match self.tab {
            Tab::Music => 0,
            Tab::Lyrics => match self.lyrics.as_ref().map(Lyrics::state) {
                Some(lyrics::State::Synced(l)) => l.len(),
                Some(lyrics::State::Plain(l)) => l.len() + 1,
                _ => 0,
            },
            Tab::Clipboard => self.clipboard.as_ref().map_or(0, |c| {
                let history = c.history.lock().unwrap();
                match self.chip {
                    KEPT => history.snippets.len(),
                    _ => history.of_kind(self.kind()).count(),
                }
            }),
            // With the line that takes them all.
            Tab::Shelf => match self.shelf.as_ref().map_or(0, |s| s.items().len()) {
                n @ ..2 => n,
                n => n + 1,
            },
            Tab::Notices => self
                .with_notices(|p, list| p.shown(list).len())
                .unwrap_or(0),
            Tab::Day | Tab::Controls | Tab::Tools | Tab::Agents => self.items().len(),
            Tab::Sites | Tab::Board | Tab::Phone | Tab::Calls => 0,
        }
    }

    fn kind(&self) -> Option<Kind> {
        KINDS.get(self.chip).copied().flatten()
    }

    /// What to say when there is no notification.
    fn notices_note(&self) -> Note {
        let t = &self.texts;
        let Some((n, _)) = &self.notices else {
            return t.ask_notices;
        };
        match n.state.lock().unwrap().access {
            Access::Allowed | Access::AllowedWithoutEvents(_) => t.no_notices,
            Access::Undecided => t.loading_notices,
            Access::Denied | Access::Unavailable(_) => t.notices_refused,
        }
    }

    /// The visible lines of the open list, and what to say when there are none.
    fn rows(&self, track: Option<&Track>, shown: usize) -> (Vec<Row>, Note) {
        let row = |text: String, bright: bool| Row {
            text,
            bright,
            ..Default::default()
        };
        let t = &self.texts;
        let say = |title| (vec![], note(title, ""));
        match self.tab {
            Tab::Day | Tab::Controls | Tab::Tools | Tab::Agents => {
                let items = self.items();
                let empty = if self.tab == Tab::Agents && no_agents(&items) {
                    t.no_agents
                } else {
                    Note::default()
                };
                let rows = items.into_iter().skip(self.first).take(shown);
                (rows.map(item_row).collect(), empty)
            }
            Tab::Music | Tab::Sites | Tab::Board | Tab::Phone | Tab::Calls => (vec![], t.nothing),
            Tab::Lyrics => {
                let Some(l) = &self.lyrics else {
                    return (vec![], t.nothing);
                };
                match l.state() {
                    lyrics::State::Synced(lines) => {
                        let now = track.and_then(|t| lyrics::current_line(&lines, t.position()));
                        let rows = lines.iter().enumerate().skip(self.first).take(shown);
                        let rows = rows.map(|(i, l)| row(l.text.clone(), Some(i) == now));
                        (rows.collect(), t.nothing)
                    }
                    lyrics::State::Plain(lines) => {
                        let head = std::iter::once(row(t.untimed.into(), true));
                        let lines = lines.iter().map(|l| row(l.clone(), false));
                        let rows = head.chain(lines).skip(self.first).take(shown);
                        (rows.collect(), t.nothing)
                    }
                    lyrics::State::Idle => (vec![], t.nothing),
                    lyrics::State::Loading => say(t.loading),
                    lyrics::State::Instrumental => say(t.instrumental),
                    lyrics::State::NotFound => say(t.no_lyrics),
                    lyrics::State::Failed => say(t.lyrics_failed),
                }
            }
            Tab::Clipboard => {
                let Some(c) = &self.clipboard else {
                    return (vec![], t.no_copies);
                };
                let history = c.history.lock().unwrap();
                if self.chip == KEPT {
                    let kept = history.snippets.iter().skip(self.first).take(shown);
                    let rows = kept.map(|s| Row {
                        icon: icons::PIN,
                        badge: s.name.clone(),
                        sub: format!("{} {}", s.text.chars().count(), t.signs),
                        ..row(preview(&s.text), true)
                    });
                    return (rows.collect(), t.no_kept);
                }
                let current = history.entries.first().map(|e| e.id);
                let rows = history.of_kind(self.kind()).skip(self.first).take(shown);
                let rows = rows.map(|e| Row {
                    marked: current == Some(e.id),
                    ..self.copy_row(e)
                });
                let empty = if history.entries.is_empty() {
                    t.no_copies
                } else {
                    t.no_kind
                };
                (rows.collect(), empty)
            }
            Tab::Shelf => {
                let items = self.shelf.as_ref().map_or(&[][..], Shelf::items);
                let all = (items.len() > 1).then(|| Row {
                    icon: icons::FILES,
                    sub: format!("{} {}", items.len(), t.files),
                    ..row(t.take_all.into(), true)
                });
                let rows = items.iter().map(|p| {
                    let kind = p.extension().unwrap_or_default().to_string_lossy();
                    Row {
                        icon: icons::FILE,
                        sub: kind.to_uppercase(),
                        picture: self.picture(p, || Source::File(p.clone())),
                        ..row(file_name(p), true)
                    }
                });
                let rows = all.into_iter().chain(rows).skip(self.first).take(shown);
                (rows.collect(), t.no_files)
            }
            Tab::Notices => {
                let note = self.notices_note();
                if let Some(s) = self.unfolded() {
                    let mut head = self.notice_row(&s);
                    head.sub = head.text;
                    head.text = logic::one_line(&format!("‹ {}", s.notice.app));
                    return (vec![head], note);
                }
                let list = self.with_notices(|p, list| p.shown(list));
                let list = list.unwrap_or_default().into_iter();
                let rows = list.skip(self.first).take(shown);
                (rows.map(|s| self.notice_row(&s)).collect(), note)
            }
        }
    }

    fn copy_row(&self, e: &clipboard::Entry) -> Row {
        let t = &self.texts;
        let signs = |s: &str| format!("{} {}", s.chars().count(), t.signs);
        let (icon, name, text, sub) = match &e.content {
            Content::Text(s) => (icons::TYPE, 0, preview(s), signs(s)),
            Content::Link(s) => (icons::LINK, 1, preview(s), signs(s)),
            Content::Image(png) => {
                let size = logic::png_size(png).map(|(w, h)| format!("{w} × {h}"));
                (icons::IMAGE, 2, String::new(), size.unwrap_or_default())
            }
            Content::Files(f) => {
                let names = f.iter().take(6).map(|p| file_name(p.as_ref()));
                let text = names.collect::<Vec<_>>().join("\n");
                (icons::FILES, 3, text, format!("{} {}", f.len(), t.files))
            }
        };
        let picture = match &e.content {
            Content::Image(png) => {
                let thumb = self.thumbs.get(e.id, || Source::Image(png.clone()));
                thumb.map(|t| (e.id, t))
            }
            _ => None,
        };
        let aside = match e.time {
            0 => String::new(),
            time => alerts::time(time, when::now(), false, when::offset, french()),
        };
        Row {
            text,
            sub,
            icon,
            picture,
            aside,
            badge: t.copies[name].into(),
            bright: true,
            pinned: e.pinned,
            ..Default::default()
        }
    }

    /// A small picture of something else than a copy, known by its name.
    fn picture(&self, name: impl std::hash::Hash, source: impl FnOnce() -> Source) -> Picture {
        use std::hash::{DefaultHasher, Hasher};
        let mut hash = DefaultHasher::new();
        name.hash(&mut hash);
        // Copies count from 0: they never get there.
        let key = hash.finish() | 1 << 63;
        self.thumbs.get(key, source).map(|t| (key, t))
    }

    /// A click on a line, `x` from the left of the card.
    fn pick(&mut self, i: usize, x: f32) {
        if let Some(act) = self.item(i) {
            if matches!(act, Act::Expand(g) if g != Group::Captures) {
                self.first = 0;
            }
            let bar = logic::level_rect(self.grid().cell(i));
            // Beside the bar, a click must not change what it shows.
            let on_bar = x >= bar.x - 6.0;
            if on_bar || !matches!(act, Act::Volume | Act::Brightness | Act::Strength) {
                self.act(act, (x - bar.x) / bar.w);
            }
            return;
        }
        let i = self.first + i;
        match self.tab {
            Tab::Clipboard if self.chip == KEPT => {
                if let Some(name) = self.kept(i) {
                    self.edit_copies(clipboard::Action::CopySnippet(name));
                    self.say(self.texts.copied.into());
                }
            }
            Tab::Clipboard => {
                if let Some(id) = self.copy_id(i) {
                    self.edit_copies(clipboard::Action::Restore(id.0));
                    self.first = 0;
                }
            }
            Tab::Lyrics => {
                let duration = self
                    .media
                    .track
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map_or(0.0, |t| t.duration);
                if let Some(lyrics::State::Synced(l)) = self.lyrics.as_ref().map(Lyrics::state)
                    && let Some(line) = l.get(i)
                    && duration > 0.0
                {
                    let to = (line.start / duration).min(1.0) as f32;
                    self.media.send(logic::Action::Seek(to));
                }
            }
            Tab::Notices => self.pick_notice(i - self.first),
            _ => {}
        }
    }

    /// Name of a kept text, by its place.
    fn kept(&self, i: usize) -> Option<String> {
        let history = self.clipboard.as_ref()?.history.lock().unwrap();
        history.snippets.get(i).map(|s| s.name.clone())
    }

    /// Id and pin of a copy, by its place in the history.
    fn copy_id(&self, i: usize) -> Option<(u64, bool)> {
        let history = self.clipboard.as_ref()?.history.lock().unwrap();
        history
            .of_kind(self.kind())
            .nth(i)
            .map(|e| (e.id, e.pinned))
    }

    fn edit_copies(&self, action: clipboard::Action) {
        if let Some(c) = &self.clipboard {
            c.send(action);
        }
    }

    fn shelve(&mut self, paths: Vec<PathBuf>) {
        if let Some(shelf) = &mut self.shelf
            && let Err(e) = shelf.add(paths)
        {
            crate::log(&format!("shelf: {e}"));
        }
        self.dirty = true;
    }

    /// The file of a line, or all of them for the first one, which only several files have.
    fn files(&self, i: usize) -> Vec<PathBuf> {
        let items = self.shelf.as_ref().map_or(&[][..], Shelf::items);
        match self.first + i {
            0 => items.to_vec(),
            i => items.get(i - 1).cloned().into_iter().collect(),
        }
    }

    fn drag_file(&mut self, i: usize) {
        if self.tab != Tab::Shelf {
            return;
        }
        let paths = self.files(i);
        if paths.is_empty() {
            return;
        }
        let _ = unsafe { ReleaseCapture() };
        let done = shelf::drag_out(self.input, &paths);
        track_leave(self.input);
        // The target may have moved the file away.
        if let Some(shelf) = &mut self.shelf {
            let _ = shelf.prune();
        }
        self.pending = Some((false, Instant::now() + CLOSE_DELAY));
        self.dirty = true;
        if let Err(e) = done {
            crate::log(&format!("drag: {e}"));
            self.say(self.texts.not_taken.into());
        }
    }

    fn show_notices(&mut self) {
        self.keep(config::NOTICES, Json::Bool(true));
        self.renew(false);
        self.rewind();
    }

    fn keep(&mut self, id: &str, value: Json) {
        self.config.set(id, value);
        if let Err(e) = self.config.save() {
            crate::log(&format!("settings: {}", e.text(false)));
        }
    }

    /// The settings may have changed: does what follows from it. `live` while a slider moves.
    fn renew(&mut self, live: bool) {
        let old = std::mem::replace(&mut self.settings, Settings::read(&self.config));
        if old.music_apps != self.settings.music_apps {
            self.media.set_filter(self.settings.music_apps.clone());
        }
        let (old, new) = (&old.island, &self.settings.island);
        let moved =
            old.open_size != new.open_size || old.side != new.side || old.screen != new.screen;
        if live && moved {
            // Too slow to follow the slider: once it is released.
            self.settings.island = old.clone();
            return;
        }
        let card = needs_card(&old.look) != needs_card(&new.look);
        self.set_theme();
        self.set_still();
        self.set_rest();
        if self.capturing.is_none() {
            self.choose_cover();
        }
        self.hide_from_captures();
        if !self.glass()
            && let Some(r) = &mut self.renderer
        {
            r.stop_capture();
        }
        if moved || card {
            EVENTS.with_borrow_mut(|q| q.push(Event::Screen));
        }
        self.start_optional();
        if !self.tabs().contains(&self.tab) {
            self.show(logic::opening(&self.tabs(), None, false));
        }
        self.place_input();
        self.look_at = Some(Instant::now());
        self.dirty = true;
        self.refresh_window();
    }

    fn sections(&self) -> Vec<Section> {
        let french = french();
        let screens: Vec<_> = (wallpaper::displays().into_iter())
            .map(|d| {
                let name = wallpaper::texts(french).screen;
                (d.id, format!("{name} {}", d.number))
            })
            .collect();
        let mut all = self.config.sections(french, &screens);
        if let Some(h) = &self.hub {
            all.extend(h.sections());
        }
        all.insert(0, startup::section(french));
        // The last one of its page.
        all.push(install::section(french));
        all
    }

    fn open_settings(&mut self) {
        if let Some(w) = &self.window {
            return w.front();
        }
        let (tell, wake) = (self.tell.clone(), wake(self.view));
        let opened = Window::open(french(), self.sections(), move |event| {
            let _ = tell.send(News::Settings(event));
            wake();
        });
        match opened {
            Ok(w) => self.window = Some(w),
            Err(e) => crate::log(&format!("settings window: {e}")),
        }
    }

    fn refresh_window(&self) {
        if let Some(w) = &self.window {
            w.update(self.sections());
        }
    }

    /// Connected, its messages show: that is what it is for.
    fn connect_agent(&mut self, codex: bool, on: bool) -> std::result::Result<(), agents::Refused> {
        if codex {
            agents::connect_codex(on)?;
        } else {
            agents::connect(on)?;
        }
        if on && !self.config.bool(config::AGENTS, false) {
            let _ = self.config.apply(&settings::Change {
                id: config::AGENTS.into(),
                value: Json::Bool(true),
                ..Default::default()
            });
            self.renew(false);
        }
        self.dirty = true;
        Ok(())
    }

    fn change(&mut self, change: settings::Change) {
        if change.id == hub::CLAUDE || change.id == hub::CODEX {
            let on = change.value == Json::Bool(true);
            let done = self.connect_agent(change.id == hub::CODEX, on);
            self.refresh_window();
            if let (Some(w), Err(e)) = (&self.window, done) {
                w.fail(&change.id, e.label(french()));
            }
            return;
        }
        if change.id == hub::LIMITS {
            let done = agents::connect_limits(change.value == Json::Bool(true));
            self.refresh_window();
            if let (Some(w), Err(e)) = (&self.window, done) {
                w.fail(&change.id, e.label(french()));
            }
            return;
        }
        if let (Some(agent), Some(c)) = (change.id.strip_prefix(hub::SETUP), &self.clipboard) {
            agents::copy_setup(agent, c);
            return;
        }
        if change.id == startup::ID {
            let done = startup::set(change.value == Json::Bool(true));
            self.refresh_window();
            if let Some(w) = self.window.as_ref().filter(|_| !done) {
                let refused = if french() {
                    "Windows a refusé."
                } else {
                    "Windows refused."
                };
                w.fail(&change.id, refused);
            }
            return;
        }
        if change.id == install::ID {
            if let Err(e) = install::open_uninstaller() {
                crate::log(&format!("uninstall: {e}"));
                let failed = if french() {
                    "Le désinstalleur ne s'est pas ouvert. Passe par les applications installées de Windows."
                } else {
                    "The uninstaller did not open. Use the installed apps of Windows."
                };
                if let Some(w) = &self.window {
                    w.fail(&change.id, failed);
                }
            }
            return;
        }
        if change.id == config::DIAGNOSTIC {
            match diagnostic::write() {
                // Explorer can be slow to open.
                Ok(path) => launcher::on_shell_thread(move || start::show_in_folder(&path)),
                Err(e) => {
                    crate::log(&format!("diagnostic: {e}"));
                    if let Some(w) = &self.window {
                        w.fail(&change.id, diagnostic::failed(french()));
                    }
                }
            }
            return;
        }
        let of_hub = self.hub.as_mut().and_then(|h| h.change(&change));
        let problem = match of_hub {
            Some(problem) => {
                self.refresh_window();
                problem
            }
            None => {
                let done = self.config.apply(&change);
                self.renew(change.live);
                done.err().map(|p| p.text(french()).into())
            }
        };
        if let (Some(w), Some(problem)) = (&self.window, problem) {
            w.fail(&change.id, &problem);
        }
    }

    /// A profile may belong to the app that just came to the front.
    fn follow_profile(&mut self) {
        if self.config.follows_apps()
            && !in_front()
            && let Some((app, _)) = widgets::active_app()
            && self.config.set_front(&format!("{app}.exe"))
        {
            self.renew(false);
        }
    }

    fn refresh_notices(&self) {
        if let Some((n, _)) = &self.notices {
            n.refresh();
        }
    }

    fn with_notices<T>(
        &self,
        f: impl FnOnce(&Piles, &[notifications::Notification]) -> T,
    ) -> Option<T> {
        let (n, _) = self.notices.as_ref()?;
        Some(f(&self.piles, &n.state.lock().unwrap().list))
    }

    /// The notification whose message is unfolded in the open tab.
    fn unfolded(&self) -> Option<Shown> {
        if self.tab != Tab::Notices {
            return None;
        }
        self.with_notices(|p, list| p.unfolded(list)).flatten()
    }

    /// The notification of a visible line. Unfolded, one has all the lines.
    fn notice(&self, i: usize) -> Option<Shown> {
        self.unfolded().or_else(|| {
            let shown = self.with_notices(|p, list| p.shown(list))?;
            shown.into_iter().nth(self.first + i)
        })
    }

    fn notice_row(&self, s: &Shown) -> Row {
        let n = &s.notice;
        let picture = (!n.app_id.is_empty())
            .then(|| self.picture(&n.app_id, || Source::App(n.app_id.clone())))
            .flatten();
        let came = when::from_windows_time(n.time);
        let ago = self.settings.ago;
        let text = [&*n.app, &*n.title].into_iter().filter(|t| !t.is_empty());
        Row {
            text: logic::one_line(&text.collect::<Vec<_>>().join(" · ")),
            sub: logic::one_line(&n.body),
            icon: icons::BELL,
            bright: true,
            picture,
            aside: alerts::time(came, when::now(), ago, when::offset, french()),
            badge: s.place(),
            ..Default::default()
        }
    }

    /// A click unfolds a message. Then its first line folds it, and the message opens the app.
    fn pick_notice(&mut self, i: usize) {
        let Some(s) = self.notice(i) else {
            return;
        };
        if self.unfolded().is_none() {
            self.piles.unfold(s.notice.id);
        } else if i == 0 {
            self.piles.fold();
        } else {
            launch(&s.notice.app_id);
        }
        self.dirty = true;
    }

    /// The wheel moves in the message, then in the pile of its app. False at the end of both.
    fn wheel_notices(&mut self, lines: i32) -> bool {
        let unfolded = self.unfolded().is_some();
        let i = match self.hover {
            Some(Hit::Row(i)) => i,
            _ if unfolded => 0,
            _ => return false,
        };
        if self.tab != Tab::Notices || lines == 0 {
            return false;
        }
        let Some(s) = self.notice(i) else {
            return false;
        };
        if unfolded {
            let (text, title) = s.text();
            let all = self.renderer.as_ref().map_or(0, |r| r.lines(&text, title));
            let last = all.saturating_sub(logic::MESSAGE_LINES);
            let to = (self.piles.line.saturating_add_signed(lines as isize)).min(last);
            if to != self.piles.line {
                self.piles.line = to;
                return true;
            }
        }
        let Some((n, _)) = &self.notices else {
            return false;
        };
        let state = n.state.lock().unwrap();
        self.piles.turn(&state.list, s.notice.id, lines > 0)
    }

    /// Takes the Delete key only while the pointer is on a notification: the app in front keeps
    /// the keyboard, and every other key.
    fn hold_delete(&mut self) {
        let hold = self.tab == Tab::Notices
            && self.spring.target > 0.0
            && matches!(self.hover, Some(Hit::Row(i)) if self.notice(i).is_some());
        if hold == self.deleting {
            return;
        }
        self.deleting = hold;
        unsafe {
            // Refused when another app has it: the menu still removes.
            let _ = if hold {
                RegisterHotKey(Some(self.input), 1, MOD_NOREPEAT, VK_DELETE.0.into())
            } else {
                UnregisterHotKey(Some(self.input), 1)
            };
        }
    }

    /// Starts or stops the modules the user turns on.
    fn start_optional(&mut self) {
        let wake = wake(self.view);
        if let Some(h) = &mut self.hub {
            let s = &self.settings;
            h.enable(s.scripts, s.agents, s.chat, &s.chat_key);
            h.enable_cloud(s.agents && s.cloud);
            h.enable_calls(s.calls);
        }
        let tabs = &self.settings.tabs;
        if !tabs.contains(&Tab::Shelf) {
            self.drop_zone = None;
        } else if self.drop_zone.is_none() {
            self.drop_zone = DropZone::register(self.input, |e| {
                EVENTS.with_borrow_mut(|q| q.push(Event::Drag(e)));
            })
            .inspect_err(|e| crate::log(&format!("drop: {e}")))
            .ok();
        }
        if !tabs.contains(&Tab::Lyrics) {
            self.lyrics = None;
        } else if self.lyrics.is_none() {
            self.lyrics = Some(Lyrics::start(wake));
            self.ask_lyrics();
        }
        if !self.settings.bubble || self.demo.is_some() {
            self.bubble = None;
        } else if self.bubble.is_none() {
            self.bubble = Bubble::start()
                .inspect_err(|e| crate::log(&format!("volume bubble: {e}")))
                .ok();
        }
        // A demo shows nothing private.
        if !self.settings.notices || self.demo.is_some() {
            self.notices = None;
        } else if self.notices.is_none() {
            let tell = self.tell.clone();
            let notices = Notifications::start(move |new| {
                let _ = tell.send(News::Notices(new.to_vec()));
                wake();
            });
            let hook = unsafe {
                SetWinEventHook(
                    EVENT_OBJECT_CLOAKED,
                    EVENT_OBJECT_UNCLOAKED,
                    None,
                    Some(on_uncloaked),
                    0,
                    0,
                    WINEVENT_OUTOFCONTEXT,
                )
            };
            self.notices = Some((notices, Hook(hook)));
        }
        if !self.settings.screenshots || self.shelf.is_none() {
            self.screenshots = None;
        } else if self.screenshots.is_none() {
            let tell = self.tell.clone();
            self.screenshots = ScreenshotWatch::start(move |path| {
                let _ = tell.send(News::Screenshot(path));
                wake();
            })
            .inspect_err(|e| crate::log(&format!("screenshots: {e}")))
            .ok();
        }
    }

    fn ask_lyrics(&self) {
        if let Some(l) = &self.lyrics {
            let track = self.media.track.lock().unwrap();
            l.show(track.as_ref().map(|t| lyrics::Query {
                title: t.title.clone(),
                artist: t.artist.clone(),
                album: String::new(),
                duration: t.duration,
            }));
        }
    }

    /// Something changed in a background module.
    fn update(&mut self) {
        self.ask_lyrics();
        while let Ok(news) = self.news.try_recv() {
            match news {
                News::Level(change) => {
                    if matches!(change, Change::Volume | Change::Output)
                        && let Some(h) = &self.hub
                    {
                        h.volume_changed();
                    }
                    if change == Change::Volume
                        && !self.hidden
                        && self.spring.target == 0.0
                        && let Some(b) = &self.bubble
                    {
                        b.cover();
                    }
                    if let Some(f) = self.level(change) {
                        self.flash = Some((f, Instant::now() + FLASH));
                    }
                }
                News::Screenshot(path) => self.shelve(vec![path]),
                News::Text(read) => self.copy_read(read),
                News::Keep(s) => self.edit_copies(clipboard::Action::SaveSnippet(s)),
                News::Notices(new) => self.announce(&new),
                News::Hub(news) => {
                    self.hear(news);
                    self.refresh_window();
                }
                News::Settings(settings::Event::Change(change)) => self.change(change),
                News::Settings(settings::Event::Closed) => self.window = None,
                News::City(city) => {
                    self.keep(config::REST_CITY, (&*city).into());
                    self.renew(false);
                    self.refresh_window();
                }
            }
        }
        if let Some(h) = &mut self.hub {
            h.set_uses(&self.privacy.uses.lock().unwrap());
            h.set_track(self.media.track.lock().unwrap().as_ref());
            h.set_still(self.look.still);
            h.set_badges(|| {
                let Some((n, _)) = &self.notices else {
                    return vec![];
                };
                let state = n.state.lock().unwrap();
                let stacks = notifications::by_app(&state.list).into_iter();
                stacks
                    .map(|s| (s[0].app_id.clone(), s.len() as u32))
                    .collect()
            });
            if let Some((text, asks)) = h.announce() {
                let time = if asks {
                    self.settings.notice_time
                } else {
                    FLASH
                };
                let text = logic::one_line(&text);
                self.flash = Some((Flash { text, level: None }, Instant::now() + time));
            }
        }
        self.follow_ring();
        if self.plugged.is_none() {
            let state = self.levels.state.lock().unwrap();
            self.plugged = state.battery.map(|b| b.plugged);
        }
        let sensors: Vec<_> = (self.privacy.uses.lock().unwrap().iter())
            .map(|u| (u.sensor, u.app.clone()))
            .collect();
        if let Some((sensor, app)) = sensors.iter().find(|s| !self.sensors.contains(s)) {
            let text = format!("{} : {app}", self.texts.sensors[*sensor as usize]);
            self.flash = Some((Flash { text, level: None }, Instant::now() + FLASH));
        }
        self.sensors = sensors;
        self.rest.stale();
        self.place_input();
        self.dirty = true;
    }

    /// Shows the newest arrival in the closed island, or the login code that came with it.
    fn announce(&mut self, new: &[u32]) {
        let Some((n, _)) = &self.notices else {
            return;
        };
        let state = n.state.lock().unwrap();
        let arrived = || state.list.iter().filter(|n| new.contains(&n.id));
        if let Some((n, code)) = arrived().find_map(|n| Some((n, code_in(n)?))) {
            let text = format!("{} {code} · {}", self.texts.copy_code, n.app);
            let text = logic::one_line(&text);
            let end = Instant::now() + self.settings.notice_time.max(CODE);
            self.flash = Some((Flash { text, level: None }, end));
            self.code = Some((code, end));
            // A pointer already there must not open the card over it.
            self.pending = self.pending.filter(|p| !p.0);
        } else if let Some(n) = arrived().next() {
            let text = if n.app.starts_with("Claude") {
                // Its title is only the name of the conversation.
                let asks = self.hub.as_ref().and_then(Hub::claude_asks);
                asks.unwrap_or_else(|| match &*n.body {
                    "" => format!("{} : {}", n.app, n.title),
                    body => format!("{} : {body} · {}", n.app, n.title),
                })
            } else {
                format!("{} : {}", n.app, n.title)
            };
            let text = logic::one_line(&text);
            let end = Instant::now() + self.settings.notice_time;
            self.flash = Some((Flash { text, level: None }, end));
        }
    }

    fn level(&mut self, change: Change) -> Option<Flash> {
        let state = self.levels.state.lock().unwrap().clone();
        let t = &self.texts;
        let bar = |text: &str, percent: u8| Flash {
            text: text.into(),
            level: Some(f32::from(percent.min(100)) / 100.0),
        };
        let word = |text: String| Flash { text, level: None };
        let lock = |i: usize, on: bool| {
            Some(word(format!(
                "{} {}",
                t.locks[i],
                t.on_off[usize::from(on)]
            )))
        };
        match change {
            Change::Volume => state.volume.map(|v| {
                if v.muted {
                    bar(t.muted, 0)
                } else {
                    bar(t.volume, v.percent)
                }
            }),
            Change::Output => state.output.map(word),
            Change::Brightness => state.brightness.map(|b| bar(t.brightness, b)),
            Change::Battery => {
                // Every percent is reported: only plugging and unplugging deserve a message.
                let b = state.battery?;
                let before = self.plugged.replace(b.plugged);
                let text = if b.plugged { t.plugged } else { t.unplugged };
                (before == Some(!b.plugged)).then(|| word(format!("{text}, {} %", b.percent)))
            }
            Change::Caps => lock(0, state.locks?.caps),
            Change::Num => lock(1, state.locks?.num),
            Change::Scroll => lock(2, state.locks?.scroll),
        }
    }

    /// Shows a menu at the pointer. 0 when the user picks nothing.
    fn popup(&self, items: &[Choice]) -> usize {
        let choice = menu::popup(self.input, items, None);
        track_leave(self.input);
        choice
    }

    /// A line that is empty still offers what is about the whole list.
    fn copy_menu(&mut self, i: usize) {
        if self.chip == KEPT
            && let Some(name) = self.kept(self.first + i)
        {
            let forget = Choice::act(1, self.texts.forget_kept).icon(icons::TRASH_2);
            if self.popup(&[forget]) == 1 {
                self.edit_copies(clipboard::Action::DeleteSnippet(name));
            }
            return;
        }
        // The entry is read first: the list may change while the menu is open.
        let entry = self.clipboard.as_ref().and_then(|c| {
            let history = c.history.lock().unwrap();
            let mut shown = history.of_kind(self.kind());
            shown
                .nth(self.first + i)
                .filter(|_| self.chip != KEPT)
                .cloned()
        });
        let t = &self.texts;
        let mut items = vec![];
        if let Some(e) = &entry {
            if let Content::Image(_) = e.content {
                items.push(Choice::act(4, t.read).icon(icons::SCAN_TEXT));
            }
            if let Content::Text(_) | Content::Link(_) = e.content {
                items.push(Choice::act(5, t.keep).icon(icons::SAVE));
            }
            items.push(if e.pinned {
                Choice::act(1, t.unpin).icon(icons::PIN_OFF)
            } else {
                Choice::act(1, t.pin).icon(icons::PIN)
            });
            items.push(Choice::act(2, t.delete).icon(icons::TRASH_2));
            items.push(Choice::line());
        }
        let kinds = t.kinds.iter().enumerate();
        let kinds = kinds.map(|(i, name)| Choice::act(10 + i, *name).on(i == self.chip));
        items.push(Choice::sub(t.kind, kinds.collect()).icon(icons::EYE));
        let kept: Vec<String> = self.clipboard.as_ref().map_or(vec![], |c| {
            let history = c.history.lock().unwrap();
            history.snippets.iter().map(|s| s.name.clone()).collect()
        });
        if !kept.is_empty() {
            let names = |first: usize| {
                let names = kept.iter().enumerate();
                names
                    .map(|(i, n)| Choice::act(first + i, n.clone()))
                    .collect()
            };
            items.push(Choice::sub(t.kept, names(1000)).icon(icons::QUOTE));
            items.push(Choice::sub(t.forget_kept, names(5000)).icon(icons::X));
        }
        // It would also delete what is not shown.
        if self.chip == 0 {
            items.push(Choice::act(3, t.clear).icon(icons::CIRCLE_X));
        }
        match (self.popup(&items), entry) {
            (1, Some(e)) => self.edit_copies(clipboard::Action::Pin(e.id, !e.pinned)),
            (2, Some(e)) => self.edit_copies(clipboard::Action::Delete(e.id)),
            (3, _) => self.edit_copies(clipboard::Action::Clear),
            (4, Some(e)) => {
                if let Content::Image(image) = e.content {
                    let (tell, wake) = (self.tell.clone(), wake(self.view));
                    ocr::read(image, move |read| {
                        let _ = tell.send(News::Text(read));
                        wake();
                    });
                }
            }
            (5, Some(e)) => {
                let (Content::Text(text) | Content::Link(text)) = e.content else {
                    return;
                };
                let (tell, wake) = (self.tell.clone(), wake(self.view));
                prompt::open(prompt::Kind::Snippet, french(), move |form| {
                    let name = form.text.trim().to_string();
                    if name.is_empty() {
                        return Err(if french() {
                            "Il lui faut un nom"
                        } else {
                            "It needs a name"
                        });
                    }
                    let text = text.clone();
                    let _ = tell.send(News::Keep(Snippet { name, text }));
                    wake();
                    Ok(())
                });
            }
            (n @ 1000..5000, _) => {
                if let Some(name) = kept.get(n - 1000) {
                    self.edit_copies(clipboard::Action::CopySnippet(name.clone()));
                }
            }
            (n @ 5000.., _) => {
                if let Some(name) = kept.get(n - 5000) {
                    self.edit_copies(clipboard::Action::DeleteSnippet(name.clone()));
                }
            }
            (n @ 10..=14, _) => {
                self.chip = n - 10;
                self.rewind();
                self.dirty = true;
            }
            _ => {}
        }
    }

    fn copy_read(&mut self, read: std::result::Result<String, ocr::Failure>) {
        let t = &self.texts;
        let text = match read {
            Ok(text) if text.trim().is_empty() => t.read_nothing,
            Ok(text) => {
                self.edit_copies(clipboard::Action::Copy(text));
                t.read_done
            }
            Err(ocr::Failure::NoLanguage) => t.read_language,
            Err(ocr::Failure::Windows(e)) => {
                crate::log(&format!("image text: {e}"));
                t.read_failed
            }
        };
        let text = text.into();
        // The open card covers it.
        self.pending = Some((false, Instant::now()));
        self.flash = Some((Flash { text, level: None }, Instant::now() + FLASH));
    }

    fn file_menu(&mut self, i: usize) {
        let mut paths = self.files(i);
        let t = &self.texts;
        let mut lines = vec![Choice::act(2, t.copy_all).icon(icons::FILES)];
        let path = match paths.len() {
            0 => return,
            1 => {
                lines.insert(0, Choice::act(1, t.copy).icon(icons::COPY));
                lines.push(Choice::act(3, t.delete).icon(icons::TRASH_2));
                paths.remove(0)
            }
            // The line of them all: no file in particular.
            _ => PathBuf::new(),
        };
        let hub = self.hub.as_ref().filter(|h| h.phone_on() && path.is_file());
        if hub.is_some() {
            lines.push(Choice::act(4, t.to_phone).icon(icons::SMARTPHONE));
        }
        let choice = self.popup(&lines);
        if let (4, Some(h)) = (choice, hub) {
            h.send_to_phone(path);
            return;
        }
        let Some(shelf) = &mut self.shelf else {
            return;
        };
        let done = match choice {
            1 => shelf::copy_files(&[path]),
            2 => shelf::copy_files(shelf.items()),
            3 => shelf.remove(&path).map_err(Error::from),
            _ => Ok(()),
        };
        if let Err(e) = done {
            crate::log(&format!("shelf: {e}"));
        }
        self.dirty = true;
    }

    fn notice_menu(&mut self, i: usize) {
        let Some(Shown { notice, of, .. }) = self.notice(i) else {
            return;
        };
        let t = &self.texts;
        let mut items = vec![
            Choice::act(1, t.open_app).icon(icons::EXTERNAL_LINK),
            Choice::act(2, t.delete_notice).icon(icons::TRASH_2),
        ];
        let code = code_in(&notice);
        if let Some(code) = &code {
            let label = format!("{} {code}", t.copy_code);
            items.insert(0, Choice::act(4, &label).icon(icons::COPY));
        }
        if of > 1 {
            items.push(Choice::act(3, t.delete_app).icon(icons::CIRCLE_X));
        }
        let choice = self.popup(&items);
        let Some((n, _)) = &self.notices else {
            return;
        };
        match choice {
            1 => launch(&notice.app_id),
            2 => n.remove(notice.id),
            3 => n.remove_app(&notice.app_id),
            4 => code.into_iter().for_each(|c| self.copy_code(c)),
            _ => {}
        }
    }

    /// Of the icon by the clock.
    fn menu(&mut self) -> Result<()> {
        let t = &self.texts;
        let french = french();
        let now = self.settings.island.ambience;
        let own = Choice::act(9, if french { "Aucune" } else { "None" }).on(now.is_none());
        let all = ambience::ALL.iter().enumerate().map(|(i, a)| {
            let item = Choice::act(10 + i, a.name(french)).dot(a.accent);
            item.on(now == Some(a))
        });
        let all = std::iter::once(own).chain(all).collect();
        let ambiences = Choice::sub(if french { "Ambiance" } else { "Ambience" }, all);
        let mut items = vec![
            ambiences.icon(icons::PALETTE),
            Choice::act(1, t.settings).icon(icons::SETTINGS),
            Choice::line(),
            Choice::act(2, t.quit).icon(icons::LOG_OUT),
        ];
        if self.hub.as_ref().is_some_and(Hub::filming) {
            items.insert(0, Choice::act(3, t.stop_film).icon(icons::FILM));
        }
        match self.popup(&items) {
            3 if self.hub.as_ref().is_some_and(Hub::filming) => {
                self.act(Act::Film(false, false), 0.0);
            }
            1 => self.open_settings(),
            2 => return unsafe { DestroyWindow(self.view) },
            n @ 9.. => {
                let id = ambience::ALL.get(n.wrapping_sub(10)).map_or("", |a| a.id);
                self.keep(config::AMBIENCE, id.into());
                self.renew(false);
            }
            _ => {}
        }
        Ok(())
    }

    /// When the face of the agents moves next, while it is seen.
    fn agents_move(&self) -> Option<Instant> {
        match &self.pane {
            Some(Pane::Agents(a)) if self.spring.target > 0.0 => a.next(),
            _ => None,
        }
    }

    /// How long the loop may sleep.
    fn wait(&self) -> Duration {
        // A menu or a drag ran its own loop: what it queued will not wake this one.
        if EVENTS.with_borrow(|q| !q.is_empty()) {
            return Duration::ZERO;
        }
        let now = Instant::now();
        let round = self.board.as_ref().and_then(Board::next);
        if self.hidden {
            let wait = self.check_at.saturating_duration_since(now);
            return round.map_or(wait, |r| wait.min(r));
        }
        if self.dirty {
            return Duration::ZERO;
        }
        let mut wait = Duration::from_secs(local_time().1);
        wait = round.map_or(wait, |r| wait.min(r));
        let playing = self
            .media
            .track
            .lock()
            .unwrap()
            .as_ref()
            .is_some_and(|t| t.playing);
        if self.spring.pos > 0.0 && playing {
            // Lyrics follow the voice more closely than a clock needs.
            let ms = if self.tab == Tab::Lyrics { 100 } else { 500 };
            wait = wait.min(Duration::from_millis(ms));
        }
        if self.sound.is_some() {
            wait = wait.min(sound::PACE);
        }
        if self.glass() && !self.out() {
            // Open, the glass follows what moves behind it; closed, a slower pace is enough.
            wait = wait.min(Duration::from_millis(if self.spring.pos > 0.0 {
                16
            } else {
                100
            }));
        }
        if self.spring.pos > 0.0
            && let Some(pace) = self.look.pace()
        {
            wait = wait.min(pace);
        }
        if let Some(next) = self.hub.as_ref().and_then(Hub::next) {
            wait = wait.min(next);
        }
        if let Some(next) = self.agents_move() {
            wait = wait.min(next.saturating_duration_since(now));
        }
        let demo = self.demo.as_ref().map(|d| d.next);
        let flash = self.flash.as_ref().map(|f| f.1);
        let toast = self.toast.map(|t| t.0);
        let look = self.look_at;
        let rest = (self.resting())
            .then(|| self.rest.next(self.look.still))
            .flatten();
        let card = self.card_at;
        let trim = self.trim_at;
        let check = (self.cover == Cover::Line).then_some(self.check_at);
        for t in [
            self.pending.map(|p| p.1),
            demo,
            flash,
            toast,
            look,
            rest,
            card,
            trim,
            check,
            self.carried,
        ]
        .into_iter()
        .flatten()
        {
            wait = wait.min(t.saturating_duration_since(now));
        }
        wait
    }

    fn main_loop(&mut self) -> Result<()> {
        let mut last = Instant::now();
        let mut shown_time = String::new();
        let mut shown_second = None;
        let mut shown_levels = None;
        loop {
            if !self.spring.moving() && !self.tall.moving() {
                let ms = self.wait().as_micros().div_ceil(1000) as u32;
                unsafe { MsgWaitForMultipleObjectsEx(None, ms, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
                last = Instant::now();
            }
            let mut msg = MSG::default();
            while unsafe { PeekMessageW(&mut msg, None, 0, 0, PM_REMOVE) }.as_bool() {
                if msg.message == WM_QUIT {
                    return Ok(());
                }
                unsafe { DispatchMessageW(&msg) };
            }
            if self.flash.as_ref().is_some_and(|f| Instant::now() >= f.1) {
                self.flash = None;
                self.place_input();
                self.dirty = true;
            }
            for event in EVENTS.take() {
                self.handle(event)?;
            }
            if self.carried.is_some_and(|t| Instant::now() >= t) {
                self.carried = mouse_held().then(|| Instant::now() + CARRY);
                if self.carried.is_none() {
                    self.place_input();
                }
            }
            if self.look_at.is_some_and(|t| Instant::now() >= t) {
                self.look_at = None;
                self.look();
            }
            if self.card_at.is_some_and(|t| Instant::now() >= t) {
                self.card_at = None;
                EVENTS.with_borrow_mut(|q| q.push(Event::Screen));
            }
            if self.trim_at.is_some_and(|t| Instant::now() >= t) {
                self.trim_at = None;
                if let Some(r) = self.renderer.as_ref().filter(|_| self.spring.pos == 0.0) {
                    r.trim();
                }
            }
            if let Some((at, left)) = self.toast
                && Instant::now() >= at
            {
                self.toast = (left > 1).then(|| (Instant::now() + TOAST, left - 1));
                self.refresh_notices();
            }
            if let Some((open, at)) = self.pending
                && Instant::now() >= at
            {
                self.pending = None;
                self.set_open(open);
            }
            self.hold_delete();
            self.run_demo()?;
            self.ring();

            if self.spring.pos > 0.0 || self.spring.target > 0.0 {
                self.trim_at = Some(Instant::now() + TRIM);
                // The timer counts in the open tab.
                let counts = self.board.as_ref().and_then(Board::next).is_some();
                self.dirty |= counts && self.tab == Tab::Board;
                self.dirty |= self.agents_move().is_some_and(|t| Instant::now() >= t);
                // Before the panel is made, or it would show the second that is over.
                self.dirty |=
                    self.in_call() && self.hub.as_ref().is_some_and(|h| h.status() != self.status);
                if self.dirty {
                    self.refresh_pane();
                }
                let height = self.height();
                if height != self.tall.target {
                    self.tall.target = height;
                    self.place_input();
                    self.dirty = true;
                }
                if self.spring.pos == 0.0 || self.look.still {
                    self.tall.snap();
                }
            }
            if self.spring.moving() || self.tall.moving() {
                let now = Instant::now();
                let dt = (now - last).as_secs_f32();
                last = now;
                self.spring.step(dt * self.look.speed);
                self.tall.step(dt * self.look.speed);
                self.dirty = true;
                if let Some(d) = &mut self.demo {
                    d.frames.push(dt * 1000.0);
                }
            }

            let track = self.media.track.lock().unwrap().clone();
            if self.sounds(track.as_ref()) {
                self.sound.get_or_insert_with(Sound::start);
            } else {
                self.sound = None;
            }
            let levels = self.sound.as_ref().map(Sound::levels);
            self.dirty |= levels != shown_levels;
            shown_levels = levels;
            let (time, _) = local_time();
            self.dirty |= time != shown_time;
            let status = self.hub.as_ref().and_then(Hub::status);
            if status != self.status {
                self.status = status;
                self.place_input();
                self.dirty = true;
            }
            if self.resting() {
                let (levels, hub) = (&self.levels, self.hub.as_ref());
                let battery = || levels.state.lock().unwrap().battery;
                let event = || hub.and_then(Hub::next_event);
                if (self.rest).refresh(&time, self.look.still, battery, event) {
                    self.place_input();
                    self.dirty = true;
                }
            }
            if self.spring.pos > 0.0 {
                self.dirty |= self.look.pace().is_some();
                let second = track.as_ref().map(|t| t.position() as u64);
                self.dirty |= second != shown_second;
                shown_second = second;
            }
            if self.spring.pos > 0.0 && self.tab == Tab::Lyrics {
                let now = match (self.lyrics.as_ref().map(Lyrics::state), &track) {
                    (Some(lyrics::State::Synced(l)), Some(t)) => {
                        lyrics::current_line(&l, t.position())
                    }
                    _ => None,
                };
                // Not while the user reads elsewhere or is pressing a line.
                let free = self.down.is_none() && Instant::now() >= self.reading_until;
                if now != self.sung && free {
                    self.sung = now;
                    // The list follows the song, one line of context above.
                    self.first = now.map_or(0, |i| i.saturating_sub(1));
                    self.dirty = true;
                }
            }
            if self.hidden && Instant::now() < self.check_at {
                continue;
            }
            if (self.hidden || self.cover == Cover::Line) && Instant::now() >= self.check_at {
                // Windows does not tell the end of a full screen that began before the island.
                let state = unsafe { SHQueryUserNotificationState() };
                let full = !matches!(state, Ok(QUNS_ACCEPTS_NOTIFICATIONS | QUNS_QUIET_TIME));
                if self.capturing.is_some() {
                    self.hide(full);
                } else {
                    // Another screen may have a full screen app of its own.
                    self.full &= full;
                    self.choose_cover();
                }
                if self.hidden {
                    continue;
                }
            }
            self.refresh_glass();
            if !self.dirty {
                continue;
            }
            self.dirty = false;
            // The list may have become shorter.
            self.first = self.scrolled(0);
            let (mut rect, radius) = self.island(self.spring.pos, self.tall.pos);
            if self.stowed() {
                rect.y -= 60.0 * (1.0 - self.spring.pos);
            }
            let flash = self.flash.as_ref().map(|f| &*f.0.text);
            // The factor that was really applied: a wide island stops at the size of the card.
            let natural = self.natural_size(flash);
            let rect_scale = self.closed_size(flash).1 / natural.1;
            let grid = self.grid();
            let (rows, note) = self.rows(track.as_ref(), grid.shown());
            let message = self.unfolded().map(|s| {
                let (text, title) = s.text();
                let line = self.piles.line;
                Message { text, title, line }
            });
            let over = self.pane_act(self.hover);
            let pane = self.pane.as_ref();
            let pane = pane.map(|p| move |c: &Canvas| p.draw(c, over.as_ref()));
            let hub = self.hub.as_ref();
            let tools = hub.filter(|_| self.tab == Tab::Tools);
            let controls = hub.filter(|_| self.tab == Tab::Controls);
            let slots = tools.map(|h| h.slots().map(|s| s.map(|s| self.slot(s))));
            let gauges = controls.map_or(vec![], |h| h.gauges(&self.levels));
            let call = hub.and_then(Hub::closed_call);
            let calling = self.in_call() && !self.over_call;
            let app = track.as_ref().map_or("", |t| &t.app);
            let card = Card {
                grid,
                rows,
                message,
                note,
                hover: self.hover,
                labels: &self.texts.labels,
                count: match self.tab {
                    // All of them, and not only the piles.
                    Tab::Notices => self.with_notices(|_, list| list.len()).unwrap_or(0),
                    _ => self.count(),
                },
                more: self.more(&grid),
                chip: self.chip,
                volume: self.volume(),
                app: (self.tab == Tab::Music && !app.is_empty())
                    .then(|| self.picture(app, || Source::App(app.into())))
                    .flatten(),
                phone: self.to_phone(),
                film: tools.and_then(Hub::film_time),
                slots: slots.map_or(vec![], Vec::from),
                tools: self.tools().into_iter().map(item_row).collect(),
                pages: (self.tab == Tab::Notices && self.unfolded().is_none())
                    .then(|| logic::pages(&grid, self.first, self.count()))
                    .flatten(),
                gauges: (gauges.into_iter())
                    .map(|(act, level)| match act {
                        Act::Brightness => (icons::SUN, level),
                        _ => (icons::VOLUME_2, level),
                    })
                    .collect(),
                power: (controls.and_then(Hub::powers)).map(|p| p.map(|(_, name, on)| (name, on))),
                calling,
                pane: pane.as_ref().map(|p| p as &dyn Fn(&Canvas)),
            };
            let scene = Scene {
                rect,
                radius,
                card_x: logic::card_x(self.settings.island.side),
                closed_scale: rect_scale,
                progress: self.spring.pos,
                look: if self.glass() && self.out() {
                    Look::new(Theme::Black, None)
                } else {
                    self.look
                },
                notch: self.settings.island.notch,
                track: track.as_ref(),
                music: self.settings.music,
                levels,
                tab: self.tab,
                tabs: self
                    .tabs()
                    .into_iter()
                    .map(|t| (t, self.texts.tabs[t as usize]))
                    .collect(),
                handle: self.shrunk(),
                card,
                flash: self.flash.as_ref().map(|f| &f.0),
                sensor: self.sensors.first().map(|s| dot(s.0)),
                status: self.status.as_deref(),
                call: call.as_ref().map(|c| (c.0, &*c.1, &*c.2)),
                rest: self.rest.shown(),
            };
            shown_time = time;
            let drawn = match &mut self.renderer {
                Some(r) => r.draw(&scene),
                None => Err(E_FAIL.into()),
            };
            if let Err(e) = drawn {
                // The graphics driver restarted or the screen changed: start again from scratch.
                crate::log(&format!("draw: {e}"));
                std::thread::sleep(Duration::from_millis(500));
                if let Err(e) = self.place() {
                    crate::log(&format!("no drawing yet: {e}"));
                    self.dirty = true;
                }
            }
        }
    }

    /// Name and icon of a place of the launcher.
    fn slot(&self, slot: launcher::Slot) -> (String, Picture) {
        let name = launcher::shell_name(&slot.target);
        let icon = name.and_then(|n| self.picture(&n, || Source::Icon(n.clone())));
        (slot.name, icon)
    }

    fn refresh_glass(&mut self) {
        let out = self.out();
        let glass = self.glass();
        let Some(r) = self.renderer.as_mut().filter(|_| glass) else {
            return;
        };
        if out {
            r.stop_capture();
            return;
        }
        if !r.capturing() && Instant::now() >= self.retry_at {
            self.retry_at = Instant::now() + Duration::from_secs(1);
            self.dirty |= r.start_capture().is_ok();
        }
        self.dirty |= r.capture();
    }

    fn run_demo(&mut self) -> Result<()> {
        let Some(d) = &mut self.demo else {
            return Ok(());
        };
        if Instant::now() < d.next {
            return Ok(());
        }
        d.next = Instant::now() + Duration::from_millis(1500);
        d.step += 1;
        let step = d.step;
        if let Some(r) = &self.renderer {
            r.dump(&std::env::temp_dir().join(format!("orbit-{step}.bmp")))?;
        }
        if !d.frames.is_empty() {
            let n = d.frames.len();
            // The first interval includes the wake-up, not a drawn frame.
            let f = &mut d.frames[1.min(n - 1)..];
            f.sort_by(f32::total_cmp);
            let (mid, worst) = (f[f.len() / 2], f[f.len() - 1]);
            crate::log(&format!(
                "animation: {n} frames, median {mid:.1} ms, worst {worst:.1} ms"
            ));
            d.frames.clear();
        }
        if step > 6 {
            return unsafe { DestroyWindow(self.view) };
        }
        self.set_open(step % 2 == 1);
        Ok(())
    }
}

/// The processor is too slow for the themes that are more than a colour, and cannot see the desktop.
fn needs_card(look: &Look) -> bool {
    look.fill != Fill::Plain
}

/// Nothing but the offer to connect one.
fn no_agents(items: &[Item]) -> bool {
    items.iter().all(|i| matches!(i.act, Act::Connect(_)))
}

fn item_row(i: Item) -> Row {
    Row {
        kind: match i.act {
            Act::Show(_) => RowKind::Nested,
            Act::Nothing if i.icon.is_empty() => RowKind::Note,
            _ => RowKind::Card,
        },
        text: i.text,
        sub: i.sub,
        icon: i.icon,
        bright: i.bright,
        marked: i.marked,
        level: i.level,
        holds: i.group.is_some(),
        ..Default::default()
    }
}

fn code_in(n: &notifications::Notification) -> Option<String> {
    codes::find(&format!("{}\n{}", n.title, n.body))
}

/// The start of a copied text, which may be very long: what a card can show of it.
fn preview(text: &str) -> String {
    text.trim_start().chars().take(400).collect()
}

fn dot(sensor: Sensor) -> D2D1_COLOR_F {
    let (r, g, b) = match sensor {
        Sensor::Microphone => (1.0, 0.6, 0.1),
        Sensor::Camera => (0.25, 0.85, 0.4),
        Sensor::ScreenCapture => (1.0, 0.3, 0.3),
    };
    D2D1_COLOR_F { r, g, b, a: 1.0 }
}

/// The screen with this identifier, else the main one.
fn screen(id: &str) -> RECT {
    let mut all = wallpaper::displays();
    let i = (all.iter().position(|d| d.id == id))
        .or_else(|| all.iter().position(|d| d.area[..2] == [0, 0]));
    let Some(d) = i.map(|i| all.swap_remove(i)) else {
        return unsafe {
            RECT {
                left: 0,
                top: 0,
                right: GetSystemMetrics(SM_CXSCREEN),
                bottom: GetSystemMetrics(SM_CYSCREEN),
            }
        };
    };
    let [left, top, right, bottom] = d.area;
    RECT {
        left,
        top,
        right,
        bottom,
    }
}

fn dpi_at(screen: &RECT) -> Result<u32> {
    use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTOPRIMARY, MonitorFromPoint};
    let (mut x, mut y) = (0, 0);
    let corner = POINT {
        x: screen.left,
        y: screen.top,
    };
    unsafe {
        let monitor = MonitorFromPoint(corner, MONITOR_DEFAULTTOPRIMARY);
        GetDpiForMonitor(monitor, MDT_EFFECTIVE_DPI, &mut x, &mut y)?;
    }
    Ok(x)
}
