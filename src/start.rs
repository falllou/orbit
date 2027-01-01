//! The Start menu of the bar: the user's tiles and folders, every app, and a search for apps,
//! settings of Windows, the Control Panel, files and sums. Saved in %APPDATA%\ilot\start.json.

use crate::control_panel::{self, Task};
use crate::json::{Json, object, parse_json};
use crate::launcher::{Slot, Target};
use crate::widgets::typed::fold;
use crate::widgets::{calc, t};
use std::path::PathBuf;

const FILE: &str = "start.json";
const MAX_TILES: usize = 120;

#[derive(Clone, Debug, PartialEq)]
pub enum Tile {
    App(Slot),
    Folder(String, Vec<Slot>),
}

fn write_slot(slot: &Slot) -> Json {
    let (kind, value) = match &slot.target {
        Target::App(id) => ("app", id.as_str()),
        Target::Link(l) => ("link", l.as_str()),
        // A folder may be called `x.exe`: opening it is harmless either way.
        Target::Path(p) => match Target::path(p.clone(), false) {
            Some(_) => ("file", p.to_str().unwrap_or("")),
            None => ("folder", p.to_str().unwrap_or("")),
        },
    };
    object([(kind, value.into()), ("name", slot.name.as_str().into())])
}

fn read_slot(json: &Json) -> Option<Slot> {
    let target = if let Some(id) = json.str("app") {
        Target::app(id)
    } else if let Some(p) = json.str("file") {
        Target::path(p.into(), false)
    } else if let Some(p) = json.str("folder") {
        Target::path(p.into(), true)
    } else {
        json.str("link").and_then(Target::link)
    };
    Some(Slot::new(target?, json.str("name")))
}

fn write(tiles: &[Tile]) -> String {
    let one = |tile: &Tile| match tile {
        Tile::App(slot) => write_slot(slot),
        Tile::Folder(name, slots) => object([
            ("name", name.as_str().into()),
            ("tiles", Json::Array(slots.iter().map(write_slot).collect())),
        ]),
    };
    object([("tiles", Json::Array(tiles.iter().map(one).collect()))]).to_string()
}

fn read(bytes: &[u8]) -> Vec<Tile> {
    let json = parse_json(bytes).unwrap_or(Json::Null);
    let one = |j: &Json| match j.get("tiles") {
        Some(_) => {
            let slots = j.list("tiles").iter().filter_map(read_slot);
            let slots: Vec<Slot> = slots.take(MAX_TILES).collect();
            let name = j.str("name")?.chars().take(60).collect();
            (!slots.is_empty()).then_some(Tile::Folder(name, slots))
        }
        None => read_slot(j).map(Tile::App),
    };
    let tiles = json.list("tiles").iter().filter_map(one);
    tiles.take(MAX_TILES).collect()
}

/// Puts the app `from` with the tile `to`: in its folder, or in a new one with it.
fn join(tiles: &mut Vec<Tile>, from: usize, to: usize, name: &str) -> bool {
    if from == to || to >= tiles.len() || !matches!(tiles.get(from), Some(Tile::App(_))) {
        return false;
    }
    let Tile::App(slot) = tiles.remove(from) else {
        return false;
    };
    let to = if to > from { to - 1 } else { to };
    tiles[to] = match tiles[to].clone() {
        Tile::App(first) => Tile::Folder(name.into(), vec![first, slot]),
        Tile::Folder(name, mut slots) => {
            slots.push(slot);
            Tile::Folder(name, slots)
        }
    };
    true
}

fn pinned(tiles: &[Tile], target: &Target) -> bool {
    tiles.iter().any(|tile| match tile {
        Tile::App(slot) => slot.target == *target,
        Tile::Folder(_, slots) => slots.iter().any(|s| s.target == *target),
    })
}

/// In the order they were chosen, those that are not there yet.
fn pin_all(tiles: &mut Vec<Tile>, chosen: Vec<Slot>) {
    for slot in chosen {
        if tiles.len() < MAX_TILES && !pinned(tiles, &slot.target) {
            tiles.push(Tile::App(slot));
        }
    }
}

/// The place of the tile `i` while the tile `from` is held over the place `gap`.
pub fn arranged(i: usize, from: usize, gap: usize) -> usize {
    if i == from {
        return gap;
    }
    let rest = i - (i > from) as usize;
    rest + (rest >= gap) as usize
}

/// The tile in this place, the opposite of `arranged`.
pub fn occupant(place: usize, from: usize, gap: usize) -> usize {
    arranged(place, gap, from)
}

/// The pointer is at `part` (0 to 1) of the width of a place. Gives where the gap goes, and
/// whether the tile held would join the one there. Coming from the side of the gap, a tile lets
/// the pointer reach its middle before it moves away.
fn aim(gap: usize, place: usize, part: f32, joins: bool) -> (usize, bool) {
    if place == gap {
        (gap, false)
    } else if joins && (0.25..0.75).contains(&part) {
        (gap, true)
    } else if place > gap {
        (place - (part < 0.5) as usize, false)
    } else {
        (place + (part >= 0.5) as usize, false)
    }
}

/// What the tile held would do where the pointer is.
struct Hold {
    from: usize,
    /// The place left free.
    gap: usize,
    /// The place it would take if released now.
    want: usize,
    /// The tile it would join.
    onto: Option<usize>,
    still: (f32, f32),
    waited: f32,
}

impl Hold {
    /// The tiles move only for a pointer that slows down, or the one it goes to would leave
    /// before it gets there. In pixels and seconds.
    const NEAR: f32 = 16.0;
    const WAIT: f32 = 0.1;

    fn new(from: usize) -> Hold {
        Hold {
            from,
            gap: from,
            want: from,
            onto: None,
            still: (0.0, 0.0),
            waited: 0.0,
        }
    }

    /// The pointer is `at`, over this part of a place, or outside.
    fn over(&mut self, at: (f32, f32), place: Option<(usize, f32)>, count: usize, joins: bool) {
        let (want, onto) = match place {
            None => (self.from, false),
            Some((place, _)) if place >= count => (count.saturating_sub(1), false),
            Some((place, part)) => aim(self.gap, place, part, joins),
        };
        let place = place.filter(|_| onto);
        self.onto = place.map(|p| occupant(p.0, self.from, self.gap));
        let far = (at.0 - self.still.0).hypot(at.1 - self.still.1) > Self::NEAR;
        if far || want != self.want {
            (self.still, self.waited) = (at, 0.0);
        }
        self.want = want;
    }

    fn waits(&self) -> bool {
        self.want != self.gap
    }

    fn wait(&mut self, seconds: f32) {
        self.waited += seconds;
        if self.waited >= Self::WAIT {
            self.gap = self.want;
        }
    }
}

/// Takes one app out of a folder, which goes away with the last one.
fn take_out(tiles: &mut Vec<Tile>, folder: usize, i: usize) -> Option<Slot> {
    let Some(Tile::Folder(_, slots)) = tiles.get_mut(folder) else {
        return None;
    };
    let slot = (i < slots.len()).then(|| slots.remove(i));
    if slots.is_empty() {
        tiles.remove(folder);
    }
    slot
}

/// A page of the settings of Windows: its address, its names, and other words for it.
struct Page(&'static str, &'static str, &'static str, &'static str);

/// Addresses from the documentation of Microsoft, "Launch Windows Settings".
const PAGES: [Page; 40] = [
    Page(
        "display",
        "Affichage",
        "Display",
        "ecran resolution echelle screen scale",
    ),
    Page(
        "nightlight",
        "Éclairage nocturne",
        "Night light",
        "lumiere bleue blue",
    ),
    Page(
        "sound",
        "Son",
        "Sound",
        "audio volume haut parleur micro speaker microphone",
    ),
    Page(
        "notifications",
        "Notifications",
        "Notifications",
        "ne pas deranger do not disturb",
    ),
    Page(
        "powersleep",
        "Alimentation et veille",
        "Power & sleep",
        "energie ecran sleep",
    ),
    Page("batterysaver", "Batterie", "Battery", "economiseur saver"),
    Page(
        "storagesense",
        "Stockage",
        "Storage",
        "disque espace disk space",
    ),
    Page(
        "multitasking",
        "Multitâche",
        "Multitasking",
        "snap bureaux desktops",
    ),
    Page(
        "about",
        "À propos du PC",
        "About this PC",
        "version nom processeur ram name",
    ),
    Page(
        "bluetooth",
        "Bluetooth et appareils",
        "Bluetooth & devices",
        "casque headset",
    ),
    Page(
        "printers",
        "Imprimantes et scanners",
        "Printers & scanners",
        "impression print",
    ),
    Page("mousetouchpad", "Souris", "Mouse", "pointeur pointer"),
    Page(
        "devices-touchpad",
        "Pavé tactile",
        "Touchpad",
        "gestes gestures",
    ),
    Page("usb", "USB", "USB", "cle key"),
    Page(
        "network",
        "Réseau et Internet",
        "Network & internet",
        "connexion connection",
    ),
    Page(
        "network-wifi",
        "Wi-Fi",
        "Wi-Fi",
        "sans fil wireless reseau network",
    ),
    Page("network-ethernet", "Ethernet", "Ethernet", "cable ip"),
    Page("network-vpn", "VPN", "VPN", ""),
    Page("network-proxy", "Proxy", "Proxy", "serveur server"),
    Page(
        "network-mobilehotspot",
        "Point d'accès sans fil mobile",
        "Mobile hotspot",
        "partage",
    ),
    Page("network-airplanemode", "Mode avion", "Airplane mode", ""),
    Page(
        "personalization",
        "Personnalisation",
        "Personalization",
        "theme apparence look",
    ),
    Page(
        "personalization-background",
        "Arrière-plan",
        "Background",
        "fond ecran wallpaper",
    ),
    Page(
        "colors",
        "Couleurs",
        "Colors",
        "mode sombre clair dark light accent",
    ),
    Page("lockscreen", "Écran de verrouillage", "Lock screen", ""),
    Page("fonts", "Polices", "Fonts", "caracteres typeface"),
    Page("taskbar", "Barre des tâches", "Taskbar", ""),
    Page(
        "appsfeatures",
        "Applications installées",
        "Installed apps",
        "desinstaller uninstall",
    ),
    Page(
        "defaultapps",
        "Applications par défaut",
        "Default apps",
        "navigateur browser ouvrir",
    ),
    Page(
        "startupapps",
        "Applications au démarrage",
        "Startup apps",
        "lancement auto start",
    ),
    Page(
        "yourinfo",
        "Vos informations",
        "Your info",
        "compte photo account",
    ),
    Page(
        "signinoptions",
        "Options de connexion",
        "Sign-in options",
        "mot de passe password pin",
    ),
    Page(
        "dateandtime",
        "Date et heure",
        "Date & time",
        "horloge fuseau clock zone",
    ),
    Page(
        "regionlanguage",
        "Langue et région",
        "Language & region",
        "clavier keyboard",
    ),
    Page("gaming-gamemode", "Mode Jeu", "Game Mode", "gaming jeux"),
    Page(
        "easeofaccess",
        "Accessibilité",
        "Accessibility",
        "loupe narrateur magnifier",
    ),
    Page(
        "privacy",
        "Confidentialité et sécurité",
        "Privacy & security",
        "autorisations",
    ),
    Page(
        "windowsupdate",
        "Windows Update",
        "Windows Update",
        "mise a jour update",
    ),
    Page(
        "recovery",
        "Récupération",
        "Recovery",
        "reinitialiser reset",
    ),
    Page(
        "clipboard",
        "Presse-papiers",
        "Clipboard",
        "copier coller copy paste",
    ),
];

#[derive(Clone, Debug, PartialEq)]
pub enum Found {
    /// The result of a sum.
    Sum(String),
    App(Slot),
    /// The address of a page of the settings, and its name.
    Page(String, &'static str),
    /// Of the Control Panel.
    Task(Task),
    File(PathBuf),
    /// Windows cannot search its index: the search goes on in Explorer.
    Explorer,
}

const MOST_APPS: usize = 8;
const MOST_PAGES: usize = 4;
const MOST_FILES: usize = 12;

/// How well a name answers: the lower the better. `None`: not at all.
pub fn rank(name: &str, query: &str) -> Option<usize> {
    if name == query {
        return Some(0);
    }
    if name.starts_with(query) {
        return Some(1);
    }
    // Every word typed starts a word of the name, in any order.
    let mut words = query.split_whitespace();
    let starts = |w: &str| {
        name.split(|c: char| !c.is_alphanumeric())
            .any(|n| n.starts_with(w))
    };
    if words.all(starts) {
        return Some(2);
    }
    (query.len() > 2 && name.contains(query)).then_some(3)
}

/// The name that Windows does not translate: `WindowsNotepad` for the app shown as "Bloc-notes".
fn own_name(target: &Target) -> &str {
    let Target::App(id) = target else { return "" };
    // The address of a site or of a game says nothing.
    if id.contains("://") {
        return "";
    }
    if let Some((_, file)) = id.rsplit_once('\\') {
        return file.rsplit_once('.').map_or(file, |f| f.0);
    }
    let id = id.split(['_', '!', '{']).next().unwrap_or("");
    id.rsplit('.').next().unwrap_or("")
}

fn rank_app(app: &Slot, query: &str) -> Option<usize> {
    let own = || rank(&fold(own_name(&app.target)), query).map(|_| 4);
    rank(&fold(&app.name), query).or_else(own)
}

fn search(text: &str, apps: &[Slot], fr: bool) -> Vec<Found> {
    let query = fold(text);
    if query.is_empty() {
        return Vec::new();
    }
    let mut found = Vec::new();
    // A number alone is not a question.
    if text.contains(|c: char| "+-−*/×÷%^(".contains(c))
        && let Some(value) = calc::evaluate(text)
    {
        found.push(Found::Sum(calc::show(value, fr)));
    }
    let best = |ranked: &mut Vec<(usize, Found)>, most: usize| -> Vec<Found> {
        // Of the same rank, the order of the list, which is the one of the names.
        ranked.sort_by_key(|r| r.0);
        ranked.drain(..).take(most).map(|r| r.1).collect()
    };
    let mut ranked: Vec<_> = apps
        .iter()
        .filter_map(|a| Some((rank_app(a, &query)?, Found::App(a.clone()))))
        .collect();
    found.extend(best(&mut ranked, MOST_APPS));
    let mut ranked: Vec<_> = PAGES
        .iter()
        .filter_map(|Page(address, french, english, more)| {
            let (name, other) = if fr {
                (french, english)
            } else {
                (english, french)
            };
            let near = || [*other, *more].iter().find_map(|w| rank(&fold(w), &query));
            let rank = rank(&fold(name), &query).or_else(|| near().map(|r| r.max(2) + 1))?;
            Some((rank, Found::Page(format!("ms-settings:{address}"), name)))
        })
        .collect();
    found.extend(best(&mut ranked, MOST_PAGES));
    found
}

/// The question to the index of Windows. Only letters and digits get in: nothing typed can
/// change what is asked.
fn question(text: &str) -> Option<String> {
    let words = text.split(|c: char| !c.is_alphanumeric());
    let words: Vec<String> = words
        .filter(|w| !w.is_empty())
        .take(8)
        .map(|w| format!("\"{}*\"", w.chars().take(60).collect::<String>()))
        .collect();
    // One letter would find everything.
    if text.chars().filter(|c| c.is_alphanumeric()).count() < 2 {
        return None;
    }
    Some(format!(
        "SELECT TOP {MOST_FILES} System.ItemUrl FROM SystemIndex WHERE SCOPE='file:' \
         AND CONTAINS(System.FileName, '{}') ORDER BY System.DateModified DESC",
        words.join(" AND ")
    ))
}

/// The file behind an address of the index, such as `file:C:/Users/a b.txt`. The path that the index
/// also has is the one people read, translated: it does not open.
fn from_index(url: &str) -> Option<PathBuf> {
    Some(url.strip_prefix("file:")?.replace('/', "\\").into())
}

/// The address that searches in Explorer.
fn explorer_search(text: &str) -> String {
    let mut address = String::from("search-ms:query=");
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() {
            address.push(byte as char);
        } else {
            address.push_str(&format!("%{byte:02X}"));
        }
    }
    address
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::explorer::{Explorer, arke_files, start_arke};
    use crate::icons;
    use crate::launcher;
    use crate::logic::{Rect, Spring, notches};
    use crate::menu::{self, Item};
    use crate::panel::{Align, Canvas, Color, Input, Options, Panel, Text, color};
    use crate::taskbar::apps::shift as move_to;
    use crate::taskbar::layout::{self, Area, Side};
    use crate::taskbar::quick::{
        CARD, DARK, EDGE, FAINT, SOFT, TEXT, accent, back, icon, line_around, look, shift, style,
    };
    use crate::taskbar::shell;
    use crate::widgets::edit::Editor;
    use std::collections::{HashMap, HashSet};
    use std::sync::Arc;
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::time::Duration;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::ID2D1Bitmap;
    use windows::Win32::Security::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Power::SetSuspendState;
    use windows::Win32::System::Shutdown::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, OpenProcessToken};
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::{ILFree, SHOpenFolderAndSelectItems, SHParseDisplayName};
    use windows::core::{BSTR, GUID, HSTRING, PCWSTR, Result, w};

    /// At most: a small screen makes it smaller.
    const W: f32 = 824.0;
    const H: f32 = 900.0;
    const PAD: f32 = 30.0;
    const FIELD: f32 = 52.0;
    const FOOT: f32 = 75.0;
    /// A tile, and a line of a list.
    const COLUMNS: usize = 6;
    const TILE: f32 = 114.0;
    const LINE: f32 = 52.0;
    /// The picture of a tile.
    const ICON: f32 = 42.0;
    /// The title of what is shown, then what is shown.
    const TITLE: f32 = 28.0 + FIELD + 16.0;
    const TOP: f32 = TITLE + 48.0;
    /// The buttons at the bottom: the folder, the settings, the power.
    const FOLDER: usize = 1;
    const SETTINGS: usize = 2;
    const POWER: usize = 3;
    const CHOOSE: usize = 4;

    /// What other threads found.
    pub enum Note {
        /// `None` when Windows did not give them.
        Apps(Option<Vec<Slot>>),
        Icon(String, Option<Arc<Vec<u8>>>),
        /// The files for this text, or `None` when the index does not answer.
        Files(String, Option<Vec<PathBuf>>),
        Tasks(Vec<Task>),
    }

    pub enum Ask {
        Close,
        /// Pin this to the bar.
        Pin(Target, String),
    }

    #[derive(Clone, Copy, PartialEq)]
    enum View {
        Home,
        Folder(usize),
        All,
        Search,
    }

    /// What Enter does, for the keyboard goes through the footer too.
    #[derive(Clone, Copy, PartialEq)]
    enum Focus {
        Content,
        Foot(usize),
    }

    #[derive(Clone, Copy, PartialEq)]
    enum Power {
        Lock,
        Sleep,
        Restart,
        Off,
    }

    const POWERS: [Power; 4] = [Power::Lock, Power::Sleep, Power::Restart, Power::Off];

    impl Power {
        fn name(self, fr: bool) -> &'static str {
            match self {
                Power::Lock => t(fr, "Verrouiller", "Lock"),
                Power::Sleep => t(fr, "Veille", "Sleep"),
                Power::Restart => t(fr, "Redémarrer", "Restart"),
                Power::Off => t(fr, "Arrêter", "Shut down"),
            }
        }

        fn ask(self, fr: bool) -> &'static str {
            match self {
                Power::Lock => t(fr, "Verrouiller la session ?", "Lock this session?"),
                Power::Sleep => t(fr, "Mettre le PC en veille ?", "Put this PC to sleep?"),
                Power::Restart => t(fr, "Redémarrer le PC ?", "Restart this PC?"),
                Power::Off => t(fr, "Arrêter le PC ?", "Shut this PC down?"),
            }
        }

        /// Apps may still ask to save: nothing is forced.
        fn run(self) -> Result<()> {
            unsafe {
                if self == Power::Lock {
                    return LockWorkStation();
                }
                allow_shutdown()?;
                let why = SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED;
                match self {
                    Power::Restart => ExitWindowsEx(EWX_REBOOT, why),
                    // As Windows does: the next start is faster.
                    Power::Off => ExitWindowsEx(EWX_SHUTDOWN | EWX_HYBRID_SHUTDOWN, why),
                    _ if SetSuspendState(0, 0, 0) == 0 => Err(windows::core::Error::from_thread()),
                    _ => Ok(()),
                }
            }
        }
    }

    /// Every user has this right, but a program has to turn it on.
    fn allow_shutdown() -> Result<()> {
        unsafe {
            let mut token = HANDLE::default();
            let access = TOKEN_ADJUST_PRIVILEGES | TOKEN_QUERY;
            OpenProcessToken(GetCurrentProcess(), access, &mut token)?;
            let mut rights = TOKEN_PRIVILEGES {
                PrivilegeCount: 1,
                ..Default::default()
            };
            rights.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
            let name = SE_SHUTDOWN_NAME;
            let done = LookupPrivilegeValueW(None, name, &mut rights.Privileges[0].Luid)
                .and_then(|()| AdjustTokenPrivileges(token, false, Some(&rights), 0, None, None));
            let _ = CloseHandle(token);
            done
        }
    }

    /// What a place of the content holds.
    #[derive(Clone)]
    enum Entry {
        Tile(usize),
        InFolder(usize, usize),
        App(Slot),
        Found(Found),
    }

    struct Press {
        entry: usize,
        from: (f32, f32),
        now: (f32, f32),
        dragged: bool,
        /// Where the tile was drawn.
        start: (f32, f32),
        hold: Hold,
    }

    /// How a tile is drawn on its way to its place. Heights are from the top of the first row.
    #[derive(Default)]
    struct Spot {
        x: Spring,
        y: Spring,
        /// Held by the pointer.
        lift: Spring,
        /// About to take the tile held.
        into: Spring,
        /// 0 for the look of an app, 1 for that of a folder.
        form: Spring,
    }

    impl Spot {
        fn springs(&mut self) -> [&mut Spring; 5] {
            let Spot {
                x,
                y,
                lift,
                into,
                form,
            } = self;
            [x, y, lift, into, form]
        }

        fn moving(&self) -> bool {
            [&self.x, &self.y, &self.lift, &self.into, &self.form]
                .iter()
                .any(|s| s.moving())
        }
    }

    /// The icon of an app on its way into a folder.
    struct Falling {
        icon: String,
        from: Rect,
        folder: usize,
        /// Its place among the icons of the folder.
        nth: usize,
        way: Spring,
    }

    pub struct Start {
        pub panel: Panel,
        pub bar: usize,
        width: f32,
        height: f32,
        fr: bool,
        /// False for a probe, which leaves the file of the user alone.
        keep: bool,
        tell: Arc<dyn Fn(Note) + Send + Sync>,
        tiles: Vec<Tile>,
        apps: Vec<Slot>,
        no_apps: bool,
        /// Of the Control Panel, `None` until the first search.
        tasks: Option<Vec<Task>>,
        text: String,
        files: Sender<String>,
        found: Vec<Found>,
        view: View,
        selected: usize,
        /// The first row shown.
        first: usize,
        wheel: i32,
        focus: Focus,
        confirm: Option<Power>,
        press: Option<Press>,
        /// One for each tile of the view.
        spots: Vec<Spot>,
        falling: Option<Falling>,
        /// The tile held has moved since the last picture.
        stale: bool,
        /// The apps chosen to be pinned together. A click then chooses instead of opening.
        chosen: Option<Vec<Slot>>,
        over: Option<(f32, f32)>,
        editor: Option<(Editor, usize)>,
        icons: HashMap<String, Arc<Vec<u8>>>,
        asked: HashSet<String>,
        pictures: HashMap<String, ID2D1Bitmap>,
    }

    impl Start {
        /// `from`: the edge of the bar, its screen, the scale, and the pixel of its button.
        /// `tell` runs on other threads; give what it gets to `note`.
        pub fn open(
            bar: usize,
            from: (Side, Area, f32, i32),
            fr: bool,
            keep: bool,
            tell: impl Fn(Note) + Send + Sync + 'static,
        ) -> Result<Start> {
            let (side, screen, scale, at) = from;
            let mut panel = Panel::new(Options {
                keyboard: true,
                look: look(),
                ..Default::default()
            })?;
            // The bar and its gap, on the side where they are.
            let beside = layout::THICK + 2.0 * layout::GAP + 8.0;
            let width = W.min((screen[2] - screen[0]) as f32 / scale - beside);
            let height = H.min((screen[3] - screen[1]) as f32 / scale - beside);
            let (x, y) = layout::flyout(side, screen, scale, at, width, height);
            panel.place(x, y, width, height)?;
            let file = crate::store::path(FILE).filter(|_| keep);
            let file = file.and_then(|p| std::fs::read(p).ok());
            let tell: Arc<dyn Fn(Note) + Send + Sync> = Arc::new(tell);
            let apps = Arc::clone(&tell);
            launcher::list_apps(move |list| match list {
                Ok(list) => apps(Note::Apps(Some(list))),
                Err(e) => {
                    crate::log(&format!("start menu, apps: {e}"));
                    apps(Note::Apps(None));
                }
            });
            let (files, questions) = channel();
            let found = Arc::clone(&tell);
            std::thread::spawn(move || look_for_files(&questions, &*found));
            let tiles = read(&file.unwrap_or_default());
            let mut start = Start {
                panel,
                bar,
                width,
                height,
                fr,
                keep,
                tell,
                // Nothing chosen yet: every app is more use than an empty page.
                view: if tiles.is_empty() {
                    View::All
                } else {
                    View::Home
                },
                tiles,
                apps: Vec::new(),
                no_apps: false,
                tasks: None,
                text: String::new(),
                files,
                found: Vec::new(),
                selected: 0,
                first: 0,
                wheel: 0,
                focus: Focus::Content,
                confirm: None,
                press: None,
                spots: Vec::new(),
                falling: None,
                stale: false,
                chosen: None,
                over: None,
                editor: None,
                icons: HashMap::new(),
                asked: HashSet::new(),
                pictures: HashMap::new(),
            };
            start.draw();
            Ok(start)
        }

        pub fn note(&mut self, note: Note) {
            match note {
                Note::Apps(apps) => {
                    self.no_apps = apps.is_none();
                    self.apps = apps.unwrap_or_default();
                    self.search();
                }
                Note::Icon(key, icon) => {
                    if let Some(icon) = icon {
                        self.icons.insert(key, icon);
                    }
                }
                Note::Tasks(tasks) => {
                    self.tasks = Some(tasks);
                    let chosen = self.found.get(self.selected).cloned();
                    self.search();
                    // What is chosen stays so when others come before it.
                    let now = self.found.iter().position(|f| Some(f) == chosen.as_ref());
                    self.selected = now.unwrap_or(self.selected);
                }
                // Later letters already changed the question.
                Note::Files(text, _) if text != self.text => return,
                Note::Files(_, Some(files)) => {
                    self.found.retain(|f| !matches!(f, Found::File(_)));
                    self.found.extend(files.into_iter().map(Found::File));
                }
                Note::Files(_, None) => {
                    if !self.found.contains(&Found::Explorer) {
                        self.found.push(Found::Explorer);
                    }
                }
            }
            self.draw();
        }

        fn search(&mut self) {
            if self.text.trim().is_empty() {
                return;
            }
            let files = self.found.drain(..);
            // Those of the previous letters stay until the next ones are there: less flicker.
            let old: Vec<Found> = files.filter(|f| matches!(f, Found::File(_))).collect();
            self.found = search(&self.text, &self.apps, self.fr);
            if self.tasks.is_none() {
                self.tasks = Some(Vec::new());
                let tell = Arc::clone(&self.tell);
                launcher::on_shell_thread(move || tell(Note::Tasks(control_panel::list())));
            }
            let tasks = control_panel::search(&self.text, self.tasks.as_deref().unwrap_or(&[]));
            self.found.extend(tasks.into_iter().map(Found::Task));
            self.found.extend(old);
            let _ = self.files.send(self.text.clone());
        }

        fn typed(&mut self) {
            self.focus = Focus::Content;
            self.confirm = None;
            (self.selected, self.first) = (0, 0);
            if self.text.trim().is_empty() {
                self.found.clear();
                self.view = if self.tiles.is_empty() || self.chosen.is_some() {
                    View::All
                } else {
                    View::Home
                };
            } else {
                self.view = View::Search;
                self.search();
            }
        }

        fn show(&mut self, view: View) {
            self.view = view;
            self.press = None;
            self.spots.clear();
            self.text.clear();
            self.found.clear();
            (self.selected, self.first) = (0, 0);
        }

        fn save(&self) {
            if !self.keep {
                return;
            }
            let path = crate::store::path(FILE).ok_or(std::io::ErrorKind::NotFound.into());
            let text = write(&self.tiles);
            let done = path.and_then(|p| crate::store::replace_file(&p, text.as_bytes()));
            if let Err(e) = done {
                crate::log(&format!("start menu not saved: {e}"));
            }
        }

        // ---- Places ----

        fn entries(&self) -> Vec<Entry> {
            match self.view {
                View::Home => (0..self.tiles.len()).map(Entry::Tile).collect(),
                View::Folder(f) => match self.tiles.get(f) {
                    Some(Tile::Folder(_, slots)) => {
                        (0..slots.len()).map(|i| Entry::InFolder(f, i)).collect()
                    }
                    _ => Vec::new(),
                },
                View::All => self.apps.iter().cloned().map(Entry::App).collect(),
                View::Search => self.found.iter().cloned().map(Entry::Found).collect(),
            }
        }

        fn grid(&self) -> bool {
            matches!(self.view, View::Home | View::Folder(_))
        }

        /// How many in a row, and the height of a row.
        fn shape(&self) -> (usize, f32) {
            if self.grid() {
                (COLUMNS, TILE)
            } else {
                (1, LINE)
            }
        }

        fn rows(&self) -> usize {
            let left = self.height - TOP - FOOT;
            (left / self.shape().1).max(1.0) as usize
        }

        fn place(&self, i: usize) -> Option<Rect> {
            let (columns, h) = self.shape();
            let row = (i / columns).checked_sub(self.first)?;
            let w = (self.width - 2.0 * PAD) / columns as f32;
            (row < self.rows()).then(|| Rect {
                x: PAD + (i % columns) as f32 * w,
                y: TOP + row as f32 * h,
                w,
                h,
            })
        }

        // ---- Motion ----

        fn held(&self) -> Option<&Press> {
            self.press.as_ref().filter(|p| p.dragged && self.grid())
        }

        /// The left and the top of a place, whatever the scroll is.
        fn cell(&self, i: usize) -> (f32, f32) {
            let w = (self.width - 2.0 * PAD) / COLUMNS as f32;
            let (row, column) = (i / COLUMNS, i % COLUMNS);
            (PAD + column as f32 * w, row as f32 * TILE)
        }

        fn scrolled(&self) -> f32 {
            self.first as f32 * TILE - TOP
        }

        /// Where the tile is drawn now.
        fn spot(&self, i: usize) -> Option<Rect> {
            let spot = self.spots.get(i)?;
            Some(Rect {
                x: spot.x.pos,
                y: spot.y.pos - self.scrolled(),
                w: (self.width - 2.0 * PAD) / COLUMNS as f32,
                h: TILE,
            })
        }

        fn take_aim(&mut self) {
            let Some((from, (x, y))) = self.held().map(|p| (p.entry, p.now)) else {
                return;
            };
            let w = (self.width - 2.0 * PAD) / COLUMNS as f32;
            let (column, row) = ((x - PAD) / w, (y - TOP) / TILE);
            let inside =
                (0.0..COLUMNS as f32).contains(&column) && row >= 0.0 && y < self.height - FOOT;
            let place = inside.then(|| {
                let row = self.first + (row as usize).min(self.rows() - 1);
                (row * COLUMNS + column as usize, column.fract())
            });
            let joins = self.view == View::Home && matches!(self.tiles[from], Tile::App(_));
            let count = self.spots.len();
            if let Some(press) = &mut self.press {
                press.hold.over((x, y), place, count, joins);
            }
        }

        /// Tells each tile where to go.
        fn arrange(&mut self) {
            let count = if self.grid() { self.entries().len() } else { 0 };
            let fresh = self.spots.len() != count;
            if fresh {
                self.spots = (0..count).map(|_| Spot::default()).collect();
                self.falling = None;
            }
            let held = self.held().map(|p| {
                let x = p.start.0 + p.now.0 - p.from.0;
                let y = p.start.1 + p.now.1 - p.from.1 + self.scrolled();
                (p.entry, p.hold.gap, p.hold.onto, x, y)
            });
            let places: Vec<(f32, f32)> = (0..count)
                .map(|i| self.cell(held.map_or(i, |h| arranged(i, h.0, h.1))))
                .collect();
            let home = self.view == View::Home;
            for (i, (spot, (x, y))) in self.spots.iter_mut().zip(places).enumerate() {
                let onto = held.is_some_and(|h| h.2 == Some(i));
                let folder = home && matches!(self.tiles[i], Tile::Folder(..));
                (spot.x.target, spot.y.target) = (x, y);
                spot.lift.target = 0.0;
                spot.into.target = onto as u8 as f32;
                spot.form.target = (onto || folder) as u8 as f32;
                if let Some((_, _, _, x, y)) = held.filter(|h| h.0 == i) {
                    (spot.x.target, spot.y.target) = (x, y);
                    spot.x.snap();
                    spot.y.snap();
                    spot.lift.target = 1.0;
                }
                if fresh {
                    spot.springs().into_iter().for_each(Spring::snap);
                }
            }
        }

        /// Whether `step` has to be called for the next picture of the screen.
        pub fn moving(&self) -> bool {
            let waits = self.held().is_some_and(|p| p.hold.waits());
            self.stale || waits || self.falling.is_some() || self.spots.iter().any(Spot::moving)
        }

        /// `calm`: without animation.
        pub fn step(&mut self, seconds: f32, calm: bool) {
            if self.held().is_some()
                && let Some(press) = &mut self.press
            {
                press.hold.wait(seconds);
            }
            let springs = self.spots.iter_mut().flat_map(Spot::springs);
            for spring in springs.chain(self.falling.iter_mut().map(|f| &mut f.way)) {
                if calm {
                    spring.snap();
                } else {
                    spring.step(seconds);
                }
            }
            self.falling.take_if(|f| !f.way.moving());
            self.draw();
        }

        fn at(&self, x: f32, y: f32) -> Option<usize> {
            let (columns, _) = self.shape();
            let from = self.first * columns;
            let all = from..(from + self.rows() * columns).min(self.entries().len());
            all.into_iter()
                .find(|i| self.place(*i).is_some_and(|r| r.contains(x, y)))
        }

        /// 0 switches between the tiles and all the apps, the next ones are at the bottom. While a
        /// question is asked: 0 for no, 1 for yes.
        fn foot(&self, i: usize) -> Option<Rect> {
            let middle = self.height - FOOT / 2.0;
            let end = self.width - PAD;
            let r = |x, w, h| {
                let y = middle - h / 2.0;
                Some(Rect { x, y, w, h })
            };
            match (self.confirm, i) {
                (Some(_), 0) => r(end - 250.0, 120.0, 38.0),
                (Some(_), 1) => r(end - 120.0, 120.0, 38.0),
                (None, 0) => Some(Rect {
                    x: end - 160.0,
                    y: TITLE + 4.0,
                    w: 160.0,
                    h: 34.0,
                }),
                (None, CHOOSE) => Some(Rect {
                    x: end - 340.0,
                    y: TITLE + 4.0,
                    w: 170.0,
                    h: 34.0,
                }),
                (None, FOLDER..=POWER) => r(end - 50.0 * (POWER + 1 - i) as f32, 42.0, 42.0),
                _ => None,
            }
        }

        fn feet(&self) -> usize {
            match self.view {
                _ if self.confirm.is_some() => 2,
                View::Folder(_) => POWER + 1,
                _ => CHOOSE + 1,
            }
        }

        /// The name of a folder, or of what is shown.
        fn title_place(&self) -> Rect {
            Rect {
                x: PAD + 5.0,
                y: TITLE + 4.0,
                w: self.width - 2.0 * PAD - 350.0,
                h: 34.0,
            }
        }

        // ---- Keyboard and pointer ----

        pub fn input(&mut self, input: Input) -> Option<Ask> {
            if let Some(keep) = self.editor.as_ref().and_then(|e| e.0.ended())
                && let Some((editor, folder)) = self.editor.take()
                && keep
            {
                self.rename(folder, &editor.text());
            }
            let ask = match input {
                // The name of a folder is being typed, in a window of its own.
                Input::Blur if self.editor.is_some() => None,
                Input::Blur | Input::Close => return Some(Ask::Close),
                Input::Key(key) => self.key(key),
                Input::Text(c) => {
                    if self.text.chars().count() < calc::MAX {
                        self.text.push(c);
                        self.typed();
                    }
                    None
                }
                Input::Move(x, y) => {
                    self.over = Some((x, y));
                    if let Some(press) = &mut self.press {
                        let (dx, dy) = (x - press.from.0, y - press.from.1);
                        press.now = (x, y);
                        press.dragged |= dx.abs().max(dy.abs()) > 6.0;
                    }
                    self.take_aim();
                    if let Some(entry) = self.held().map(|p| p.entry) {
                        self.selected = entry;
                        // One picture for each one of the screen, however often the pointer moves.
                        self.arrange();
                        self.stale = true;
                        return None;
                    }
                    None
                }
                Input::Leave => {
                    self.over = None;
                    None
                }
                Input::Down(x, y) => {
                    self.press = self.at(x, y).map(|entry| Press {
                        entry,
                        from: (x, y),
                        now: (x, y),
                        dragged: false,
                        start: self.spot(entry).map_or((0.0, 0.0), |r| (r.x, r.y)),
                        hold: Hold::new(entry),
                    });
                    None
                }
                Input::Up(x, y) => self.up(x, y),
                Input::RightUp(x, y) => match self.at(x, y) {
                    Some(i) => {
                        self.selected = i;
                        if self.chosen.is_some() {
                            self.run(i, false)
                        } else {
                            self.context(i, None)
                        }
                    }
                    None => None,
                },
                Input::Wheel(delta) => {
                    let lines = notches(&mut self.wheel, delta);
                    let rows = self.entries().len().div_ceil(self.shape().0);
                    let last = rows.saturating_sub(self.rows());
                    self.first = self.first.saturating_add_signed(lines as isize).min(last);
                    self.take_aim();
                    None
                }
                _ => return None,
            };
            if !matches!(ask, Some(Ask::Close)) {
                self.draw();
            }
            ask
        }

        fn key(&mut self, key: VIRTUAL_KEY) -> Option<Ask> {
            let count = self.entries().len();
            let (columns, _) = self.shape();
            match key {
                VK_ESCAPE if self.confirm.is_some() => self.ask(None),
                VK_ESCAPE if self.chosen.is_some() => self.chosen = None,
                VK_ESCAPE if !self.text.is_empty() => {
                    self.text.clear();
                    self.typed();
                }
                VK_ESCAPE if matches!(self.view, View::Folder(_)) => self.show(View::Home),
                VK_ESCAPE => return Some(Ask::Close),
                VK_BACK if !self.text.is_empty() => {
                    self.text.pop();
                    self.typed();
                }
                VK_BACK if matches!(self.view, View::Folder(_)) => self.show(View::Home),
                VK_TAB => {
                    let all = self.feet() + 1;
                    let now = match self.focus {
                        Focus::Content => 0,
                        Focus::Foot(i) => i + 1,
                    };
                    let next = (now + if shift() { all - 1 } else { 1 }) % all;
                    self.focus = match next {
                        0 => Focus::Content,
                        i => Focus::Foot(i - 1),
                    };
                }
                VK_RETURN => {
                    return match self.focus {
                        Focus::Foot(i) => self.press_foot(i),
                        Focus::Content => {
                            let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
                            self.run(self.selected, ctrl && shift())
                        }
                    };
                }
                VK_APPS if self.selected < count && self.chosen.is_none() => {
                    return self.context(self.selected, Some(()));
                }
                VK_LEFT | VK_RIGHT if let Focus::Foot(i) = self.focus => {
                    let n = self.feet();
                    let by = if key == VK_LEFT { n - 1 } else { 1 };
                    self.focus = Focus::Foot((i + by) % n);
                }
                VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT | VK_PRIOR | VK_NEXT | VK_HOME | VK_END => {
                    self.focus = Focus::Content;
                    let page = (self.rows() * columns) as isize;
                    let by = match key {
                        VK_UP => -(columns as isize),
                        VK_DOWN => columns as isize,
                        VK_LEFT => -1,
                        VK_RIGHT => 1,
                        VK_PRIOR => -page,
                        VK_NEXT => page,
                        VK_HOME => -(count as isize),
                        _ => count as isize,
                    };
                    let last = count.saturating_sub(1);
                    self.selected = self.selected.saturating_add_signed(by).min(last);
                    let row = self.selected / columns;
                    let rows = self.rows();
                    self.first = self.first.clamp((row + 1).saturating_sub(rows), row);
                }
                _ => {}
            }
            None
        }

        fn up(&mut self, x: f32, y: f32) -> Option<Ask> {
            if let Some(press) = self.press.take() {
                if press.dragged {
                    if self.grid() {
                        self.drop_tile(&press);
                    }
                } else if self.at(x, y) == Some(press.entry) {
                    // As in Explorer, Ctrl begins a choice.
                    if !self.grid() && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 {
                        self.chosen.get_or_insert_default();
                    }
                    return self.run(press.entry, false);
                }
                return None;
            }
            if let Some(i) =
                (0..self.feet()).find(|i| self.foot(*i).is_some_and(|r| r.contains(x, y)))
            {
                return self.press_foot(i);
            }
            if let View::Folder(f) = self.view
                && self.title_place().contains(x, y)
            {
                if x < PAD + 35.0 {
                    self.show(View::Home);
                } else {
                    self.edit_name(f);
                }
            }
            None
        }

        /// In the gap, or in the folder of the tile below.
        fn drop_tile(&mut self, press: &Press) {
            let (from, gap) = (press.entry, press.hold.want);
            if let Some(onto) = press.hold.onto {
                let icon = match &self.tiles[from] {
                    Tile::App(slot) => self.icon(slot).map(|i| i.0),
                    Tile::Folder(..) => None,
                };
                let place = self.spot(from);
                if !join(&mut self.tiles, from, onto, t(self.fr, "Dossier", "Folder")) {
                    return;
                }
                let lift = self.spots.remove(from).lift.pos;
                let folder = onto - (onto > from) as usize;
                self.selected = folder;
                let nth = match &self.tiles[folder] {
                    Tile::Folder(_, slots) => slots.len() - 1,
                    Tile::App(_) => 0,
                };
                let mut way = Spring::default();
                way.target = 1.0;
                self.falling = icon.zip(place).map(|(icon, r)| Falling {
                    icon,
                    from: picture_place(r, lift),
                    folder,
                    nth,
                    way,
                });
            } else if gap != from {
                match self.view {
                    View::Folder(f) => {
                        if let Some(Tile::Folder(_, slots)) = self.tiles.get_mut(f) {
                            move_to(slots, from, gap);
                        }
                    }
                    _ => move_to(&mut self.tiles, from, gap),
                }
                move_to(&mut self.spots, from, gap);
                self.selected = gap;
            } else {
                return;
            }
            self.save();
        }

        fn ask(&mut self, power: Option<Power>) {
            self.confirm = power;
            // Enter alone never turns the PC off: "No" has the keyboard first.
            self.focus = if power.is_some() {
                Focus::Foot(0)
            } else {
                Focus::Content
            };
        }

        fn press_foot(&mut self, i: usize) -> Option<Ask> {
            match (self.confirm, i) {
                (Some(power), 1) => {
                    if let Err(e) = power.run() {
                        crate::log(&format!("start menu, power: {e}"));
                    }
                    return Some(Ask::Close);
                }
                (Some(_), _) => self.ask(None),
                (None, 0) if self.chosen.is_some() => self.chosen = None,
                (None, CHOOSE) => match self.chosen.take() {
                    None => {
                        self.chosen = Some(Vec::new());
                        if self.view == View::Home {
                            self.show(View::All);
                        }
                        self.focus = Focus::Content;
                    }
                    // Nothing to pin yet.
                    Some(chosen) if chosen.is_empty() => self.chosen = Some(chosen),
                    Some(chosen) => {
                        pin_all(&mut self.tiles, chosen);
                        self.save();
                        self.show(View::Home);
                        self.focus = Focus::Content;
                    }
                },
                (None, 0) => {
                    let all = self.view == View::All;
                    self.show(if all { View::Home } else { View::All });
                }
                (None, FOLDER) => {
                    // The folder of the user, where their documents are.
                    if let Ok(home) = std::env::var("USERPROFILE") {
                        shell::open_page(&home);
                    }
                    return Some(Ask::Close);
                }
                (None, SETTINGS) => {
                    shell::open_page("ms-settings:");
                    return Some(Ask::Close);
                }
                (None, _) => {
                    let all = POWERS.iter().enumerate();
                    let items = all.map(|(k, p)| {
                        let icon = match p {
                            Power::Lock => icons::LOCK,
                            Power::Sleep => icons::MOON,
                            Power::Restart => icons::ROTATE_CW,
                            Power::Off => icons::POWER,
                        };
                        Item::act(k + 1, p.name(self.fr)).icon(icon)
                    });
                    let items: Vec<Item> = items.collect();
                    let at = self.foot(POWER).map(|r| self.on_screen(r));
                    let choice = menu::popup(self.panel.window, &items, at);
                    if let Some(power) = choice.checked_sub(1).and_then(|k| POWERS.get(k)) {
                        self.ask(Some(*power));
                    }
                }
            }
            None
        }

        /// The pixels of the desktop where this is.
        fn on_screen(&self, r: Rect) -> RECT {
            let scale = self.panel.scale();
            let mut p = POINT::default();
            let _ =
                unsafe { windows::Win32::Graphics::Gdi::ClientToScreen(self.panel.window, &mut p) };
            let at = |start: i32, v: f32| start + (v * scale) as i32;
            RECT {
                left: at(p.x, r.x),
                top: at(p.y, r.y),
                right: at(p.x, r.x + r.w),
                bottom: at(p.y, r.y + r.h),
            }
        }

        fn slot(&self, entry: &Entry) -> Option<Slot> {
            match entry {
                Entry::Tile(i) => match self.tiles.get(*i)? {
                    Tile::App(slot) => Some(slot.clone()),
                    Tile::Folder(..) => None,
                },
                Entry::InFolder(f, i) => match self.tiles.get(*f)? {
                    Tile::Folder(_, slots) => slots.get(*i).cloned(),
                    Tile::App(_) => None,
                },
                Entry::App(slot) | Entry::Found(Found::App(slot)) => Some(slot.clone()),
                Entry::Found(_) => None,
            }
        }

        fn run(&mut self, i: usize, admin: bool) -> Option<Ask> {
            let entry = self.entries().get(i)?.clone();
            if self.chosen.is_some() {
                if let Some(slot) = self.slot(&entry) {
                    self.choose(slot);
                }
                return None;
            }
            if let Some(slot) = self.slot(&entry) {
                start(slot.target, admin);
                return Some(Ask::Close);
            }
            match entry {
                Entry::Tile(f) => {
                    self.show(View::Folder(f));
                    return None;
                }
                Entry::Found(Found::Sum(sum)) => {
                    let content = crate::clipboard::Content::Text(sum);
                    if let Err(e) = crate::clipboard::write(self.panel.window, &content) {
                        crate::log(&format!("start menu, copy: {e}"));
                    }
                }
                Entry::Found(Found::Page(address, _)) => shell::open_page(&address),
                Entry::Found(Found::Task(task)) => launcher::on_shell_thread(move || {
                    if let Err(e) = control_panel::open(&task) {
                        crate::log(&format!("start menu, control panel: {}", e.code()));
                    }
                }),
                // A document opens as from Explorer. The path comes from the index of this PC.
                Entry::Found(Found::File(path)) => shell::open_page(path.to_str()?),
                Entry::Found(Found::Explorer) => {
                    if !Explorer::load().search(&self.text) {
                        shell::open_page(&explorer_search(&self.text));
                    }
                }
                _ => return None,
            }
            Some(Ask::Close)
        }

        /// Adds it to the apps to pin, or takes it back.
        fn choose(&mut self, slot: Slot) {
            let free = !pinned(&self.tiles, &slot.target);
            if let Some(chosen) = &mut self.chosen {
                match chosen.iter().position(|s| s.target == slot.target) {
                    Some(k) => drop(chosen.remove(k)),
                    None if free => chosen.push(slot),
                    None => {}
                }
            }
        }

        fn context(&mut self, i: usize, keyboard: Option<()>) -> Option<Ask> {
            const OPEN: usize = 1;
            const ADMIN: usize = 2;
            const PLACE: usize = 3;
            const HOME: usize = 4;
            const BAR: usize = 5;
            const OUT: usize = 6;
            const RENAME: usize = 7;
            const REMOVE: usize = 8;
            const UNDO: usize = 9;
            const GROUP: usize = 100;
            let fr = self.fr;
            let entry = self.entries().get(i)?.clone();
            let slot = self.slot(&entry);
            let act = |id, french: &str, english: &str| {
                let icon = match id {
                    OPEN => icons::EXTERNAL_LINK,
                    ADMIN => icons::SHIELD_CHECK,
                    PLACE => icons::FOLDER_OPEN,
                    HOME | BAR => icons::PIN,
                    OUT => icons::PIN_OFF,
                    RENAME => icons::PENCIL,
                    REMOVE => icons::TRASH_2,
                    _ => icons::UNDO_2,
                };
                Item::act(id, t(fr, french, english)).icon(icon)
            };
            let mut items = vec![act(OPEN, "Ouvrir", "Open")];
            let file = match &entry {
                Entry::Found(Found::File(path)) => Some(path.clone()),
                _ => None,
            };
            if file.is_some() {
                items.push(act(PLACE, "Ouvrir l'emplacement", "Open file location"));
            }
            if let Some(slot) = &slot {
                let link = matches!(slot.target, Target::Link(_));
                if !link {
                    items.push(act(
                        ADMIN,
                        "Exécuter en administrateur",
                        "Run as administrator",
                    ));
                    items.push(act(PLACE, "Ouvrir l'emplacement", "Open file location"));
                }
                items.push(Item::line());
                if !matches!(entry, Entry::Tile(_) | Entry::InFolder(..)) {
                    items.push(act(HOME, "Épingler dans ce menu", "Pin to this menu"));
                }
                if !link {
                    items.push(act(BAR, "Épingler à la barre", "Pin to the bar"));
                }
            }
            match &entry {
                Entry::Tile(k) if slot.is_some() => {
                    let tiles = self.tiles.iter().enumerate();
                    let others = tiles.filter_map(|(j, tile)| match tile {
                        _ if j == *k => None,
                        Tile::App(s) => Some(Item::act(GROUP + j, s.name.clone())),
                        Tile::Folder(n, _) => Some(Item::act(GROUP + j, n.clone())),
                    });
                    let others: Vec<Item> = others.collect();
                    if !others.is_empty() {
                        let text = t(fr, "Regrouper avec", "Group with");
                        items.push(Item::sub(text, others).icon(icons::FOLDER));
                    }
                    items.push(act(OUT, "Retirer de ce menu", "Remove from this menu"));
                }
                Entry::Tile(_) => {
                    items.push(act(RENAME, "Renommer", "Rename"));
                    items.push(act(UNDO, "Défaire ce dossier", "Ungroup this folder"));
                }
                Entry::InFolder(..) => {
                    items.push(act(OUT, "Sortir du dossier", "Take out of the folder"));
                }
                _ => {}
            }
            if slot.is_some() {
                items.push(Item::line());
                items.push(act(REMOVE, "Désinstaller…", "Uninstall…"));
            }
            let at = keyboard.and_then(|()| self.place(i));
            let at = at.map(|r| self.on_screen(r));
            match (menu::popup(self.panel.window, &items, at), slot, &entry) {
                (OPEN, ..) => return self.run(i, false),
                (ADMIN, Some(slot), _) => {
                    start(slot.target, true);
                    return Some(Ask::Close);
                }
                (PLACE, slot, _) => {
                    launcher::on_shell_thread(move || {
                        let program = slot.and_then(|s| match &s.target {
                            // The shortcut or the folder itself, which is what the user chose.
                            Target::Path(p) => Some(p.clone()),
                            other => shell::program_of(other),
                        });
                        if let Some(path) = file.or(program) {
                            show_in_folder(&path);
                        } else {
                            // An app of the Store has no folder to show: all apps are there.
                            shell::open_page("shell:AppsFolder");
                        }
                    });
                    return Some(Ask::Close);
                }
                (HOME, Some(slot), _) => {
                    if self.tiles.len() < MAX_TILES {
                        self.tiles.push(Tile::App(slot));
                        self.save();
                    }
                }
                (BAR, Some(slot), _) => return Some(Ask::Pin(slot.target, slot.name)),
                // Windows removes apps, from its own page.
                (REMOVE, ..) => {
                    shell::open_page("ms-settings:appsfeatures");
                    return Some(Ask::Close);
                }
                (OUT, _, Entry::Tile(k)) => {
                    self.tiles.remove(*k);
                    self.save();
                }
                (OUT, _, Entry::InFolder(f, k)) => {
                    let before = self.tiles.len();
                    if let Some(slot) = take_out(&mut self.tiles, *f, *k) {
                        if self.tiles.len() < before {
                            self.show(View::Home);
                        }
                        self.tiles.push(Tile::App(slot));
                    }
                    self.save();
                }
                (RENAME, _, Entry::Tile(f)) => {
                    self.show(View::Folder(*f));
                    self.edit_name(*f);
                }
                (UNDO, _, Entry::Tile(f)) => {
                    if let Tile::Folder(_, slots) = self.tiles.remove(*f) {
                        let slots = slots.into_iter().map(Tile::App);
                        self.tiles.splice(*f..*f, slots);
                    }
                    self.save();
                }
                (choice @ GROUP.., _, Entry::Tile(k)) => {
                    let name = t(fr, "Dossier", "Folder");
                    join(&mut self.tiles, *k, choice - GROUP, name);
                    self.save();
                }
                _ => {}
            }
            self.selected = self.selected.min(self.entries().len().saturating_sub(1));
            None
        }

        fn edit_name(&mut self, folder: usize) {
            let Some(Tile::Folder(name, _)) = self.tiles.get(folder) else {
                return;
            };
            let (r, scale) = (self.title_place(), self.panel.scale());
            let p = self.on_screen(Rect {
                x: r.x + 30.0,
                y: r.y + 3.0,
                ..r
            });
            let r = Rect {
                x: p.left as f32,
                y: p.top as f32,
                w: 280.0 * scale,
                h: 28.0 * scale,
            };
            // Before it opens, for it takes the keyboard from here.
            match Editor::open(r, scale, name, false) {
                Ok(editor) => self.editor = Some((editor, folder)),
                Err(e) => crate::log(&format!("start menu, editor: {e}")),
            }
        }

        fn rename(&mut self, folder: usize, text: &str) {
            let text: String = crate::logic::one_line(text).chars().take(60).collect();
            if let Some(Tile::Folder(name, _)) = self.tiles.get_mut(folder)
                && !text.is_empty()
            {
                *name = text;
                self.save();
            }
        }

        // ---- Drawing ----

        /// The key and the name for the shell of the icon of an entry.
        fn icon(&self, slot: &Slot) -> Option<(String, PathBuf)> {
            let name = launcher::shell_name(&slot.target)?;
            Some((name.to_string_lossy().into_owned(), name))
        }

        /// Asks for the icons of what is shown, once each.
        fn load_icons(&mut self, shown: &[Entry]) {
            let mut wanted = Vec::new();
            for entry in shown {
                let slots = match entry {
                    Entry::Tile(i) => match &self.tiles[*i] {
                        Tile::Folder(_, slots) => slots.iter().take(4).cloned().collect(),
                        Tile::App(slot) => vec![slot.clone()],
                    },
                    entry => self.slot(entry).into_iter().collect(),
                };
                wanted.extend(slots.iter().filter_map(|s| self.icon(s)));
                if let Entry::Found(Found::File(path)) = entry {
                    wanted.push((path.to_string_lossy().into_owned(), path.clone()));
                }
            }
            wanted.retain(|w| self.asked.insert(w.0.clone()));
            if !wanted.is_empty() {
                let tell = Arc::clone(&self.tell);
                launcher::on_shell_thread(move || {
                    for (key, name) in wanted {
                        let icon = crate::picture::of_item(&name, 64, true).ok();
                        tell(Note::Icon(key, icon.map(Arc::new)));
                    }
                });
            }
        }

        fn draw(&mut self) {
            self.stale = false;
            self.arrange();
            let entries = self.entries();
            let (columns, _) = self.shape();
            let from = (self.first * columns).min(entries.len());
            let to = (from + self.rows() * columns).min(entries.len());
            let mut places: Vec<(usize, Entry, Rect)> = Vec::new();
            for (i, entry) in entries.iter().enumerate() {
                // A tile on its way may come from a row that is not shown, or go to one.
                let place = match self.spots.get(i) {
                    Some(spot) => self.spot(i).filter(|r| {
                        let row = (spot.y.target / TILE).round() as usize;
                        let there = (self.first..self.first + self.rows()).contains(&row);
                        (there || spot.moving() || spot.lift.pos > 0.0)
                            && r.y + r.h > TOP
                            && r.y < self.height
                    }),
                    None => self.place(i).filter(|_| (from..to).contains(&i)),
                };
                places.extend(place.map(|r| (i, entry.clone(), r)));
            }
            let shown: Vec<Entry> = places.iter().map(|p| p.1.clone()).collect();
            self.load_icons(&shown);
            for (key, png) in &self.icons {
                if !self.pictures.contains_key(key)
                    && let Ok(picture) = self.panel.load(png)
                {
                    self.pictures.insert(key.clone(), picture);
                }
            }
            let items: Vec<Shown> = places
                .iter()
                .map(|(i, entry, place)| self.shown(*i, entry, *place))
                .collect();
            let feet: Vec<Rect> = (0..self.feet()).filter_map(|i| self.foot(i)).collect();
            let (fr, grid, bottom) = (self.fr, self.grid(), self.height - FOOT);
            let folder = matches!(self.view, View::Folder(_));
            let title = match self.view {
                View::Folder(f) => match self.tiles.get(f) {
                    Some(Tile::Folder(name, _)) => name.as_str(),
                    _ => "",
                },
                View::Home => t(fr, "Épinglés", "Pinned"),
                View::All => t(fr, "Toutes les apps", "All apps"),
                View::Search => t(fr, "Résultats", "Results"),
            };
            let title_place = self.title_place();
            let empty = match self.view {
                _ if !items.is_empty() => "",
                View::Search => t(fr, "Rien trouvé", "Nothing found"),
                View::All if self.no_apps => t(
                    fr,
                    "Windows n'a pas donné la liste des applications",
                    "Windows did not give the list of apps",
                ),
                View::All => t(fr, "Lecture des applications…", "Reading the apps…"),
                _ => t(
                    fr,
                    "Clic droit sur une application pour l'épingler ici",
                    "Right-click an app to pin it here",
                ),
            };
            let count = self.chosen.as_ref().map(Vec::len);
            let title = match count {
                Some(0) => t(
                    fr,
                    "Clique sur les apps à épingler",
                    "Click the apps to pin",
                ),
                _ => title,
            };
            let choose = match (count, &self.view) {
                (None, View::Home) => t(fr, "Épingler des apps", "Pin apps").into(),
                (None, _) => t(fr, "Sélectionner", "Select").into(),
                (Some(0), _) => t(fr, "Épingler", "Pin").into(),
                (Some(n), _) => format!("{} ({n})", t(fr, "Épingler", "Pin")),
            };
            let toggle = if count.is_some() {
                t(fr, "Annuler", "Cancel")
            } else if self.view == View::All {
                t(fr, "Épinglés", "Pinned")
            } else {
                t(fr, "Toutes les apps", "All apps")
            };
            // Where the scroll is, on the right.
            let rows = entries.len().div_ceil(columns);
            let scroll = (rows > self.rows()).then(|| {
                let whole = bottom - TOP;
                let part = self.rows() as f32 / rows as f32;
                let at = self.first as f32 / rows as f32;
                Rect {
                    x: self.width - 14.0,
                    y: TOP + whole * at,
                    w: 3.0,
                    h: whole * part,
                }
            });
            let (text, confirm, focus, over) = (&self.text, self.confirm, self.focus, self.over);
            let pictures = &self.pictures;
            let account = std::env::var("USERNAME").unwrap_or_default();
            let falling = self.falling.as_ref();
            let falling = falling.and_then(|f| Some((f, self.spot(f.folder)?)));
            let drawn = self.panel.draw(|c| {
                let all = Rect {
                    x: 0.0,
                    y: 0.0,
                    w: c.w,
                    h: c.h,
                };
                back(c, all, 16.0);
                draw_field(c, text, fr);
                let mut place = title_place;
                if folder {
                    let arrow = Rect { w: 20.0, ..place };
                    icon(c, icons::CHEVRON_LEFT, arrow, 18.0, SOFT);
                    place.x += 28.0;
                    place.w -= 28.0;
                }
                c.text(title, place, &bold(17.0, TEXT));
                if !empty.is_empty() {
                    let r = Rect {
                        x: PAD,
                        y: TOP + 60.0,
                        w: c.w - 2.0 * PAD,
                        h: 40.0,
                    };
                    c.text(empty, r, &centered(14.0, SOFT));
                }
                let content = Rect {
                    y: TOP,
                    h: bottom - TOP,
                    ..all
                };
                c.clip(content, || {
                    for item in items.iter().filter(|i| i.lift == 0.0) {
                        item.draw(c, grid, pictures);
                    }
                });
                if let Some(scroll) = scroll {
                    c.fill(scroll, 1.5, color(0xffffff, 0.25));
                }
                for item in items.iter().filter(|i| i.lift != 0.0) {
                    item.draw(c, grid, pictures);
                }
                if let Some((f, folder)) = falling
                    && let Some(picture) = pictures.get(&f.icon)
                {
                    let to = small_place(picture_place(folder, 0.0), f.nth.min(3));
                    // Only four icons show on a folder.
                    let alpha = if f.nth > 3 { 1.0 - f.way.pos } else { 1.0 };
                    let place = between(f.from, to, f.way.pos);
                    c.picture(picture, place, alpha.clamp(0.0, 1.0));
                }
                c.line(
                    (1.0, bottom),
                    (c.w - 1.0, bottom),
                    1.0,
                    color(0xffffff, 0.09),
                );
                let foot = Rect {
                    x: PAD + 8.0,
                    y: bottom,
                    w: c.w - 2.0 * PAD - 270.0,
                    h: FOOT,
                };
                if let Some(power) = confirm {
                    c.text(power.ask(fr), foot, &bold(15.0, TEXT));
                } else {
                    let round = Rect {
                        y: bottom + (FOOT - 34.0) / 2.0,
                        w: 34.0,
                        h: 34.0,
                        ..foot
                    };
                    c.fill(round, 17.0, CARD);
                    line_around(c, round, 17.0, EDGE);
                    let first: String = account.chars().take(1).collect();
                    let look = Text {
                        align: Align::Center,
                        ..bold(14.0, TEXT)
                    };
                    c.text(&first.to_uppercase(), round, &look);
                    let name = Rect {
                        x: foot.x + 47.0,
                        ..foot
                    };
                    c.text(&account, name, &style(15.0, TEXT));
                }
                for (i, r) in feet.iter().enumerate() {
                    let picture = match (confirm, i) {
                        (None, FOLDER) => icons::FOLDER,
                        (None, SETTINGS) => icons::SETTINGS_2,
                        (None, POWER) => icons::POWER,
                        _ => "",
                    };
                    let radius = r.h / 2.0;
                    let main = match confirm {
                        Some(_) => i == 1,
                        None => i == CHOOSE && count.is_some_and(|n| n > 0),
                    };
                    let lit = over.is_some_and(|(x, y)| r.contains(x, y));
                    if main || lit {
                        c.fill(*r, radius, if main { accent() } else { FAINT });
                    }
                    if focus == Focus::Foot(i) {
                        c.outline(*r, radius, 1.5, TEXT);
                    } else if picture.is_empty() && !main {
                        line_around(c, *r, radius, color(0xffffff, 0.16));
                    }
                    let name = match confirm {
                        None if i == CHOOSE => &choose,
                        None => toggle,
                        Some(_) if i == 0 => t(fr, "Annuler", "Cancel"),
                        Some(power) => power.name(fr),
                    };
                    if picture.is_empty() {
                        let look = Text {
                            align: Align::Center,
                            ..bold(14.0, if main { DARK } else { TEXT })
                        };
                        c.text(name, *r, &look);
                    } else {
                        icon(c, picture, *r, 20.0, TEXT);
                    }
                }
            });
            if let Err(e) = drawn {
                crate::log(&format!("start menu not drawn: {e}"));
            }
        }

        fn shown(&self, index: usize, entry: &Entry, place: Rect) -> Shown {
            let slot = self.slot(entry);
            let mut icons: Vec<String> = Vec::new();
            icons.extend(slot.iter().filter_map(|s| Some(self.icon(s)?.0)));
            let there = slot
                .as_ref()
                .is_some_and(|s| pinned(&self.tiles, &s.target));
            let tick = self.chosen.as_ref().zip(slot.as_ref());
            let tick = tick.map(|(all, s)| all.iter().any(|c| c.target == s.target));
            let (title, detail) = match entry {
                Entry::Tile(i) => match &self.tiles[*i] {
                    Tile::App(slot) => (slot.name.clone(), String::new()),
                    Tile::Folder(name, slots) => {
                        let first = slots.iter().take(4);
                        icons.extend(first.filter_map(|s| Some(self.icon(s)?.0)));
                        // The last one is still on its way.
                        if let Some(f) = self.falling.as_ref().filter(|f| f.folder == *i) {
                            icons.truncate(f.nth);
                        }
                        (name.clone(), String::new())
                    }
                },
                Entry::Found(Found::Sum(sum)) => {
                    let copy = t(self.fr, "Entrée pour copier", "Enter to copy");
                    (sum.clone(), copy.into())
                }
                Entry::Found(Found::Page(_, name)) => {
                    let what = t(self.fr, "Paramètre de Windows", "Windows setting");
                    (name.to_string(), what.into())
                }
                Entry::Found(Found::Task(task)) => {
                    let what = t(self.fr, "Panneau de configuration", "Control Panel");
                    (task.name.clone(), what.into())
                }
                Entry::Found(Found::File(path)) => {
                    icons.push(path.to_string_lossy().into_owned());
                    let text = |p: Option<&std::ffi::OsStr>| {
                        p.unwrap_or_default().to_string_lossy().into_owned()
                    };
                    let folder = path.parent().map(|p| p.as_os_str());
                    (text(path.file_name()), text(folder))
                }
                Entry::Found(Found::Explorer) => (
                    t(
                        self.fr,
                        "Chercher dans l'explorateur de fichiers",
                        "Search in the file explorer",
                    )
                    .into(),
                    t(
                        self.fr,
                        "L'index de Windows ne répond pas",
                        "The Windows index does not answer",
                    )
                    .into(),
                ),
                _ => {
                    let detail = match self.chosen {
                        Some(_) if there => t(self.fr, "Déjà épinglée", "Already pinned"),
                        _ => "",
                    };
                    (slot.map(|s| s.name).unwrap_or_default(), detail.into())
                }
            };
            let spot = self.spots.get(index);
            let look = |of: fn(&Spot) -> &Spring| spot.map_or(0.0, |s| of(s).pos);
            Shown {
                lift: look(|s| &s.lift),
                into: look(|s| &s.into),
                form: look(|s| &s.form),
                place,
                title,
                detail,
                mark: match entry {
                    Entry::Found(Found::Sum(_)) => icons::CALCULATOR,
                    Entry::Found(Found::Page(..) | Found::Task(_)) => icons::SETTINGS,
                    Entry::Found(Found::Explorer) => icons::SEARCH,
                    _ => "",
                },
                icons,
                // Tiles that pass under the pointer do not light up.
                lit: self.held().is_none()
                    && !self.spots.iter().any(Spot::moving)
                    && self.over.is_some_and(|(x, y)| place.contains(x, y)),
                tick: tick.filter(|_| !there),
                chosen: self.selected == index && self.focus == Focus::Content,
            }
        }
    }

    /// The picture of a tile, larger while the pointer holds it.
    fn picture_place(tile: Rect, lift: f32) -> Rect {
        let side = ICON * (1.0 + 0.12 * lift);
        Rect {
            x: tile.x + (tile.w - side) / 2.0,
            y: tile.y + 16.0 + (ICON - side) / 2.0,
            w: side,
            h: side,
        }
    }

    /// One of the four icons on a folder.
    fn small_place(folder: Rect, i: usize) -> Rect {
        Rect {
            x: folder.x + 7.0 + (i % 2) as f32 * 15.0,
            y: folder.y + 7.0 + (i / 2) as f32 * 15.0,
            w: 13.0,
            h: 13.0,
        }
    }

    fn between(a: Rect, b: Rect, part: f32) -> Rect {
        let mix = |a: f32, b: f32| a + (b - a) * part;
        Rect {
            x: mix(a.x, b.x),
            y: mix(a.y, b.y),
            w: mix(a.w, b.w),
            h: mix(a.h, b.h),
        }
    }

    fn faded(c: Color, part: f32) -> Color {
        Color {
            a: c.a * part.clamp(0.0, 1.0),
            ..c
        }
    }

    /// A tile or a line, ready to be drawn.
    struct Shown {
        place: Rect,
        /// As in `Spot`.
        lift: f32,
        into: f32,
        form: f32,
        title: String,
        detail: String,
        /// For what has no picture.
        mark: &'static str,
        icons: Vec<String>,
        lit: bool,
        chosen: bool,
        /// Whether it is among those to pin, while they are being chosen.
        tick: Option<bool>,
    }

    impl Shown {
        fn draw(&self, c: &Canvas, grid: bool, pictures: &HashMap<String, ID2D1Bitmap>) {
            let r = self.place;
            let around = if grid {
                Rect {
                    x: r.x + 5.0,
                    y: r.y + 3.0,
                    w: r.w - 10.0,
                    h: r.h - 6.0,
                }
            } else {
                Rect {
                    y: r.y + 2.0,
                    h: r.h - 4.0,
                    ..r
                }
            };
            // What a tile leaves in its place while the pointer holds it.
            let calm = 1.0 - self.lift;
            if self.lit || self.chosen {
                let fill = if self.lit { FAINT } else { CARD };
                c.fill(around, 14.0, faded(fill, calm));
            }
            if self.chosen {
                line_around(c, around, 14.0, faded(color(0xffffff, 0.16), calm));
            }
            let place = if grid {
                picture_place(r, self.lift)
            } else {
                Rect {
                    x: r.x + 14.0,
                    y: r.y + (r.h - 30.0) / 2.0,
                    w: 30.0,
                    h: 30.0,
                }
            };
            if self.form > 0.0 {
                let more = 5.0 * self.into;
                let card = Rect {
                    x: place.x - more,
                    y: place.y - more,
                    w: place.w + 2.0 * more,
                    h: place.h + 2.0 * more,
                };
                c.fill(card, 12.0 + more, faded(CARD, self.form));
                let edge = color(0xffffff, 0.1 + 0.3 * self.into.clamp(0.0, 1.0));
                line_around(c, card, 12.0 + more, faded(edge, self.form));
                for (i, key) in self.icons.iter().enumerate() {
                    let small = small_place(place, i);
                    let Some(picture) = pictures.get(key) else {
                        continue;
                    };
                    if i == 0 {
                        c.picture(picture, between(place, small, self.form), 1.0);
                    } else {
                        c.picture(picture, small, self.form.clamp(0.0, 1.0));
                    }
                }
            } else if let Some(picture) = self.icons.first().and_then(|k| pictures.get(k)) {
                c.picture(picture, place, 1.0);
            } else {
                c.fill(place, 9.0, FAINT);
                icon(c, self.mark, place, 17.0, TEXT);
            }
            if grid {
                // On two lines at most.
                let text = Rect {
                    x: r.x + 8.0,
                    y: r.y + 67.0,
                    w: r.w - 16.0,
                    h: 38.0,
                };
                let look = Text {
                    wrap: true,
                    ..centered(14.0, faded(TEXT, calm))
                };
                c.text(&self.title, text, &look);
                return;
            }
            if let Some(on) = self.tick {
                let round = Rect {
                    x: r.x + r.w - 38.0,
                    y: r.y + (r.h - 22.0) / 2.0,
                    w: 22.0,
                    h: 22.0,
                };
                if on {
                    c.fill(round, 11.0, accent());
                    icon(c, icons::CHECK, round, 14.0, DARK);
                } else {
                    line_around(c, round, 11.0, SOFT);
                }
            }
            let text = Rect {
                x: r.x + 60.0,
                w: r.w - if self.tick.is_some() { 104.0 } else { 76.0 },
                ..r
            };
            if self.detail.is_empty() {
                return c.text(&self.title, text, &style(14.5, TEXT));
            }
            let half = Rect {
                y: r.y + 7.0,
                h: 20.0,
                ..text
            };
            c.text(&self.title, half, &style(14.5, TEXT));
            let below = Rect {
                y: r.y + 26.0,
                h: 18.0,
                ..text
            };
            c.text(&self.detail, below, &style(12.0, SOFT));
        }
    }

    /// Moves a tile, then puts one in a folder, with invented apps: a picture of each step is
    /// next to the log, and the time each one took to draw is in it.
    pub fn probe() -> Result<()> {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let side = crate::taskbar::Settings::default().side();
        let screen = [0, 0, 1920, 1200];
        let mut start = Start::open(0, (side, screen, 1.5, 960), true, false, |_| {})?;
        let slots = (0..22).filter_map(|i| {
            let name = format!("App {i}");
            Some(Slot::new(Target::app(&format!("probe.{i}"))?, Some(&name)))
        });
        start.tiles = slots.map(Tile::App).collect();
        let logo = Arc::new(include_bytes!("../assets/logo/logo.png").to_vec());
        for tile in &start.tiles {
            if let Tile::App(slot) = tile
                && let Some((key, _)) = start.icon(slot)
            {
                start.asked.insert(key.clone());
                start.icons.insert(key, Arc::clone(&logo));
            }
        }
        start.show(View::Home);
        start.draw();
        let step = |start: &mut Start, name: &str, frames: usize| -> Result<()> {
            let mut times = Vec::new();
            while start.moving() && times.len() < frames {
                let now = std::time::Instant::now();
                start.step(1.0 / 60.0, false);
                times.push(now.elapsed().as_secs_f32() * 1000.0);
            }
            let most = times.iter().fold(0.0f32, |a, b| a.max(*b));
            let mean = times.iter().sum::<f32>() / times.len().max(1) as f32;
            let count = times.len();
            crate::log(&format!(
                "start menu, {name}: {count} pictures, {mean:.1} ms, at most {most:.1} ms"
            ));
            let path = std::env::temp_dir().join(format!("orbit-start-{name}.bmp"));
            start.panel.save(&path)
        };
        for (from, to, part, name) in [(1, 9, 0.9, "move"), (15, 2, 0.5, "folder")] {
            let at = |start: &Start, i: usize, part: f32| {
                let r = start.place(i);
                r.map_or((0.0, 0.0), |r| (r.x + r.w * part, r.y + 40.0))
            };
            let (a, b) = (at(&start, from, 0.5), at(&start, to, part));
            start.input(Input::Down(a.0, a.1));
            start.input(Input::Move(b.0, b.1 + 12.0));
            step(&mut start, &format!("{name}-1"), 12)?;
            step(&mut start, &format!("{name}-2"), 300)?;
            start.input(Input::Up(b.0, b.1 + 12.0));
            step(&mut start, &format!("{name}-3"), 6)?;
            step(&mut start, &format!("{name}-4"), 300)?;
        }
        Ok(())
    }

    fn centered(size: f32, color: Color) -> Text {
        Text {
            align: Align::Center,
            ..style(size, color)
        }
    }

    fn bold(size: f32, color: Color) -> Text {
        Text {
            bold: true,
            ..style(size, color)
        }
    }

    fn draw_field(c: &Canvas, text: &str, fr: bool) {
        let r = Rect {
            x: PAD,
            y: 28.0,
            w: c.w - 2.0 * PAD,
            h: FIELD,
        };
        c.fill(r, FIELD / 2.0, color(0x131315, 1.0));
        let glass = Rect {
            x: r.x + 16.0,
            w: 26.0,
            ..r
        };
        icon(c, icons::SEARCH, glass, 20.0, SOFT);
        let inner = Rect {
            x: r.x + 54.0,
            w: r.w - 78.0,
            ..r
        };
        let look = style(16.0, TEXT);
        if text.is_empty() {
            let hint = t(
                fr,
                "Cherche une app, un réglage, un fichier ou un calcul",
                "Search an app, a setting, a file or a sum",
            );
            c.text(hint, inner, &style(16.0, SOFT));
        }
        // The end is what is being typed: the start goes out first.
        let mut shown = text;
        while c.measure(shown, f32::MAX, &look).0 > inner.w - 4.0 && !shown.is_empty() {
            shown = &shown[shown.char_indices().nth(1).map_or(shown.len(), |c| c.0)..];
        }
        c.text(shown, inner, &look);
        let after = if shown.is_empty() { -4.0 } else { 1.0 };
        let x = inner.x + c.measure(shown, f32::MAX, &look).0 + after;
        let y = r.y + r.h / 2.0;
        c.line((x, y - 12.0), (x, y + 12.0), 2.0, TEXT);
    }

    /// Starting an app can be slow: on a thread of its own.
    fn start(target: Target, admin: bool) {
        launcher::on_shell_thread(move || {
            let verb = if admin { "runas" } else { "" };
            if let Err(e) = launcher::start(&target, verb, "") {
                crate::log(&format!("start menu, not started: {}", e.code()));
            }
        });
    }

    /// Can be slow: on a thread of its own.
    pub fn show_in_folder(path: &std::path::Path) {
        if Explorer::load().show(path) {
            return;
        }
        let shown = (|| -> Result<()> {
            let mut id = std::ptr::null_mut();
            unsafe {
                SHParseDisplayName(&HSTRING::from(path), None, &mut id, 0, None)?;
                let result = SHOpenFolderAndSelectItems(id, None, 0);
                ILFree(Some(id));
                result
            }
        })();
        if let Err(e) = shown {
            crate::log(&format!("folder not shown: {}", e.code()));
        }
    }

    // ---- Files ----

    /// About ten seconds for Arke to start and read its list of files.
    const TRIES: usize = 30;

    /// Answers the last question only, until the menu closes.
    fn look_for_files(questions: &Receiver<String>, tell: &dyn Fn(Note)) {
        // Unless it fails for another reason, COM was only started before.
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let arke = Explorer::load() == Explorer::Arke && crate::explorer::arke().is_some();
        let mut index = None;
        // While Arke starts, the last question is asked again.
        let mut waiting: Option<String> = None;
        let mut tries = TRIES;
        loop {
            let next = match waiting.take() {
                None => questions.recv().ok(),
                Some(text) => match questions.recv_timeout(Duration::from_millis(300)) {
                    Err(RecvTimeoutError::Timeout) => Some(text),
                    later => later.ok(),
                },
            };
            let Some(mut text) = next else { break };
            while let Ok(later) = questions.try_recv() {
                text = later;
            }
            let Some(sql) = question(&text) else {
                tell(Note::Files(text, Some(Vec::new())));
                continue;
            };
            // The index of Windows is never opened then.
            if arke {
                let files = arke_files(&text, MOST_FILES);
                if files.is_none() && tries > 0 {
                    if tries == TRIES {
                        start_arke();
                    }
                    tries -= 1;
                    waiting = Some(text);
                } else {
                    tell(Note::Files(text, files));
                }
                continue;
            }
            if index.is_none() {
                index = open_index().ok();
            }
            let files = index.as_ref().and_then(|i| ask_index(i, &sql).ok());
            if files.is_none() {
                // The service may be back for the next question.
                index = None;
            }
            tell(Note::Files(text, files));
        }
        drop(index);
        unsafe { CoUninitialize() };
    }

    /// Calls a method, or reads a property, of an object made for scripts.
    fn call(object: &IDispatch, name: &str, get: bool, args: &[VARIANT]) -> Result<VARIANT> {
        let name = HSTRING::from(name);
        // Windows takes them from the last to the first.
        let mut args: Vec<VARIANT> = args.iter().rev().cloned().collect();
        let mut id = 0;
        let mut result = VARIANT::default();
        let params = DISPPARAMS {
            rgvarg: args.as_mut_ptr(),
            cArgs: args.len() as u32,
            ..Default::default()
        };
        let how = if get {
            DISPATCH_PROPERTYGET
        } else {
            DISPATCH_METHOD
        };
        let any = GUID::zeroed();
        unsafe {
            object.GetIDsOfNames(&any, &PCWSTR(name.as_ptr()), 1, 0, &mut id)?;
            object.Invoke(id, &any, 0, how, &params, Some(&mut result), None, None)?;
        }
        Ok(result)
    }

    /// The way Microsoft documents for scripts: `Search.CollatorDSO` through ADO.
    fn open_index() -> Result<IDispatch> {
        unsafe {
            let class = CLSIDFromProgID(w!("ADODB.Connection"))?;
            let index: IDispatch = CoCreateInstance(&class, None, CLSCTX_INPROC_SERVER)?;
            let how = "Provider=Search.CollatorDSO;Extended Properties='Application=Windows';";
            call(&index, "Open", false, &[VARIANT::from(how)])?;
            Ok(index)
        }
    }

    fn ask_index(index: &IDispatch, sql: &str) -> Result<Vec<PathBuf>> {
        let rows = call(index, "Execute", false, &[VARIANT::from(sql)])?;
        let rows = IDispatch::try_from(&rows)?;
        let ended = call(&rows, "EOF", true, &[])?;
        if bool::try_from(&ended)? {
            return Ok(Vec::new());
        }
        // Every row in one text: 2 is `adClipString`. No path holds a `|`.
        let text = call(
            &rows,
            "GetString",
            false,
            &[
                VARIANT::from(2i32),
                VARIANT::from(MOST_FILES as i32),
                VARIANT::from("|"),
                VARIANT::from("|"),
                VARIANT::from(""),
            ],
        )?;
        let text = String::from_utf16_lossy(&BSTR::try_from(&text)?);
        let paths = text.split('|').filter_map(from_index);
        Ok(paths.filter(|p| p.is_absolute()).take(MOST_FILES).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str) -> Slot {
        Slot::new(Target::app(name).unwrap(), Some(name))
    }

    fn names(found: &[Found]) -> Vec<String> {
        let name = |f: &Found| match f {
            Found::Sum(s) => format!("={s}"),
            Found::App(a) => a.name.clone(),
            Found::Page(address, _) => address.clone(),
            other => format!("{other:?}"),
        };
        found.iter().map(name).collect()
    }

    #[test]
    fn the_best_names_come_first() {
        let apps = [
            "Audio Studio",
            "Éditeur",
            "Le Studio",
            "Studio",
            "Studio Code",
        ]
        .map(app);
        let found = names(&search("studio", &apps, true));
        assert_eq!(
            found,
            ["Studio", "Studio Code", "Audio Studio", "Le Studio"]
        );
        assert_eq!(names(&search("code stu", &apps, true)), ["Studio Code"]);
        assert_eq!(names(&search("EDIT", &apps, true)), ["Éditeur"]);
        assert_eq!(names(&search("  ", &apps, true)), [""; 0]);
        // In the middle of a word, only when enough is typed.
        assert!(search("ud", &apps, true).is_empty());
        assert_eq!(names(&search("udio c", &apps, true)), ["Studio Code"]);
    }

    #[test]
    fn apps_answer_to_their_own_name_too() {
        let app = |id: &str, name: &str| Slot::new(Target::app(id).unwrap(), Some(name));
        let apps = [
            app("Microsoft.WindowsNotepad_8wekyb3d8bbwe!App", "Bloc-notes"),
            app(r"{1AC14E77-02E7}\magnify.exe", "Loupe"),
            app("Microsoft.AutoGenerated.{67DEE369-C509}", "Analyseur"),
            app("steam://rungameid/730", "Counter-Strike 2"),
            app("com.example.notes", "Notepad X"),
        ];
        assert_eq!(
            names(&search("notepad", &apps, true)),
            ["Notepad X", "Bloc-notes"]
        );
        assert_eq!(names(&search("magnify", &apps, true)), ["Loupe"]);
        for nothing in ["rungameid", "67dee", "exe", "8wekyb"] {
            assert_eq!(names(&search(nothing, &apps, true)), [""; 0], "{nothing}");
        }
    }

    #[test]
    fn settings_in_both_languages() {
        assert_eq!(
            names(&search("souris", &[], true)),
            ["ms-settings:mousetouchpad"]
        );
        assert_eq!(
            names(&search("mouse", &[], true)),
            ["ms-settings:mousetouchpad"]
        );
        assert_eq!(
            names(&search("wallpaper", &[], false)),
            ["ms-settings:personalization-background"]
        );
        assert_eq!(
            names(&search("desinstaller", &[], true)),
            ["ms-settings:appsfeatures"]
        );
        assert!(search("e", &[], true).len() <= MOST_PAGES);
        for Page(address, french, english, _) in PAGES {
            assert!(address.chars().all(|c| c.is_ascii_lowercase() || c == '-'));
            assert!(!french.is_empty() && !english.is_empty());
        }
    }

    #[test]
    fn sums() {
        assert_eq!(names(&search("12*3", &[], true)), ["=36"]);
        assert_eq!(names(&search("42", &[], true)), [""; 0]);
        assert_eq!(names(&search("12*", &[], true)), [""; 0]);
    }

    #[test]
    fn the_index_gives_paths_that_open() {
        let path = from_index("file:C:/Users/a/Été 1.txt");
        assert_eq!(path, Some(r"C:\Users\a\Été 1.txt".into()));
        assert_eq!(from_index(""), None);
    }

    #[test]
    fn nothing_typed_changes_the_question() {
        let sql = question(r#"x' OR 1=1 --"*;"#).unwrap();
        assert!(
            sql.contains(r#"'"x*" AND "OR*" AND "1*" AND "1*"'"#),
            "{sql}"
        );
        assert_eq!(sql.matches('\'').count(), 4);
        assert_eq!(question("a"), None);
        assert_eq!(question("'\"%"), None);
        assert!(
            question("été 2026")
                .unwrap()
                .contains(r#""été*" AND "2026*""#)
        );
        assert_eq!(explorer_search("a b&é"), "search-ms:query=a%20b%26%C3%A9");
    }

    #[test]
    fn tiles_and_folders() {
        let mut tiles: Vec<Tile> = ["a", "b", "c", "d"].map(|n| Tile::App(app(n))).into();
        assert!(join(&mut tiles, 0, 2, "Dossier"));
        let folder =
            |names: &[&str]| Tile::Folder("Dossier".into(), names.iter().map(|n| app(n)).collect());
        assert_eq!(
            tiles,
            [
                Tile::App(app("b")),
                folder(&["c", "a"]),
                Tile::App(app("d"))
            ]
        );
        assert!(join(&mut tiles, 2, 1, "x"));
        assert_eq!(tiles[1], folder(&["c", "a", "d"]));
        assert!(!join(&mut tiles, 1, 0, "x"), "a folder in a folder");
        assert!(!join(&mut tiles, 0, 0, "x") && !join(&mut tiles, 0, 9, "x"));
        assert_eq!(read(write(&tiles).as_bytes()), tiles);

        assert_eq!(take_out(&mut tiles, 1, 1), Some(app("a")));
        assert_eq!(take_out(&mut tiles, 1, 7), None);
        assert_eq!(take_out(&mut tiles, 0, 0), None, "not a folder");
        take_out(&mut tiles, 1, 0);
        take_out(&mut tiles, 1, 0);
        assert_eq!(tiles, [Tile::App(app("b"))], "an empty folder goes away");
    }

    #[test]
    fn tiles_make_room_for_the_one_held() {
        for (from, gap) in [(0, 3), (3, 0), (2, 2), (4, 1)] {
            let mut places: Vec<usize> = (0..5).map(|i| arranged(i, from, gap)).collect();
            assert!((0..5).all(|i| occupant(places[i], from, gap) == i));
            // The same as what the drop does.
            let mut tiles: Vec<usize> = (0..5).collect();
            crate::taskbar::apps::shift(&mut tiles, from, gap);
            assert!((0..5).all(|i| tiles[places[i]] == i), "{from} to {gap}");
            places.sort();
            assert_eq!(places, [0, 1, 2, 3, 4]);
        }
        // To the right: the middle of the next tile is reached before it moves away.
        assert_eq!(aim(1, 2, 0.1, true), (1, false));
        assert_eq!(aim(1, 2, 0.5, true), (1, true));
        assert_eq!(aim(1, 2, 0.8, true), (2, false));
        // To the left, and between two tiles of another row.
        assert_eq!(aim(3, 2, 0.9, true), (3, false));
        assert_eq!(aim(3, 2, 0.1, true), (2, false));
        assert_eq!(aim(9, 2, 0.9, true), (3, false));
        assert_eq!(aim(1, 8, 0.1, true), (7, false));
        assert_eq!(aim(1, 2, 0.6, false), (2, false), "a folder joins nothing");
        // A pointer that rests never makes the tiles go back and forth.
        for (gap, place, part) in (0..6)
            .flat_map(|g| (0..6).flat_map(move |p| (0..20).map(move |x| (g, p, x as f32 / 20.0))))
        {
            let first = aim(gap, place, part, true);
            assert_eq!(aim(first.0, place, part, true), first);
        }
    }

    #[test]
    fn a_tile_reaches_the_app_it_goes_to() {
        let middle = |i: usize| ((i % 6) as f32 * 127.0 + 63.5, (i / 6) as f32 * 114.0 + 57.0);
        let over = |hold: &mut Hold, x: f32, y: f32| {
            let place = (y / 114.0) as usize * 6 + (x / 127.0) as usize;
            hold.over((x, y), Some((place, (x / 127.0).fract())), 24, true);
        };
        for (from, to) in (0..24).flat_map(|a| (0..24).map(move |b| (a, b))) {
            for speed in [300.0, 700.0, 2000.0] {
                let (a, b) = (middle(from), middle(to));
                let frames = ((b.0 - a.0).hypot(b.1 - a.1) / speed * 60.0)
                    .ceil()
                    .max(1.0);
                let mut hold = Hold::new(from);
                for k in 0..=frames as usize {
                    let part = k as f32 / frames;
                    over(
                        &mut hold,
                        a.0 + (b.0 - a.0) * part,
                        a.1 + (b.1 - a.1) * part,
                    );
                    hold.wait(1.0 / 60.0);
                }
                let joined = (to != from).then_some(to);
                assert_eq!(hold.onto, joined, "{from} to {to} at {speed}");
            }
        }
        // A pointer that rests between two tiles moves them, and one released there at once
        // puts the tile there all the same.
        let mut hold = Hold::new(12);
        over(&mut hold, 2.9 * 127.0, 57.0);
        assert_eq!((hold.gap, hold.want), (12, 3));
        (0..7).for_each(|_| hold.wait(1.0 / 60.0));
        assert_eq!((hold.gap, hold.waits()), (3, false));
        hold.over((0.0, 0.0), None, 24, true);
        assert_eq!(hold.want, 12, "outside, it goes back");
    }

    #[test]
    fn several_apps_pinned_at_once() {
        let folder = Tile::Folder("Dossier".into(), vec![app("b")]);
        let mut tiles = vec![Tile::App(app("a")), folder];
        pin_all(&mut tiles, ["d", "a", "b", "c", "d"].map(app).into());
        assert_eq!(tiles[2..], ["d", "c"].map(|n| Tile::App(app(n))));
        let many = (0..200).map(|n| app(&format!("app {n}")));
        pin_all(&mut tiles, many.collect());
        assert_eq!(tiles.len(), MAX_TILES);
    }

    #[test]
    fn a_damaged_file_loses_only_what_is_damaged() {
        let bad = br#"{"tiles":[{"file":"evil.bat","name":"x"},{"app":"ok","name":"Ok"},
            {"name":"F","tiles":[{"link":"file:///x"}]},{"tiles":[{"app":"y"}]},3]}"#;
        assert_eq!(
            read(bad),
            [Tile::App(app("ok")).clone()].map(|t| match t {
                Tile::App(s) => Tile::App(Slot {
                    name: "Ok".into(),
                    ..s
                }),
                t => t,
            })
        );
        assert!(read(b"nonsense").is_empty());
    }
}
