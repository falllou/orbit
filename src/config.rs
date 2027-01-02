//! The settings of the whole app, in one readable file: `%APPDATA%\ilot\settings.json`.
//!
//! ```ignore
//! let mut config = Config::load(store::path(""));
//! let island = config.island();           // the options of the island itself, checked
//! let on = config.bool("games.on", false); // those of a module, by their identifier
//! config.apply(&change)?;                 // a change from the settings window, saved
//! ```
//! A profile holds only what differs from the common settings. While one is active, changes go
//! to it.

use crate::ambience::{self, Ambience};
use crate::home::{self, Home};
use crate::json::{Json, object, parse_json};
use crate::logic::{TABS, Tab};
use crate::look::{Look, THEMES, Theme, parse_rgb};
use crate::music::{APPS, Apps, BARS, Bar, Filter, Style, VISUALS, Visual};
use crate::rest;
use crate::settings::{Change, Kind, Page, Row, Section};
use crate::store::replace_file;
use std::collections::BTreeMap;
use std::io::Read;
use std::path::{Path, PathBuf};

const VERSION: f64 = 1.0;
/// Far above any real file; an imported one may hold anything.
const MAX_BYTES: usize = 1 << 20;
const MAX_NAME: usize = 128;

type Values = BTreeMap<String, Json>;

#[derive(Clone, Debug, Default, PartialEq)]
struct Profile {
    name: String,
    /// File name of the program that turns it on, such as `game.exe`. Empty for none.
    app: String,
    values: Values,
}

/// What an exported file holds.
#[derive(Clone, Debug, Default, PartialEq)]
struct Content {
    values: Values,
    profiles: Vec<Profile>,
    /// The profile the user chose, used when no app asks for its own.
    chosen: Option<String>,
}

#[derive(Default)]
pub struct Config {
    folder: Option<PathBuf>,
    content: Content,
    /// Encrypted by Windows for this account, in hexadecimal. Never exported.
    secrets: BTreeMap<String, String>,
    /// Program of the active window.
    front: String,
    /// The file is there but could not be read: saving would replace it with defaults.
    locked: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Problem {
    Unreadable,
    Unwritable,
    TooLarge,
    /// Not a settings file of this app, or a damaged one.
    Broken,
    /// Made by a later version.
    Newer,
    NameTaken,
    BadName,
    BadColor,
    /// Refused by Windows.
    NoSecret,
}

impl Problem {
    pub fn text(self, french: bool) -> &'static str {
        let (fr, en) = match self {
            Problem::Unreadable => ("Fichier illisible", "The file could not be read"),
            Problem::Unwritable => (
                "Enregistrement impossible",
                "The settings could not be saved",
            ),
            Problem::TooLarge => ("Fichier trop gros", "The file is too large"),
            Problem::Broken => (
                "Ce n'est pas une sauvegarde valide",
                "This is not a valid backup",
            ),
            Problem::Newer => (
                "Sauvegarde faite par une version plus récente",
                "This backup comes from a later version",
            ),
            Problem::NameTaken => ("Ce nom existe déjà", "This name already exists"),
            Problem::BadName => ("Nom vide ou trop long", "The name is empty or too long"),
            Problem::BadColor => (
                "Écris une couleur comme #3b82f6",
                "Write a colour such as #3b82f6",
            ),
            Problem::NoSecret => (
                "Windows n'a pas pu protéger cette valeur",
                "Windows could not protect this value",
            ),
        };
        if french { fr } else { en }
    }
}

/// An identifier or a name that may come from a hostile file.
fn good_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= MAX_NAME && !name.contains(|c: char| c.is_control())
}

fn read_values(json: Option<&Json>) -> Result<Values, Problem> {
    let Some(Json::Object(fields)) = json else {
        return Err(Problem::Broken);
    };
    let fields = fields.iter().cloned();
    fields
        .map(|(id, value)| good_name(&id).then_some((id, value)).ok_or(Problem::Broken))
        .collect()
}

impl Content {
    fn read(json: &Json) -> Result<Content, Problem> {
        if json.str("app") != Some("ilot") {
            return Err(Problem::Broken);
        }
        match json.number("version") {
            Some(VERSION) => {}
            Some(v) if v > VERSION => return Err(Problem::Newer),
            _ => return Err(Problem::Broken),
        }
        let mut profiles: Vec<Profile> = vec![];
        for p in json.list("profiles") {
            let name = p.str("name").unwrap_or_default();
            let app = p.str("app").unwrap_or_default();
            if !good_name(name)
                || !(app.is_empty() || good_name(app))
                || profiles.iter().any(|p| p.name == name)
            {
                return Err(Problem::Broken);
            }
            profiles.push(Profile {
                name: name.into(),
                app: app.into(),
                values: read_values(p.get("values"))?,
            });
        }
        let known = |name: &&str| profiles.iter().any(|p| p.name == **name);
        Ok(Content {
            values: read_values(json.get("values"))?,
            chosen: json.str("profile").filter(known).map(String::from),
            profiles,
        })
    }

    fn write(&self) -> Vec<(String, Json)> {
        let values = |v: &Values| Json::Object(v.clone().into_iter().collect());
        let profile = |p: &Profile| {
            object([
                ("name", (&*p.name).into()),
                ("app", (&*p.app).into()),
                ("values", values(&p.values)),
            ])
        };
        let mut fields = vec![
            ("app".into(), "ilot".into()),
            ("version".into(), Json::Number(VERSION)),
            ("values".into(), values(&self.values)),
            (
                "profiles".into(),
                Json::Array(self.profiles.iter().map(profile).collect()),
            ),
        ];
        if let Some(name) = &self.chosen {
            fields.push(("profile".into(), (&**name).into()));
        }
        fields
    }
}

fn read_file(path: &Path) -> Result<Json, Problem> {
    let mut bytes = Vec::new();
    std::fs::File::open(path)
        .and_then(|f| f.take(MAX_BYTES as u64 + 1).read_to_end(&mut bytes))
        .map_err(|_| Problem::Unreadable)?;
    if bytes.len() > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    // Some editors add a mark at the start.
    let bytes = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(&bytes);
    parse_json(bytes).ok_or(Problem::Broken)
}

fn write_file(path: &Path, fields: Vec<(String, Json)>) -> Result<(), Problem> {
    let text = format!("{:#}\n", Json::Object(fields));
    if text.len() > MAX_BYTES {
        return Err(Problem::TooLarge);
    }
    replace_file(path, text.as_bytes()).map_err(|_| Problem::Unwritable)
}

/// The settings of the versions that kept a word per line.
fn from_words(text: &str) -> Values {
    let has = |word: &str| text.lines().any(|l| l.trim() == word);
    let on = |id: &str, word| has(word).then(|| (id.to_string(), Json::Bool(true)));
    let one = |id: &str, words: &[(&str, Json)]| {
        let found = words.iter().find(|w| has(w.0));
        found.map(|w| (id.to_string(), w.1.clone()))
    };
    let theme = if has("glass") { "glass" } else { "black" };
    [
        Some((THEME.into(), theme.into())),
        one(SHAPE, &[("notch", "notch".into())]),
        on(AWAY, "away"),
        one(
            SIZE.id,
            &[
                ("small", Json::Number(85.0)),
                ("large", Json::Number(120.0)),
            ],
        ),
        one(SIDE, &[("left", "left".into()), ("right", "right".into())]),
        one(
            DELAY.id,
            &[("fast", Json::Number(0.0)), ("slow", Json::Number(400.0))],
        ),
        one(
            TAB,
            &[
                ("tab-lyrics", "lyrics".into()),
                ("tab-clipboard", "clipboard".into()),
                ("tab-files", "files".into()),
                ("tab-notifications", "notices".into()),
            ],
        ),
        on(LYRICS, "show-lyrics"),
        on(SCREENSHOTS, "screenshots"),
        on(NOTICES, "notifications"),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// File name of a program, given alone or with its path.
fn program(path: &str) -> String {
    let name = path.rsplit(['\\', '/']).next().unwrap_or_default();
    name.trim().to_lowercase()
}

impl Config {
    /// Reads the settings of `folder`, or what is left of them after an interrupted save.
    pub fn load(folder: Option<PathBuf>) -> Config {
        let mut config = Config {
            folder,
            ..Default::default()
        };
        let Some(folder) = config.folder.clone() else {
            return config;
        };
        // In this order: the current file, the one a stopped save had finished, the previous one.
        for name in ["settings.json", "settings.tmp", "settings.bak"] {
            let path = folder.join(name);
            if !path.exists() {
                continue;
            }
            match read_file(&path).and_then(|json| Ok((Content::read(&json)?, json))) {
                Ok((content, json)) => {
                    config.content = content;
                    if let Some(Json::Object(secrets)) = json.get("secrets") {
                        let text = |v: &Json| match v {
                            Json::String(s) => Some(s.clone()),
                            _ => None,
                        };
                        let all = secrets.iter();
                        config.secrets = all
                            .filter_map(|(k, v)| Some((k.clone(), text(v)?)))
                            .collect();
                    }
                    return config;
                }
                // Neither may be replaced: both are fine, only not for us now.
                Err(Problem::Unreadable | Problem::Newer) if name == "settings.json" => {
                    config.locked = true;
                }
                Err(_) if name == "settings.json" => {
                    let _ = std::fs::copy(&path, folder.join("settings.bad"));
                }
                Err(_) => {}
            }
        }
        // Left where it is, for whoever goes back to the older version.
        if let Ok(bytes) = std::fs::read(folder.join("settings.txt")) {
            config.content.values = from_words(&String::from_utf8_lossy(&bytes));
        }
        config
    }

    /// The settings could not be read, or are those of a later version: nothing is saved.
    pub fn locked(&self) -> bool {
        self.locked
    }

    pub fn save(&self) -> Result<(), Problem> {
        let Some(folder) = &self.folder else {
            return Ok(());
        };
        if self.locked {
            return Err(Problem::Unwritable);
        }
        let path = folder.join("settings.json");
        // Only a sound file is worth keeping.
        if read_file(&path).is_ok_and(|j| Content::read(&j).is_ok()) {
            let _ = std::fs::copy(&path, folder.join("settings.bak"));
        }
        let mut fields = self.content.write();
        if !self.secrets.is_empty() {
            let secrets = self.secrets.iter();
            let secrets = secrets.map(|(k, v)| (k.clone(), (&**v).into())).collect();
            fields.push(("secrets".into(), Json::Object(secrets)));
        }
        write_file(&path, fields)
    }

    /// Everything but the secrets.
    pub fn export(&self, path: &Path) -> Result<(), Problem> {
        write_file(path, self.content.write())
    }

    /// Replaces everything but the secrets, or changes nothing.
    pub fn import(&mut self, path: &Path) -> Result<(), Problem> {
        let new = Content::read(&read_file(path)?)?;
        let old = std::mem::replace(&mut self.content, new);
        self.save().inspect_err(|_| self.content = old)
    }

    fn active_index(&self) -> Option<usize> {
        let all = &self.content.profiles;
        let bound = all
            .iter()
            .position(|p| !p.app.is_empty() && program(&p.app) == self.front);
        bound.or_else(|| {
            let chosen = self.content.chosen.as_ref()?;
            all.iter().position(|p| p.name == *chosen)
        })
    }

    /// Name of the profile in use: that of the active app, else the one the user chose.
    pub fn active(&self) -> Option<&str> {
        Some(&self.content.profiles[self.active_index()?].name)
    }

    /// To be called with the program of the active window, by its path or its name, but never
    /// with this app: its settings window would turn off the profile it shows. True when the
    /// settings in use changed.
    pub fn set_front(&mut self, path: &str) -> bool {
        let before = self.active_index();
        self.front = program(path);
        self.active_index() != before
    }

    /// Some profile is bound to an app: the active window is worth following.
    pub fn follows_apps(&self) -> bool {
        self.content.profiles.iter().any(|p| !p.app.is_empty())
    }

    pub fn get(&self, id: &str) -> Option<&Json> {
        let own = self.active_index();
        own.and_then(|i| self.content.profiles[i].values.get(id))
            .or_else(|| self.content.values.get(id))
    }

    pub fn bool(&self, id: &str, default: bool) -> bool {
        match self.get(id) {
            Some(Json::Bool(b)) => *b,
            _ => default,
        }
    }

    fn tab_shown(&self, tab: Tab) -> bool {
        // The lyrics ask a service on the Internet: they wait to be wanted.
        ALWAYS.contains(&tab) || self.bool(&tab_id(tab), tab != Tab::Lyrics)
    }

    /// What the Home tab shows.
    pub fn home(&self) -> Home {
        let mut home = Home::default();
        for (square, id) in home.squares.iter_mut().zip(HOME) {
            let chosen = self.text(id, "");
            if let Some(s) = home::SQUARES.iter().find(|s| s.1 == chosen) {
                *square = s.0;
            }
        }
        let chosen = self.text(HOME_BUTTON, "");
        if let Some(b) = home::BUTTONS.iter().find(|b| b.1 == chosen) {
            home.button = b.0;
        }
        home
    }

    pub fn tabs(&self) -> Vec<Tab> {
        TABS.into_iter().filter(|t| self.tab_shown(*t)).collect()
    }

    pub fn number(&self, id: &str, default: f64) -> f64 {
        match self.get(id) {
            Some(Json::Number(n)) if n.is_finite() => *n,
            _ => default,
        }
    }

    pub fn text(&self, id: &str, default: &str) -> String {
        match self.get(id) {
            Some(Json::String(s)) => s.clone(),
            _ => default.into(),
        }
    }

    /// In the active profile if there is one. Not saved until `save`.
    pub fn set(&mut self, id: &str, value: Json) {
        if !good_name(id) {
            return;
        }
        let values = match self.active_index() {
            Some(i) => &mut self.content.profiles[i].values,
            None => &mut self.content.values,
        };
        values.insert(id.into(), value);
    }

    pub fn has_secret(&self, id: &str) -> bool {
        self.secrets.contains_key(id)
    }

    /// Kept encrypted for this Windows account. An empty text forgets it.
    #[cfg(windows)]
    pub fn set_secret(&mut self, id: &str, text: &str) -> Result<(), Problem> {
        if text.is_empty() {
            self.secrets.remove(id);
            return Ok(());
        }
        let bytes =
            crate::clipboard::crypt(text.as_bytes(), true).map_err(|_| Problem::NoSecret)?;
        let hex = bytes.iter().map(|b| format!("{b:02x}")).collect();
        self.secrets.insert(id.into(), hex);
        Ok(())
    }

    /// A secret, still encrypted: for `unseal`, on the thread that needs it.
    pub fn sealed(&self, id: &str) -> Option<String> {
        self.secrets.get(id).cloned()
    }

    #[cfg(not(windows))]
    pub fn set_secret(&mut self, _: &str, _: &str) -> Result<(), Problem> {
        Err(Problem::NoSecret)
    }

    /// Does what the user asked in the settings window, and saves. On a problem, show it with
    /// `Window::fail`; nothing changed.
    pub fn apply(&mut self, change: &Change) -> Result<(), Problem> {
        let text = match &change.value {
            Json::String(s) => s.trim(),
            _ => "",
        };
        match &*change.id {
            EXPORT => return self.export(Path::new(text)),
            IMPORT => return self.import(Path::new(text)),
            _ => {}
        }
        let before = (self.content.clone(), self.secrets.clone());
        let mut done = self.change(change, text);
        // A slider in motion would write the file many times a second.
        if done.is_ok() && !change.live {
            done = self.save();
        }
        if done.is_err() {
            (self.content, self.secrets) = before;
        }
        done
    }

    fn change(&mut self, change: &Change, text: &str) -> Result<(), Problem> {
        let taken = |c: &Content| c.profiles.iter().any(|p| p.name == text);
        let content = &mut self.content;
        let chosen = content.chosen.clone();
        let mut mine = content
            .profiles
            .iter_mut()
            .find(|p| Some(&p.name) == chosen.as_ref());
        match &*change.id {
            PROFILE => content.chosen = (!text.is_empty()).then(|| text.into()),
            NEW_PROFILE | PROFILE_NAME if !good_name(text) => return Err(Problem::BadName),
            NEW_PROFILE => {
                if taken(content) {
                    return Err(Problem::NameTaken);
                }
                content.profiles.push(Profile {
                    name: text.into(),
                    ..Default::default()
                });
                content.chosen = Some(text.into());
            }
            PROFILE_NAME => {
                if chosen.as_deref() != Some(text) && taken(content) {
                    return Err(Problem::NameTaken);
                }
                let mut all = content.profiles.iter_mut();
                if let Some(p) = all.find(|p| Some(&p.name) == chosen.as_ref()) {
                    p.name = text.into();
                    content.chosen = Some(text.into());
                }
            }
            PROFILE_APP if text.len() > MAX_NAME => return Err(Problem::BadName),
            PROFILE_APP => {
                if let Some(p) = &mut mine {
                    p.app = program(text);
                }
            }
            DELETE_PROFILE => {
                content
                    .profiles
                    .retain(|p| Some(&p.name) != chosen.as_ref());
                content.chosen = None;
            }
            ACCENT if !text.is_empty() && parse_rgb(text).is_none() => {
                return Err(Problem::BadColor);
            }
            id if change.secret => return self.set_secret(id, text),
            id => self.set(id, change.value.clone()),
        }
        Ok(())
    }
}

/// The text of a `Config::sealed`. `None` when it was encrypted for another Windows account.
#[cfg(windows)]
pub fn unseal(hex: &str) -> Option<String> {
    let bytes = from_hex(hex)?;
    String::from_utf8(crate::clipboard::crypt(&bytes, false).ok()?).ok()
}

fn from_hex(hex: &str) -> Option<Vec<u8>> {
    let digit = |b: &u8| char::from(*b).to_digit(16).map(|d| d as u8);
    let pairs = hex.as_bytes().chunks(2);
    pairs
        .map(|pair| match pair {
            [a, b] => Some(digit(a)? << 4 | digit(b)?),
            _ => None,
        })
        .collect()
}

fn tab_id(tab: Tab) -> String {
    match tab {
        Tab::Lyrics => LYRICS.into(),
        _ => format!("tabs.{}", TAB_WORDS[tab as usize]),
    }
}

/// The home, and the tab to fall back on where there is no home.
const ALWAYS: [Tab; 2] = [Tab::Music, Tab::Board];

/// How a tab is saved, in the order of `TABS`.
pub const TAB_WORDS: [&str; TABS.len()] = [
    "music",
    "sites",
    "notices",
    "agents",
    "files",
    "clipboard",
    "board",
    "controls",
    "tools",
    "phone",
    "calls",
    "lyrics",
    "day",
];

/// The name and the help of the switch of each tab, in both languages, in the order of `TABS`.
const TAB_ROWS: [(&str, &str, &str, &str); TABS.len()] = [
    ("Musique", "Music", "", ""),
    (
        "Sites",
        "Sites",
        "Tes raccourcis vers des sites.",
        "Your shortcuts to websites.",
    ),
    (
        "Alertes",
        "Alerts",
        "La liste des notifications. Sans cet onglet, les nouvelles passent encore dans l'îlot fermé.",
        "The list of notifications. Without this tab, new ones still pass in the closed island.",
    ),
    (
        "Agents",
        "Agents",
        "N'apparaît que si le suivi des agents de code ou les messages des scripts sont allumés.",
        "Only appears when the tracking of coding agents or the messages from scripts are on.",
    ),
    (
        "Fichiers",
        "Files",
        "Les fichiers posés sur l'îlot. Sans cet onglet, l'îlot n'en reçoit plus.",
        "The files dropped on the island. Without this tab, the island takes no more of them.",
    ),
    (
        "Copies",
        "Copies",
        "Ce que tu as copié.",
        "What you copied.",
    ),
    ("Accueil", "Home", "", ""),
    (
        "Contrôles",
        "Controls",
        "Les réglages rapides du PC.",
        "The quick settings of the PC.",
    ),
    (
        "Outils",
        "Tools",
        "Les petits outils de l'îlot.",
        "The small tools of the island.",
    ),
    (
        "Téléphone",
        "Phone",
        "L'échange avec ton téléphone.",
        "The exchange with your phone.",
    ),
    (
        "Appels",
        "Calls",
        "Le micro et la caméra pendant un appel.",
        "The microphone and the camera during a call.",
    ),
    (
        "Paroles",
        "Lyrics",
        "Les paroles défilent avec la chanson. Son titre et son artiste sont envoyés à lrclib.net pour les trouver.",
        "The lyrics follow the song. Its title and artist are sent to lrclib.net to find them.",
    ),
    (
        "Journée",
        "Day",
        "Le prochain événement du jour et tes rappels.",
        "The next event of the day and your reminders.",
    ),
];

const PROFILE: &str = "profile.chosen";
const NEW_PROFILE: &str = "profile.new";
const PROFILE_NAME: &str = "profile.name";
const PROFILE_APP: &str = "profile.app";
const DELETE_PROFILE: &str = "profile.delete";
const EXPORT: &str = "backup.export";
const IMPORT: &str = "backup.import";

/// Before the theme and the accent, which it chooses.
pub const AMBIENCE: &str = "look.ambience";
/// The ambience also brings its wallpaper.
pub const SCENERY: &str = "look.ambience-wallpaper";
pub const THEME: &str = "look.theme";
pub const ACCENT: &str = "look.accent";
pub const SHAPE: &str = "island.shape";
pub const SIDE: &str = "island.side";
pub const SCREEN: &str = "island.screen";
pub const AWAY: &str = "island.away";
pub const CAPTURED: &str = "island.captured";
pub const REST: &str = "island.rest";
pub const REST_CITY: &str = "island.rest-city";
pub const FULL_SCREEN: &str = "island.full-screen";
pub const SHOWN_OVER: &str = "island.shown-over";
pub const HIDDEN_OVER: &str = "island.hidden-over";
pub const STILL: &str = "island.still";
pub const WHEEL: &str = "island.wheel-reversed";
/// The wheel over the open island changes its tab.
pub const WHEEL_TABS: &str = "island.wheel-tabs";
/// What each square of the home shows, line by line, then its central button.
const HOME: [&str; 4] = [
    "home.square-1",
    "home.square-2",
    "home.square-3",
    "home.square-4",
];
const HOME_BUTTON: &str = "home.button";
/// Opens on the last tab seen, or on the music while it plays, instead of the home.
pub const OPEN_LAST: &str = "island.open-last";
pub const OPEN_MUSIC: &str = "island.open-music";
/// A button, handled by the island.
pub const DIAGNOSTIC: &str = "island.diagnostic";
/// The last tab seen, one of `TAB_WORDS`, for `OPEN_LAST`. Not in the window.
pub const TAB: &str = "island.tab";
pub const LYRICS: &str = "music.lyrics";
const APPS_SHOWN: &str = "music.apps";
const APP_NAMES: &str = "music.app-names";
pub const BAR: &str = "music.bar";
pub const VISUAL: &str = "music.visual";
pub const COVER_COLOR: &str = "music.cover-color";
pub const SCREENSHOTS: &str = "files.screenshots";
pub const NOTICES: &str = "notices.on";
/// The calls of Discord, WhatsApp and the like.
pub const CALLS: &str = "calls.apps";
const NOTICE_TIME: &str = "notices.time";
pub const COLUMNS: &str = "copies.columns";
/// Hides the volume bubble of Windows.
pub const BUBBLE: &str = "volume.replace";
pub const SCRIPTS: &str = "scripts.on";
pub const AGENTS: &str = "agents.on";
/// The sessions of the cloud, read in Claude Desktop.
pub const CLOUD: &str = "agents.cloud";
pub const CHAT: &str = "chat.on";
/// A secret: the API key for YouTube.
pub const CHAT_KEY: &str = "chat.key";

/// An option set by a slider.
pub struct Range {
    pub id: &'static str,
    min: f64,
    max: f64,
    step: f64,
    default: f64,
}

const fn range(id: &'static str, min: f64, max: f64, step: f64, default: f64) -> Range {
    Range {
        id,
        min,
        max,
        step,
        default,
    }
}

pub const SIZE: Range = range("island.size", 70.0, 150.0, 5.0, 100.0);
const OPEN_SIZE: Range = range("island.open-size", 80.0, 140.0, 5.0, 100.0);
pub const GAP: Range = range("island.gap", 0.0, 60.0, 1.0, 8.0);
const DELAY: Range = range("island.delay", 0.0, 1000.0, 10.0, 90.0);
pub const CORNERS: Range = range("look.corners", 0.0, 100.0, 5.0, 100.0);
const NOTICE_SECONDS: Range = range("notices.seconds", 2.0, 30.0, 1.0, 5.0);
const SPEED: Range = range("look.speed", 50.0, 200.0, 10.0, 100.0);

/// The options of the island itself, each inside its limits whatever the file says.
#[derive(Clone, Debug)]
pub struct Island {
    pub ambience: Option<&'static Ambience>,
    pub scenery: bool,
    pub theme: Theme,
    pub look: Look,
    /// Hangs from the edge of the screen, instead of floating.
    pub notch: bool,
    /// Factor on the closed island, then on the open one.
    pub size: f32,
    pub open_size: f32,
    /// -1 left, 0 centre, 1 right.
    pub side: i8,
    /// Distance from the top edge, without effect on a notch.
    pub gap: f32,
    /// Milliseconds under the pointer before it opens.
    pub delay: u64,
    /// Identifier of the screen, as given to `Config::sections`. Empty for the main one.
    pub screen: String,
    /// Hidden until the pointer reaches the edge.
    pub away: bool,
    /// Shows in screenshots. Always false with glass, which reads the screen behind the island.
    pub captured: bool,
    /// Shown closed when nothing plays, and the city of its weather.
    pub rest: rest::Kind,
    pub city: String,
    /// Keeps a thin line under a full screen app, instead of nothing.
    pub line: bool,
    /// Programs separated by commas.
    pub shown_over: String,
    pub hidden_over: String,
    /// No animation, whatever Windows says.
    pub still: bool,
    pub wheel_reversed: bool,
}

/// A screen the user may choose: its identifier and its name.
pub type Screen = (String, String);

impl Config {
    fn range(&self, r: &Range) -> f64 {
        self.number(r.id, r.default).clamp(r.min, r.max)
    }

    pub fn island(&self) -> Island {
        let ambience = Ambience::from_id(&self.text(AMBIENCE, ""));
        let (theme, accent) = match ambience {
            Some(a) => (a.theme, Some(a.accent())),
            None => (
                Theme::from_id(&self.text(THEME, "")).unwrap_or_default(),
                parse_rgb(&self.text(ACCENT, "")),
            ),
        };
        let mut look = Look::new(theme, accent);
        look.corners = self.range(&CORNERS) as f32 / 100.0;
        look.speed = self.range(&SPEED) as f32 / 100.0;
        Island {
            ambience,
            scenery: self.bool(SCENERY, true),
            theme,
            look,
            notch: self.text(SHAPE, "") != "pill",
            size: self.range(&SIZE) as f32 / 100.0,
            open_size: self.range(&OPEN_SIZE) as f32 / 100.0,
            side: match &*self.text(SIDE, "") {
                "left" => -1,
                "right" => 1,
                _ => 0,
            },
            gap: self.range(&GAP) as f32,
            delay: self.range(&DELAY) as u64,
            screen: self.text(SCREEN, ""),
            away: self.bool(AWAY, false),
            captured: !theme.is_glass() && self.bool(CAPTURED, true),
            rest: rest::Kind::from_id(&self.text(REST, "")).unwrap_or_default(),
            city: self.text(REST_CITY, ""),
            line: self.text(FULL_SCREEN, "") == "line",
            shown_over: self.text(SHOWN_OVER, ""),
            hidden_over: self.text(HIDDEN_OVER, ""),
            still: self.bool(STILL, false),
            wheel_reversed: self.bool(WHEEL, false),
        }
    }

    /// Which apps to show the music of, and how.
    pub fn music(&self) -> (Filter, Style) {
        let (apps, bar, visual) = (
            self.text(APPS_SHOWN, ""),
            self.text(BAR, ""),
            self.text(VISUAL, ""),
        );
        let apps = APPS.iter().find(|a| a.1 == apps);
        let bar = BARS.iter().find(|b| b.1 == bar);
        let visual = VISUALS.iter().find(|v| v.1 == visual);
        let style = Style {
            bar: bar.map_or(Bar::default(), |b| b.0),
            visual: visual.map_or(Visual::default(), |v| v.0),
            cover_color: self.bool(COVER_COLOR, true),
        };
        let apps = apps.map_or(Apps::default(), |a| a.0);
        (Filter::new(apps, &self.text(APP_NAMES, "")), style)
    }

    /// How long an arriving notification stays in the closed island.
    pub fn notice_seconds(&self) -> u64 {
        self.range(&NOTICE_SECONDS) as u64
    }

    /// Show the notifications of Windows: yes, unless the user turned them off.
    pub fn notices_on(&self) -> bool {
        self.bool(NOTICES, true)
    }

    /// Show the calls of the apps: yes, unless the user turned them off.
    pub fn calls_on(&self) -> bool {
        self.bool(CALLS, true)
    }

    /// Say how long ago a notification came, not at what time.
    pub fn notice_ago(&self) -> bool {
        self.text(NOTICE_TIME, "") == "ago"
    }

    /// Columns of the list of copies.
    pub fn columns(&self) -> usize {
        if self.text(COLUMNS, "") == "two" {
            2
        } else {
            1
        }
    }

    /// The sections of the island in the settings window; the modules add theirs.
    pub fn sections(&self, french: bool, screens: &[Screen]) -> Vec<Section> {
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let i = self.island();
        let choice = |id: &str, label: &str, now: &str, options: &[(&str, &str)]| {
            let options = options.iter().map(|o| (o.0.into(), o.1.into())).collect();
            let now = now.into();
            Row::new(id, label, Kind::Choice { now, options })
        };
        let slider = |r: &Range, label: &str, unit: &str| {
            let kind = Kind::Slider {
                now: self.range(r),
                min: r.min,
                max: r.max,
                step: r.step,
                unit: unit.into(),
            };
            Row::new(r.id, label, kind)
        };
        let switch = |id: &str, label: &str, on| Row::new(id, label, Kind::Switch(on));
        let field = |id: &str, label: &str, now: &str| Row::new(id, label, Kind::Text(now.into()));

        let over = vec![
            choice(
                FULL_SCREEN,
                say("En plein écran", "In full screen"),
                if i.line { "line" } else { "hide" },
                &[
                    ("hide", say("Se cacher", "Hide")),
                    ("line", say("Bande fine", "Thin line")),
                ],
            )
            .help(say(
                "Ce que devient l'îlot devant un film ou un jeu. La bande fine reste visible et laisse passer les clics.",
                "What the island does in front of a film or a game. The thin line stays visible and lets clicks through.",
            )),
            field(
                SHOWN_OVER,
                say("Toujours visible avec", "Always visible with"),
                &i.shown_over,
            )
            .help(say(
                "Des programmes séparés par des virgules, par exemple vlc.exe, jeu.exe. L'îlot reste entier au-dessus d'eux, même en plein écran.",
                "Programs separated by commas, such as vlc.exe, game.exe. The island stays whole over them, even in full screen.",
            )),
            field(
                HIDDEN_OVER,
                say("Toujours caché avec", "Always hidden with"),
                &i.hidden_over,
            )
            .help(say(
                "Écris-les de la même façon. Cette liste passe avant celle du dessus.",
                "Written the same way. This list comes before the one above.",
            )),
        ];

        let motion = vec![
            switch(
                STILL,
                say("Réduire les animations", "Reduce animations"),
                i.still,
            )
            .help(say(
                "L'îlot s'ouvre et se ferme sans mouvement. C'est déjà le cas si Windows a coupé ses animations.",
                "The island opens and closes without moving. Already so when Windows has its animations off.",
            )),
            slider(
                &SPEED,
                say("Vitesse des animations", "Animation speed"),
                " %",
            )
            .help(say(
                "À 200 %, tout bouge deux fois plus vite.",
                "At 200%, everything moves twice as fast.",
            ))
            .when(!i.still),
        ];
        let pointer = vec![
            slider(&DELAY, say("Délai d'ouverture", "Opening delay"), " ms").help(say(
                "Temps que la souris passe sur l'îlot avant qu'il s'ouvre. Augmente-le s'il s'ouvre sans que tu le veuilles.",
                "How long the pointer rests on the island before it opens. Raise it if it opens when you do not mean it.",
            )),
            switch(
                WHEEL,
                say("Inverser le sens de la molette", "Reverse the wheel"),
                i.wheel_reversed,
            )
            .help(say(
                "Les listes de l'îlot défilent dans l'autre sens.",
                "The lists of the island scroll the other way.",
            )),
            switch(
                WHEEL_TABS,
                say("Changer d'onglet à la molette", "Change tabs with the wheel"),
                self.bool(WHEEL_TABS, true),
            )
            .help(say(
                "Quand la souris est dans l'îlot ouvert. Une liste défile d'abord jusqu'au bout. Sur les icônes du haut, la molette change toujours d'onglet.",
                "While the pointer is in the open island. A list first scrolls to its end. Over the icons at the top, the wheel always changes the tab.",
            )),
        ];

        let own = i.ambience.is_none();
        let mut ambiences = vec![("", say("Aucune", "None"))];
        ambiences.extend(ambience::ALL.iter().map(|a| (a.id, a.name(french))));
        let ambiences = vec![
            choice(
                AMBIENCE,
                say("Ambiance", "Ambience"),
                i.ambience.map_or("", |a| a.id),
                &ambiences,
            )
            .help(say(
                "Un seul choix habille l'îlot, la barre, les menus, les widgets et le fond animé. Avec « Aucune », tu retrouves tes propres couleurs.",
                "One choice dresses the island, the bar, the menus, the widgets and the animated wallpaper. With \"None\", your own colours are back.",
            )),
            switch(
                SCENERY,
                say("Fond animé de l'ambiance", "Wallpaper of the ambience"),
                i.scenery,
            )
            .help(say(
                "Éteins-le pour garder ton fond. Il s'arrête sur batterie, sauf si tu l'as permis dans les réglages du fond animé.",
                "Turn it off to keep your wallpaper. It stops on battery, unless you allowed it in the settings of the live wallpaper.",
            ))
            .when(!own),
        ];
        let accent = match i.ambience {
            Some(a) => format!("#{:06x}", a.accent),
            None => self.text(ACCENT, ""),
        };
        let names = THEMES.map(|t| (t.1, say(t.2, t.3)));
        let colors = vec![
            choice(THEME, say("Thème", "Theme"), i.theme.id(), &names).help(say(
                "Le fond de l'îlot. Les thèmes en verre laissent deviner ce qu'il y a derrière.",
                "The ground of the island. Glass themes let you guess what is behind.",
            ))
            .when(own),
            Row::new(
                ACCENT,
                say("Couleur d'accent", "Accent colour"),
                Kind::Color(accent),
            )
            .help(say(
                "Pour les barres, les repères et l'onglet ouvert. Choisis une pastille ou écris une couleur comme #3b82f6. Vide : la couleur du texte.",
                "For the bars, the marks and the open tab. Pick a dot or write a colour such as #3b82f6. Empty: the colour of the text.",
            ))
            .when(own),
        ];
        let shape = vec![
            choice(
                SHAPE,
                say("Forme", "Shape"),
                if i.notch { "notch" } else { "pill" },
                &[
                    ("pill", say("Pilule", "Pill")),
                    ("notch", say("Encoche", "Notch")),
                ],
            )
            .help(say(
                "La pilule flotte sous le bord de l'écran. L'encoche y est accrochée.",
                "The pill floats below the edge of the screen. The notch hangs from it.",
            )),
            slider(&CORNERS, say("Rondeur des coins", "Rounded corners"), " %").help(say(
                "De presque carrés à tout ronds.",
                "From nearly square to fully round.",
            )),
        ];
        let (_, style) = self.music();
        let bar = BARS.iter().find(|b| b.0 == style.bar);
        let visual = VISUALS.iter().find(|v| v.0 == style.visual);
        let player = vec![
            choice(
                BAR,
                say("Barre de progression", "Progress bar"),
                bar.map_or("", |b| b.1),
                &BARS.map(|b| (b.1, say(b.2, b.3))),
            )
            .help(say(
                "Le dessin de l'avancée dans la chanson.",
                "How the progress of the song is drawn.",
            )),
            choice(
                VISUAL,
                say("Visualiseur", "Visualiser"),
                visual.map_or("", |v| v.1),
                &VISUALS.map(|v| (v.1, say(v.2, v.3))),
            )
            .help(say(
                "Bouge avec le son du PC. Il s'arrête si Windows a coupé ses animations.",
                "Moves with the sound of the PC. It stops when Windows has its animations off.",
            )),
            switch(
                COVER_COLOR,
                say("Couleur de la pochette", "Colour of the cover"),
                style.cover_color,
            )
            .help(say(
                "La barre et le visualiseur prennent la couleur principale de la pochette.",
                "The bar and the visualiser take the main colour of the cover.",
            )),
        ];

        let sides = [
            ("left", say("Gauche", "Left")),
            ("center", say("Centre", "Centre")),
            ("right", say("Droite", "Right")),
        ];
        let mut all_screens = vec![("", say("Écran principal", "Main screen"))];
        all_screens.extend(screens.iter().map(|s| (&*s.0, &*s.1)));
        if !all_screens.iter().any(|s| s.0 == i.screen) {
            all_screens.push((&i.screen, say("Écran débranché", "Unplugged screen")));
        }
        let place = vec![
            choice(
                SIDE,
                say("Position", "Position"),
                sides[(i.side + 1) as usize].0,
                &sides,
            )
            .help(say(
                "Où l'îlot se place le long du haut de l'écran.",
                "Where the island sits along the top of the screen.",
            )),
            slider(
                &GAP,
                say("Distance du bord", "Distance from the edge"),
                " px",
            )
            .help(say(
                "L'espace au-dessus de la pilule. L'encoche touche toujours le bord.",
                "The room above the pill. The notch always touches the edge.",
            ))
            .when(!i.notch),
            choice(SCREEN, say("Écran", "Screen"), &i.screen, &all_screens).help(say(
                "Si tu en as plusieurs, celui qui porte l'îlot. L'écran principal prend le relais quand il est débranché.",
                "If you have several, the one that holds the island. The main screen takes over when it is unplugged.",
            )),
        ];
        let size = vec![
            slider(&SIZE, say("Taille fermée", "Closed size"), " %").help(say(
                "La petite pilule, telle que tu la vois presque tout le temps.",
                "The small pill, as you see it most of the time.",
            )),
            slider(&OPEN_SIZE, say("Taille ouverte", "Open size"), " %")
                .help(say("La carte et ses onglets.", "The card and its tabs.")),
        ];
        let rests = rest::KINDS.map(|k| (k.1, say(k.2, k.3)));
        let mut rest = vec![
            choice(
                REST,
                say("Au repos, montrer", "At rest, show"),
                i.rest.id(),
                &rests,
            )
            .help(say(
                "Ce que montre l'îlot fermé quand rien ne joue.",
                "What the closed island shows when nothing plays.",
            )),
        ];
        if i.rest == rest::Kind::Weather {
            let city = field(
                REST_CITY,
                say("Ville de la météo", "City of the weather"),
                &i.city,
            );
            rest.push(city.help(say(
                "Le temps est demandé à open-meteo.com. Vide : rien n'est demandé.",
                "The weather is asked from open-meteo.com. Empty: nothing is asked.",
            )));
        }
        rest.push(
            switch(
                AWAY,
                say("Cacher jusqu'au survol", "Hide until hovered"),
                i.away,
            )
            .help(say(
                "L'îlot disparaît, et revient quand la souris touche le bord de l'écran.",
                "The island goes away, and comes back when the pointer touches the edge of the screen.",
            )),
        );
        let windows = vec![
            switch(
                CAPTURED,
                say(
                    "Visible dans les captures d'écran",
                    "Visible in screenshots",
                ),
                i.captured,
            )
            .help(say(
                "Aussi pendant un partage d'écran. Avec un thème en verre, l'îlot en est toujours absent.",
                "Also while you share your screen. With a glass theme, the island is always left out.",
            ))
            .when(!i.theme.is_glass()),
            switch(
                BUBBLE,
                say(
                    "Remplacer la bulle de volume",
                    "Replace the volume bubble",
                ),
                self.bool(BUBBLE, false),
            )
            .help(say(
                "Seul l'îlot montre le volume, sur Windows 11. La bulle de luminosité ou du mode avion peut manquer juste après un réglage du son.",
                "Only the island shows the volume, on Windows 11. The bubble of the brightness or of the airplane mode may be missing just after a change of volume.",
            )),
        ];

        let shown = self.text(APPS_SHOWN, "");
        let shown = APPS.iter().find(|a| a.1 == shown).map_or("all", |a| a.1);
        let music = vec![
            choice(
                APPS_SHOWN,
                say("Apps affichées", "Apps shown"),
                shown,
                &APPS.map(|a| (a.1, say(a.2, a.3))),
            )
            .help(say(
                "De quelles apps l'îlot montre la musique et les vidéos.",
                "The apps whose music and videos the island shows.",
            )),
            field(
                APP_NAMES,
                say("Liste d'apps", "List of apps"),
                &self.text(APP_NAMES, ""),
            )
            .help(say(
                "Séparées par des virgules, par exemple spotify, chrome. Vide : toutes les apps.",
                "Separated by commas, for example spotify, chrome. Empty: all apps.",
            ))
            .when(shown != "all"),
        ];
        let home = self.home();
        let square = |i: usize, label| {
            let now = home::SQUARES.iter().find(|s| s.0 == home.squares[i]);
            let all = home::SQUARES.map(|s| (s.1, say(s.2, s.3)));
            choice(HOME[i], label, now.map_or("", |s| s.1), &all).help(say(
                "Un clic sur l'aperçu d'un onglet l'ouvre.",
                "A click on the preview of a tab opens it.",
            ))
        };
        let button = home::BUTTONS.iter().find(|b| b.0 == home.button);
        let home = vec![
            square(0, say("Carré en haut à gauche", "Top left square")),
            square(1, say("Carré en haut à droite", "Top right square")),
            square(2, say("Carré en bas à gauche", "Bottom left square")),
            square(3, say("Carré en bas à droite", "Bottom right square")),
            choice(
                HOME_BUTTON,
                say("Bouton central", "Central button"),
                button.map_or("", |b| b.1),
                &home::BUTTONS.map(|b| (b.1, say(b.2, b.3))),
            )
            .help(say(
                "Le bouton rond au milieu des quatre carrés.",
                "The round button in the middle of the four squares.",
            )),
            switch(
                OPEN_LAST,
                say(
                    "Ouvrir le dernier onglet visité",
                    "Open the last visited tab",
                ),
                self.bool(OPEN_LAST, false),
            )
            .help(say(
                "Sinon, l'îlot s'ouvre toujours sur l'accueil.",
                "Otherwise, the island always opens on the home.",
            )),
            switch(
                OPEN_MUSIC,
                say(
                    "Ouvrir d'abord l'onglet Musique quand une musique passe",
                    "Open the Music tab first while music plays",
                ),
                self.bool(OPEN_MUSIC, false),
            )
            .help(say(
                "Passe avant les autres choix tant que la musique joue.",
                "Comes before the other choices as long as the music plays.",
            )),
        ];
        let tabs = (TABS.into_iter().zip(TAB_ROWS))
            .filter(|(tab, _)| !ALWAYS.contains(tab))
            .map(|(tab, (fr, en, help_fr, help_en))| {
                switch(&tab_id(tab), say(fr, en), self.tab_shown(tab)).help(say(help_fr, help_en))
            })
            .collect();
        let notices_on = self.notices_on();
        let notices = vec![
            switch(
                NOTICES,
                say("Notifications de Windows", "Windows notifications"),
                notices_on,
            )
            .help(say(
                "Celles de tes apps passent dans l'îlot et restent dans l'onglet Alertes. Un code de connexion se copie d'un clic. Windows te demandera ton accord.",
                "Those of your apps pass in the island and stay in the Alerts tab. A click copies a login code. Windows will ask you to agree.",
            )),
            slider(
                &NOTICE_SECONDS,
                say("Durée d'affichage", "Time on screen"),
                " s",
            )
            .help(say(
                "Combien de temps une nouvelle notification reste dans l'îlot fermé.",
                "How long a new notification stays in the closed island.",
            ))
            .when(notices_on),
            choice(
                NOTICE_TIME,
                say("Heure d'arrivée", "Time of arrival"),
                if self.notice_ago() { "ago" } else { "clock" },
                &[
                    ("clock", say("Exacte", "Exact")),
                    ("ago", say("Relative", "Relative")),
                ],
            )
            .help(say(
                "Exacte écrit 14:05, relative écrit 5 min.",
                "Exact writes 14:05, relative writes 5 min.",
            ))
            .when(notices_on),
        ];
        let calls = vec![
            switch(CALLS, say("Appels des apps", "Calls of apps"), self.calls_on()).help(say(
                "Discord, WhatsApp, Teams, Telegram, Zoom, Slack et Mobile connecté. L'îlot s'ouvre quand on t'appelle. Pendant l'appel, il prend la place de la musique pour couper ton micro, couper le son ou raccrocher.",
                "Discord, WhatsApp, Teams, Telegram, Zoom, Slack and Phone Link. The island opens when someone calls you. During the call, it takes the place of the music to mute yourself, cut the sound or hang up.",
            )),
        ];
        let files = vec![
            choice(
                COLUMNS,
                say("Onglet Copies", "Copies tab"),
                if self.columns() == 2 { "two" } else { "one" },
                &[
                    ("one", say("Liste", "List")),
                    ("two", say("Deux colonnes", "Two columns")),
                ],
            )
            .help(say(
                "Deux colonnes montrent plus de copies, une liste montre plus de texte.",
                "Two columns show more copies, a list shows more text.",
            )),
            switch(
                SCREENSHOTS,
                say("Garder les captures d'écran", "Keep screenshots"),
                self.bool(SCREENSHOTS, false),
            )
            .help(say(
                "Chaque nouvelle capture se pose dans l'onglet Fichiers, prête à être glissée ailleurs.",
                "Each new screenshot lands in the Files tab, ready to be dragged elsewhere.",
            )),
        ];

        let chat = vec![
            switch(
                CHAT,
                say("Chat Twitch ou YouTube", "Twitch or YouTube chat"),
                self.bool(CHAT, false),
            )
            .help(say(
                "Une petite fenêtre avec le chat de la chaîne Twitch ou du direct YouTube que tu choisis. Elle s'ouvre dès que tu allumes ceci. Twitch marche sans compte.",
                "A small window with the chat of the Twitch channel or YouTube stream you choose. It opens as soon as you turn this on. Twitch works without an account.",
            )),
            Row::new(
                CHAT_KEY,
                say("Clé YouTube", "YouTube key"),
                Kind::Secret {
                    set: self.has_secret(CHAT_KEY),
                },
            )
            .help(say(
                "Pour YouTube seulement, gratuite : sur console.cloud.google.com, crée un projet, active « YouTube Data API v3 », puis crée une clé API dans « Identifiants » et colle-la ici. Elle reste chiffrée sur ce PC et permet environ 5 heures de chat par jour.",
                "For YouTube only, free: on console.cloud.google.com, create a project, enable \"YouTube Data API v3\", then create an API key under \"Credentials\" and paste it here. It stays encrypted on this PC and allows about 5 hours of chat a day.",
            )),
        ];
        let agents = vec![
            switch(
                AGENTS,
                say("Suivre les agents de code", "Follow coding agents"),
                self.bool(AGENTS, false),
            )
            .help(say(
                "L'îlot te dit quand un agent a fini ou attend ta réponse. Branche-le d'abord avec un des réglages du dessous.",
                "The island tells you when an agent is done or waits for you. Connect it first with one of the settings below.",
            )),
            switch(
                CLOUD,
                say("Sessions cloud de Claude", "Claude cloud sessions"),
                self.bool(CLOUD, true),
            )
            .help(say(
                "Tes projets et tes sessions Claude Code qui tournent dans le cloud, tels que la barre latérale de Claude Desktop les montre. L'îlot lit leur nom et leur état dans sa fenêtre, qui doit rester ouverte. Rien n'est envoyé.",
                "Your Claude Code projects and sessions that run in the cloud, as the sidebar of Claude Desktop shows them. The island reads their name and state in its window, which must stay open. Nothing is sent.",
            ))
            .when(self.bool(AGENTS, false)),
        ];
        let scripts = vec![
            switch(
                SCRIPTS,
                say("Messages des scripts", "Messages from scripts"),
                self.bool(SCRIPTS, false),
            )
            .help(say(
                "Tes scripts écrivent dans l'îlot avec orbit.exe --show \"Bonjour\". Rien n'est ouvert vers l'extérieur du PC.",
                "Your scripts write in the island with orbit.exe --show \"Hello\". Nothing is opened to the outside of the PC.",
            )),
        ];
        let about = vec![
            Row::new(
                "about.version",
                say("Version", "Version"),
                Kind::Info(env!("CARGO_PKG_VERSION").into()),
            )
            .help(say(
                "Un îlot gratuit pour Windows, écrit en Rust.",
                "A free island for Windows, written in Rust.",
            )),
            Row::new(
                "about.letters",
                say("Lettres et icônes", "Letters and icons"),
                Kind::Info("Geist, Lucide".into()),
            )
            .help(say(
                "Geist est sous licence OFL, Lucide sous licence ISC.",
                "Geist comes under the OFL licence, Lucide under the ISC licence.",
            )),
        ];
        let help = vec![
            Row::new(
                DIAGNOSTIC,
                say("Fichier de diagnostic", "Diagnostic file"),
                Kind::Button {
                    label: say("Créer", "Create").into(),
                    confirm: false,
                },
            )
            .help(say(
                "Décrit ce PC et les derniers problèmes, sans nom, chemin ni titre. Rien n'est envoyé.",
                "Describes this PC and the last problems, without names, paths or titles. Nothing is sent.",
            )),
        ];

        let (profiles, backup) = self.profiles_and_backup(french);
        let section = |page, fr, en, rows| Section::new(page, say(fr, en), rows);
        vec![
            section(
                Page::General,
                "Devant tes apps",
                "In front of your apps",
                over,
            ),
            section(Page::General, "Profils", "Profiles", profiles),
            section(Page::General, "Sauvegarde", "Backup", backup),
            section(Page::Access, "Mouvement", "Motion", motion),
            section(Page::Access, "Souris", "Pointer", pointer),
            section(Page::Look, "Ambiance", "Ambience", ambiences),
            section(Page::Look, "Couleurs", "Colours", colors),
            section(Page::Look, "Forme", "Shape", shape),
            section(Page::Look, "Lecteur", "Player", player),
            section(Page::Island, "Placement", "Placement", place),
            section(Page::Island, "Taille", "Size", size),
            section(Page::Island, "Au repos", "At rest", rest),
            section(Page::Island, "Avec Windows", "With Windows", windows),
            section(Page::Tabs, "Accueil", "Home", home),
            section(Page::Tabs, "Onglets de l'îlot", "Tabs of the island", tabs),
            section(Page::Tabs, "Musique", "Music", music),
            section(Page::Tabs, "Notifications", "Notifications", notices),
            section(Page::Tabs, "Appels", "Calls", calls),
            section(Page::Tabs, "Copies et fichiers", "Copies and files", files),
            section(Page::Streaming, "Chat", "Chat", chat),
            section(Page::Agents, "Suivi", "Tracking", agents),
            section(Page::Tools, "Scripts", "Scripts", scripts),
            section(Page::About, "ORBIT", "ORBIT", about),
            section(Page::About, "Aide", "Help", help),
        ]
    }

    fn profiles_and_backup(&self, french: bool) -> (Vec<Row>, Vec<Row>) {
        let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
        let all = &self.content.profiles;
        let mut options = vec![(String::new(), say("Aucun", "None").into())];
        options.extend(all.iter().map(|p| (p.name.clone(), p.name.clone())));
        let chosen = self.content.chosen.as_ref();
        let mut rows = vec![
            Row::new(
                PROFILE,
                say("Profil", "Profile"),
                Kind::Choice {
                    now: chosen.cloned().unwrap_or_default(),
                    options,
                },
            )
            .help(say(
                "Un profil retient ce que tu changes tant qu'il est choisi.",
                "A profile remembers what you change while it is chosen.",
            )),
        ];
        // Changes go to the active profile, which an app may have imposed.
        if let Some(name) = self.active().filter(|n| Some(*n) != chosen.map(|c| &**c)) {
            rows.push(
                Row::new(
                    "profile.active",
                    say("Profil imposé par l'app active", "Set by the active app"),
                    Kind::Info(name.into()),
                )
                .help(say(
                    "Ce que tu changes maintenant va dans ce profil.",
                    "What you change now goes to this profile.",
                )),
            );
        }
        rows.push(
            Row::new(
                NEW_PROFILE,
                say("Créer un profil", "Create a profile"),
                Kind::Text(String::new()),
            )
            .help(say(
                "Écris son nom puis appuie sur Entrée, par exemple Jeu ou Travail.",
                "Type its name then press Enter, such as Game or Work.",
            )),
        );
        if let Some(p) = all.iter().find(|p| Some(&p.name) == chosen) {
            rows.push(
                Row::new(
                    PROFILE_NAME,
                    say("Nom du profil", "Profile name"),
                    Kind::Text(p.name.clone()),
                )
                .help(say(
                    "Change-le quand tu veux, ses réglages restent.",
                    "Change it whenever you want, its settings stay.",
                )),
            );
            rows.push(
                Row::new(
                    PROFILE_APP,
                    say("Lié à l'app", "Bound to the app"),
                    Kind::Text(p.app.clone()),
                )
                .help(say(
                    "Son programme, par exemple jeu.exe. Le profil s'active avec elle.",
                    "Its program, such as game.exe. The profile turns on with it.",
                )),
            );
            rows.push(
                Row::new(
                    DELETE_PROFILE,
                    say("Supprimer ce profil", "Delete this profile"),
                    Kind::Button {
                        label: say("Supprimer", "Delete").into(),
                        confirm: true,
                    },
                )
                .help(say(
                    "Tes réglages communs reviennent.",
                    "Your common settings come back.",
                )),
            );
        }
        let file = |id, label: &str, button: &str, save| {
            let label_of_button = button.into();
            Row::new(
                id,
                label,
                Kind::File {
                    label: label_of_button,
                    save,
                },
            )
        };
        let backup = vec![
            file(
                EXPORT,
                say("Sauvegarder les réglages", "Back up the settings"),
                say("Exporter…", "Export…"),
                true,
            )
            .help(say(
                "Dans un seul fichier, profils compris. Les mots de passe et les clés n'y sont pas.",
                "In a single file, profiles included. Passwords and keys are left out.",
            )),
            file(
                IMPORT,
                say("Reprendre une sauvegarde", "Restore a backup"),
                say("Importer…", "Import…"),
                false,
            )
            .help(say(
                "Remplace tous les réglages et les profils de ce PC.",
                "Replaces all the settings and profiles of this PC.",
            )),
        ];
        (rows, backup)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A folder of its own for each test.
    fn folder(name: &str) -> PathBuf {
        let path = std::env::temp_dir().join(format!("orbit-config-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        path
    }

    fn change(id: &str, value: Json) -> Change {
        Change {
            id: id.into(),
            value,
            ..Default::default()
        }
    }

    fn sized(folder: &Path, size: f64) -> Config {
        let mut c = Config::load(Some(folder.into()));
        c.apply(&change(SIZE.id, Json::Number(size))).unwrap();
        c
    }

    #[test]
    fn settings_come_back_after_a_restart() {
        let f = folder("restart");
        let mut c = sized(&f, 120.0);
        c.apply(&change(THEME, "sand".into())).unwrap();
        let bad = c.apply(&change(ACCENT, "red".into()));
        assert_eq!((bad, c.get(ACCENT)), (Err(Problem::BadColor), None));
        let i = Config::load(Some(f)).island();
        assert_eq!((i.size, i.theme), (1.2, Theme::Sand));
    }

    #[test]
    fn an_ambience_gives_back_what_it_hid() {
        let f = folder("ambience");
        let mut c = sized(&f, 120.0);
        c.apply(&change(THEME, "sand".into())).unwrap();
        c.apply(&change(AMBIENCE, "ocean".into())).unwrap();
        let i = Config::load(Some(f.clone())).island();
        assert_eq!((i.theme, i.size, i.scenery), (Theme::Ocean, 1.2, true));
        assert!(i.look.accent.is_some());
        for none in ["", "one of a later version"] {
            c.apply(&change(AMBIENCE, none.into())).unwrap();
            let i = Config::load(Some(f.clone())).island();
            assert_eq!((i.ambience, i.theme), (None, Theme::Sand));
            assert!(i.look.accent.is_none());
        }
    }

    #[test]
    fn an_interrupted_save_loses_nothing() {
        let f = folder("interrupted");
        sized(&f, 80.0);
        sized(&f, 90.0);
        let size = || Config::load(Some(f.clone())).island().size;
        let good = std::fs::read(f.join("settings.json")).unwrap();
        // Stopped while it wrote the new file.
        std::fs::write(f.join("settings.tmp"), &good[..good.len() / 2]).unwrap();
        assert_eq!(size(), 0.9);
        // Stopped before the new file took its place.
        std::fs::remove_file(f.join("settings.json")).unwrap();
        std::fs::write(f.join("settings.tmp"), &good).unwrap();
        assert_eq!(size(), 0.9);
        // Damaged by a power cut: the previous one is used, and the damaged one is kept aside.
        std::fs::remove_file(f.join("settings.tmp")).unwrap();
        for bad in [&b""[..], &[0; 300], &good[..20]] {
            std::fs::write(f.join("settings.json"), bad).unwrap();
            assert_eq!(size(), 0.8);
            assert_eq!(std::fs::read(f.join("settings.bad")).unwrap(), bad);
        }
        // Saving over the damaged file must not spoil the previous one first.
        sized(&f, 100.0);
        assert_eq!(size(), 1.0);
        std::fs::remove_file(f.join("settings.json")).unwrap();
        assert_eq!(size(), 0.8);
    }

    #[test]
    fn a_file_of_a_later_version_is_left_alone() {
        let f = folder("later");
        let text = r#"{"app":"ilot","version":2,"values":{}}"#;
        std::fs::write(f.join("settings.json"), text).unwrap();
        let mut c = Config::load(Some(f.clone()));
        assert!(c.locked());
        assert_eq!(
            c.apply(&change(AWAY, Json::Bool(true))),
            Err(Problem::Unwritable)
        );
        assert!(!c.island().away);
        assert_eq!(
            std::fs::read_to_string(f.join("settings.json")).unwrap(),
            text
        );
    }

    #[test]
    fn the_old_file_is_taken_over() {
        let f = folder("old");
        let old = "notch\nlarge\nright\nslow\ntab-files\nshow-lyrics\nnotifications\n";
        std::fs::write(f.join("settings.txt"), old).unwrap();
        let c = Config::load(Some(f.clone()));
        let i = c.island();
        assert_eq!((i.theme, i.notch, i.away), (Theme::Black, true, false));
        assert_eq!((i.size, i.side, i.delay), (1.2, 1, 400));
        assert_eq!(c.text(TAB, ""), "files");
        assert!(c.bool(LYRICS, false) && c.notices_on());
        assert!(!c.bool(SCREENSHOTS, false));
        // Once saved, the new file is the only one read.
        c.save().unwrap();
        std::fs::write(f.join("settings.txt"), "glass\nsmall\n").unwrap();
        assert_eq!(Config::load(Some(f)).island().size, 1.2);
        // A first start has neither: black.
        let first = Config::load(Some(folder("first"))).island();
        assert_eq!((first.theme, first.delay), (Theme::Black, 90));
    }

    #[test]
    fn notifications_show_until_turned_off() {
        let f = folder("notices");
        let mut c = Config::load(Some(f.clone()));
        assert!(c.notices_on());
        c.apply(&change(NOTICES, Json::Bool(false))).unwrap();
        assert!(!Config::load(Some(f)).notices_on());
    }

    #[test]
    fn a_profile_changes_only_what_it_holds() {
        let mut c = sized(&folder("profiles"), 120.0);
        c.apply(&change(NEW_PROFILE, " Jeu ".into())).unwrap();
        assert_eq!(c.active(), Some("Jeu"));
        c.apply(&change(THEME, "metal".into())).unwrap();
        c.apply(&change(PROFILE_APP, "C:\\Games\\Doom.EXE".into()))
            .unwrap();
        assert_eq!(
            c.apply(&change(NEW_PROFILE, "Jeu".into())),
            Err(Problem::NameTaken)
        );
        assert_eq!(
            c.apply(&change(NEW_PROFILE, "  ".into())),
            Err(Problem::BadName)
        );
        c.apply(&change(PROFILE, "".into())).unwrap();
        let shown = |c: &Config| (c.island().theme, c.island().size);
        assert_eq!(shown(&c), (Theme::Black, 1.2));

        assert!(c.follows_apps());
        assert!(c.set_front("D:\\other\\doom.exe"));
        assert_eq!(c.active(), Some("Jeu"));
        assert_eq!(shown(&c), (Theme::Metal, 1.2));
        assert!(!c.set_front("DOOM.exe"));
        assert!(c.set_front("notepad.exe"));
        assert!(!c.set_front(""));
        assert_eq!(shown(&c), (Theme::Black, 1.2));

        c.apply(&change(PROFILE, "Jeu".into())).unwrap();
        c.apply(&change(PROFILE_NAME, "Soir".into())).unwrap();
        let mut again = Config::load(c.folder.clone());
        assert_eq!(again.active(), Some("Soir"));
        assert_eq!(shown(&again), (Theme::Metal, 1.2));
        again.apply(&change(DELETE_PROFILE, Json::Null)).unwrap();
        assert_eq!(again.active(), None);
        assert!(!again.follows_apps());
    }

    #[test]
    fn a_backup_holds_all_but_the_secrets() {
        let f = folder("backup");
        let mut c = sized(&f, 120.0);
        c.secrets.insert("obs.password".into(), "00ff".into());
        c.apply(&change(NEW_PROFILE, "Jeu".into())).unwrap();
        let file = f.join("backup.json");
        c.apply(&change(EXPORT, file.to_str().unwrap().into()))
            .unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(!text.contains("secret") && !text.contains("obs.") && !text.contains("00ff"));

        let mut other = Config::load(Some(folder("backup-other")));
        other.secrets.insert("chat.key".into(), "11".into());
        other
            .apply(&change(IMPORT, file.to_str().unwrap().into()))
            .unwrap();
        assert_eq!(other.content, c.content);
        assert!(other.has_secret("chat.key") && !other.has_secret("obs.password"));
        let again = Config::load(other.folder.clone());
        assert_eq!(again.content, c.content);
        assert!(again.has_secret("chat.key"));
        assert_eq!(again.sealed("chat.key").as_deref(), Some("11"));
        assert_eq!(from_hex("00fF"), Some(vec![0, 255]));
        assert!(from_hex("0").is_none() && from_hex("+1").is_none() && from_hex("é").is_none());
    }

    #[test]
    fn a_hostile_backup_changes_nothing() {
        let f = folder("hostile");
        let mut c = sized(&f, 120.0);
        let file = f.join("bad.json");
        let saved = std::fs::read(f.join("settings.json")).unwrap();
        let long = "x".repeat(200);
        let deep = "[".repeat(100_000);
        let head = r#""app":"ilot","version":1,"values":{}"#;
        let bad = [
            (String::new(), Problem::Broken),
            ("null".into(), Problem::Broken),
            (deep, Problem::Broken),
            (r#"{"version":1,"values":{}}"#.into(), Problem::Broken),
            (r#"{"app":"ilot","values":{}}"#.into(), Problem::Broken),
            (r#"{"app":"ilot","version":1}"#.into(), Problem::Broken),
            (
                r#"{"app":"ilot","version":0,"values":{}}"#.into(),
                Problem::Broken,
            ),
            (
                r#"{"app":"ilot","version":7,"values":{}}"#.into(),
                Problem::Newer,
            ),
            (
                r#"{"app":"ilot","version":1,"values":{"":1}}"#.into(),
                Problem::Broken,
            ),
            (
                format!(r#"{{{head},"profiles":[{{"name":"{long}","values":{{}}}}]}}"#),
                Problem::Broken,
            ),
            (
                format!(r#"{{{head},"profiles":[{{"name":"a"}}]}}"#),
                Problem::Broken,
            ),
            (
                format!(
                    r#"{{{head},"profiles":[{{"name":"a","values":{{}}}},{{"name":"a","values":{{}}}}]}}"#
                ),
                Problem::Broken,
            ),
            (" ".repeat(MAX_BYTES + 1), Problem::TooLarge),
        ];
        for (text, problem) in bad {
            std::fs::write(&file, &text).unwrap();
            assert_eq!(c.import(&file), Err(problem), "{text:.80}");
            assert_eq!(c.island().size, 1.2);
        }
        assert_eq!(c.import(&f.join("none.json")), Err(Problem::Unreadable));
        assert_eq!(std::fs::read(f.join("settings.json")).unwrap(), saved);

        // Well formed, with values of the wrong kind or out of bounds.
        let odd = r#"{"app":"ilot","version":1,"profile":"ghost","secrets":{"a":"00"},"values":{
            "island.size":1e300,"island.delay":-5,"island.gap":"far","look.theme":"neon",
            "island.side":3,"look.accent":"red","island.away":"yes"}}"#;
        std::fs::write(&file, odd).unwrap();
        c.import(&file).unwrap();
        let i = c.island();
        assert_eq!((i.size, i.delay, i.gap, i.side), (1.5, 0, 8.0, 0));
        assert!(i.theme == Theme::Black && !i.away && !c.has_secret("a"));
        assert_eq!(c.active(), None);
    }

    #[test]
    fn a_held_slider_is_not_written_to_the_disk() {
        let f = folder("live");
        let mut c = sized(&f, 120.0);
        let held = Change {
            live: true,
            ..change(SIZE.id, Json::Number(80.0))
        };
        c.apply(&held).unwrap();
        assert_eq!(c.island().size, 0.8);
        assert_eq!(Config::load(Some(f)).island().size, 1.2);
    }

    #[test]
    fn a_value_too_large_is_refused() {
        let mut c = sized(&folder("large"), 120.0);
        let text = "x".repeat(MAX_BYTES);
        let done = c.apply(&change("widget.note", Json::String(text)));
        assert_eq!(done, Err(Problem::TooLarge));
        assert_eq!(c.get("widget.note"), None);
        c.save().unwrap();
    }

    #[test]
    fn the_music_is_shown_as_asked() {
        let mut c = Config::load(None);
        let style = crate::music::Style {
            cover_color: true,
            ..Default::default()
        };
        assert_eq!(c.music(), (Default::default(), style));
        c.set(BAR, "dots".into());
        c.set(VISUAL, "neon".into());
        c.set(APPS_SHOWN, "except".into());
        c.set(APP_NAMES, "Chrome".into());
        let (filter, style) = c.music();
        assert_eq!((style.bar, style.visual), (Bar::Dots, Visual::None));
        assert!(!filter.allows("chrome.exe", String::new));
    }

    #[test]
    fn a_tab_can_be_removed_and_brought_back() {
        let mut c = Config::load(None);
        assert_eq!(c.tabs().len(), TABS.len() - 1);
        assert!(!c.tabs().contains(&Tab::Lyrics));
        for tab in TABS {
            c.set(&tab_id(tab), Json::Bool(false));
        }
        assert_eq!(c.tabs(), [Tab::Music, Tab::Board]);
        c.set("tabs.phone", Json::Bool(true));
        assert_eq!(c.tabs(), [Tab::Music, Tab::Board, Tab::Phone]);
    }

    #[test]
    fn the_home_shows_what_was_chosen() {
        let mut c = Config::load(None);
        assert_eq!(c.home(), Home::default());
        for (id, value) in HOME.into_iter().zip(["files", "gone", "files", ""]) {
            c.set(id, value.into());
        }
        c.set(HOME_BUTTON, "lock".into());
        let (home, usual) = (c.home(), Home::default().squares);
        let files = home::Square::Files;
        assert_eq!(home.squares, [files, usual[1], files, usual[3]]);
        assert_eq!(home.button, home::Button::Lock);
    }

    #[test]
    fn the_window_offers_what_the_file_says() {
        let mut c = Config::load(None);
        c.set(SCREEN, "gone".into());
        for french in [true, false] {
            let all = c.sections(french, &[("s2".into(), "Dell".into())]);
            let mut ids = std::collections::HashSet::new();
            for row in all.iter().flat_map(|s| &s.rows) {
                assert!(ids.insert(row.id.clone()), "{} twice", row.id);
                assert!(!row.help.is_empty(), "{} says nothing", row.id);
                if let Kind::Choice { now, options } = &row.kind {
                    assert!(options.iter().any(|o| o.0 == *now), "{}", row.id);
                }
            }
        }
    }
}
