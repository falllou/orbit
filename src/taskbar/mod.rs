//! A bar that takes the place of the taskbar of Windows, off until the user asks for it.
//!
//! `guard` gives the taskbar of Windows back in every case, and is made before anything is
//! hidden. `Taskbar::start` shows the bars; dropping it restores everything.

pub mod apps;
mod center;
pub mod compact;
pub mod guard;
pub mod keys;
pub mod layout;
#[cfg(windows)]
mod preview;
pub mod progress;
#[cfg(windows)]
pub mod quick;
#[cfg(windows)]
pub mod shell;
#[cfg(windows)]
mod shrink;
mod tiles;
mod tray;
#[cfg(windows)]
pub mod tray_host;
#[cfg(windows)]
mod tray_panel;
#[cfg(windows)]
mod win;

use crate::json::{Json, object, parse_json};
use crate::widgets::{self, Saved, Size};
use apps::{MAX_PINS, Pin};
pub use layout::Style;
use layout::{Edge, Side};

#[cfg(windows)]
pub use win::{Taskbar, probe, probe_pictures};

const VERSION: f64 = 3.0;
const FILE: &str = "taskbar.json";
pub const MAX_WIDGETS: usize = 8;

/// What the user chose, in %APPDATA%\ilot\taskbar.json.
#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    /// Off by default.
    pub on: bool,
    pub edge: Edge,
    pub style: Style,
    /// Only the apps and the clock.
    pub minimal: bool,
    /// The bar leaves the screen until the pointer comes to its edge.
    pub hide: bool,
    /// No icon grows under the pointer.
    pub still: bool,
    /// The Windows key alone opens the menu of the island.
    pub win_key: bool,
    /// With that key, the Start menu of Windows does not run: see `windows_start`.
    pub no_start: bool,
    /// A line under the icon of an app that is working.
    pub progress: bool,
    /// A minimized window goes to its icon.
    pub shrink: bool,
    pub widgets: Vec<Saved>,
    /// How many of them, the first ones, are before the apps.
    pub left: usize,
    pub pins: Vec<Pin>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings::read(b"{}")
    }
}

impl Settings {
    pub fn load() -> Settings {
        let file = crate::store::path(FILE).and_then(|p| std::fs::read(p).ok());
        Settings::read(&file.unwrap_or_default())
    }

    pub fn side(&self) -> Side {
        Side {
            edge: self.edge,
            style: self.style,
        }
    }

    pub fn save(&self) {
        let path = crate::store::path(FILE).ok_or(std::io::ErrorKind::NotFound.into());
        let done = path.and_then(|p| crate::store::replace_file(&p, self.write().as_bytes()));
        if let Err(e) = done {
            #[cfg(windows)]
            crate::log(&format!("taskbar not saved: {e}"));
            #[cfg(not(windows))]
            let _ = e;
        }
    }

    /// For the next start too.
    pub fn turn_off() {
        let mut settings = Settings::load();
        if settings.on {
            settings.on = false;
            settings.save();
        }
    }

    fn write(&self) -> String {
        let edge = Edge::ALL.iter().find(|e| e.0 == self.edge);
        let style = Style::ALL.iter().find(|s| s.0 == self.style);
        let widgets = parse_json(widgets::write_all(&self.widgets).as_bytes());
        let widgets = widgets.map_or(Vec::new(), |w| w.list("widgets").to_vec());
        object([
            ("version", Json::Number(VERSION)),
            ("on", Json::Bool(self.on)),
            ("edge", edge.map_or("", |e| e.1).into()),
            ("style", style.map_or("", |s| s.1).into()),
            ("minimal", Json::Bool(self.minimal)),
            ("hide", Json::Bool(self.hide)),
            ("still", Json::Bool(self.still)),
            ("win_key", Json::Bool(self.win_key)),
            ("no_start", Json::Bool(self.no_start)),
            ("progress", Json::Bool(self.progress)),
            ("shrink", Json::Bool(self.shrink)),
            ("widgets", Json::Array(widgets)),
            ("left", Json::Number(self.left as f64)),
            (
                "pins",
                Json::Array(self.pins.iter().map(Pin::write).collect()),
            ),
        ])
        .to_string()
    }

    fn read(bytes: &[u8]) -> Settings {
        let json = parse_json(bytes).unwrap_or(Json::Null);
        let on = |key| json.bool(key).unwrap_or(false);
        // Files without a version are from when these two were off for everybody.
        let known = json.number("version").is_some();
        let unless = |key| !known || json.bool(key).unwrap_or(true);
        let edge = Edge::ALL.iter().find(|e| json.str("edge") == Some(e.1));
        let style = Style::ALL.iter().find(|s| json.str("style") == Some(s.1));
        let mut widgets = widgets::read_all(bytes).unwrap_or_default();
        widgets.truncate(MAX_WIDGETS);
        if json.number("version").unwrap_or(0.0) < 3.0 {
            // They had one size, saved as the smallest: the medium one of now.
            widgets.iter_mut().for_each(|w| w.size = Size::Medium);
        }
        Settings {
            on: on("on"),
            edge: edge.map_or(Edge::default(), |e| e.0),
            style: style.map_or(Style::default(), |s| s.0),
            minimal: on("minimal"),
            hide: unless("hide"),
            still: on("still"),
            win_key: unless("win_key"),
            no_start: on("no_start"),
            progress: on("progress"),
            shrink: on("shrink"),
            left: (json.number("left").unwrap_or(0.0) as usize).min(widgets.len()),
            widgets,
            pins: json
                .list("pins")
                .iter()
                .filter_map(Pin::read)
                .take(MAX_PINS)
                .collect(),
        }
    }
}

#[cfg(windows)]
pub fn french() -> bool {
    // The low ten bits hold the language; 0x0c is French.
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x0c }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::launcher::Target;
    use crate::widgets::Kind;

    #[test]
    fn settings_read_back_and_are_off_by_default() {
        assert_eq!(Settings::read(b"nonsense"), Settings::default());
        let first = Settings::default();
        assert!(!first.on && first.win_key && first.hide);
        assert!(!first.progress && !first.shrink && !first.no_start);
        let old = Settings::read(br#"{"on":true,"hide":false,"win_key":false}"#);
        assert!(old.on && old.win_key && old.hide);
        let widget = Saved {
            kind: Kind::Weather,
            size: Size::Small,
            x: 0.0,
            y: 0.0,
            locked: false,
            text: "Liège".into(),
            place: None,
            chrome: false,
            tint: Default::default(),
        };
        let all = Settings {
            on: true,
            edge: Edge::Right,
            style: Style::Island,
            hide: false,
            win_key: false,
            no_start: true,
            progress: true,
            shrink: true,
            widgets: vec![widget],
            left: 1,
            pins: vec![Pin {
                app: apps::Identity::default(),
                target: Target::app("a!b").unwrap(),
                name: "é".into(),
                profile: None,
            }],
            ..Default::default()
        };
        assert_eq!(Settings::read(all.write().as_bytes()), all);
        let much = all.write().replace("\"left\":1", "\"left\":-7");
        assert_eq!(Settings::read(much.as_bytes()).left, 0);
        let much = all.write().replace("\"left\":1", "\"left\":1e99");
        assert_eq!(Settings::read(much.as_bytes()).left, 1);
        let before = all.write().replace("\"version\":3", "\"version\":2");
        assert_ne!(before, all.write());
        let widgets = Settings::read(before.as_bytes()).widgets;
        assert_eq!(widgets[0].size, Size::Medium, "they look as they did");
    }
}
