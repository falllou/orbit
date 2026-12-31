//! Which button each window goes to, and in which order the buttons are.

use crate::json::{Json, object};
use crate::launcher::Target;
use std::path::PathBuf;

/// What tells an app from another: its AppUserModelID, which a browser changes for each of its
/// profiles, and its program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Identity {
    pub id: Option<String>,
    pub exe: Option<String>,
}

fn same(a: &Option<String>, b: &Option<String>) -> bool {
    matches!((a, b), (Some(a), Some(b)) if a.to_lowercase() == b.to_lowercase())
}

impl Identity {
    pub fn key(&self) -> String {
        let either = self.id.as_ref().or(self.exe.as_ref());
        either.map(|s| s.to_lowercase()).unwrap_or_default()
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Window {
    pub handle: isize,
    pub title: String,
    pub app: Identity,
    pub minimized: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Pin {
    pub app: Identity,
    pub target: Target,
    pub name: String,
    /// Folder of the profile of a browser, given back to it when it starts.
    pub profile: Option<String>,
}

pub const MAX_PINS: usize = 60;

impl Pin {
    pub fn write(&self) -> Json {
        let text = |t: &Option<String>| t.as_deref().map_or(Json::Null, Json::from);
        let (kind, value) = match &self.target {
            Target::Path(p) => ("file", p.to_str().unwrap_or("")),
            Target::App(id) => ("app", id.as_str()),
            Target::Link(l) => ("link", l.as_str()),
        };
        object([
            (kind, value.into()),
            ("name", self.name.as_str().into()),
            ("id", text(&self.app.id)),
            ("exe", text(&self.app.exe)),
            ("profile", text(&self.profile)),
        ])
    }

    /// The same checks as when it was pinned: the file may have been changed since.
    pub fn read(json: &Json) -> Option<Pin> {
        let target = match (json.str("file"), json.str("app")) {
            (Some(p), _) => Target::path(PathBuf::from(p), false),
            (_, Some(id)) => Target::app(id),
            _ => None,
        }?;
        let text = |key| json.str(key).filter(|t| t.len() <= 1024).map(String::from);
        Some(Pin {
            app: Identity {
                id: text("id"),
                exe: text("exe"),
            },
            target,
            name: json.str("name")?.chars().take(100).collect(),
            profile: json.str("profile").and_then(profile),
        })
    }
}

/// Only the name of a folder: it goes on the command line of a browser.
pub fn profile(name: &str) -> Option<String> {
    let fine = |c: char| c.is_ascii_alphanumeric() || c == ' ' || c == '_' || c == '-';
    (!name.is_empty() && name.len() <= 64 && name.chars().all(fine)).then(|| name.into())
}

/// The profile in the command a browser gives to be started again.
pub fn profile_in(command: &str) -> Option<String> {
    let after = command.split_once("--profile-directory=")?.1;
    let name = match after.strip_prefix('"') {
        Some(quoted) => quoted.split('"').next()?,
        // The whole argument may be in quotes, with its name.
        None if command.contains("\"--profile-directory=") => after.split('"').next()?,
        None => after.split(' ').next()?,
    };
    profile(name)
}

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub key: String,
    pub pin: Option<usize>,
    pub windows: Vec<Window>,
}

/// The pinned apps first, then the others in the order of `order`, which learns the new ones.
pub fn group(pins: &[Pin], windows: &[Window], order: &mut Vec<String>) -> Vec<App> {
    let mut apps: Vec<App> = pins
        .iter()
        .enumerate()
        .map(|(i, pin)| App {
            key: pin.app.key(),
            pin: Some(i),
            windows: Vec::new(),
        })
        .collect();
    let mut others: Vec<App> = Vec::new();
    for window in windows {
        let app = &window.app;
        let by_id = pins.iter().position(|p| same(&p.app.id, &app.id));
        // A program that gives no name of its own, or a pin that knows none. Two that differ are
        // two profiles.
        // shortcut: an app that names itself for its whole process, and whose shortcut starts
        // another program, gets a second button, until Windows has a way to read that name
        let by_exe = || {
            let near =
                |p: &Pin| same(&p.app.exe, &app.exe) && (p.app.id.is_none() || app.id.is_none());
            pins.iter().position(near)
        };
        if let Some(i) = by_id.or_else(by_exe) {
            apps[i].windows.push(window.clone());
            continue;
        }
        let key = app.key();
        match others.iter_mut().find(|a| a.key == key) {
            Some(app) => app.windows.push(window.clone()),
            None => others.push(App {
                key,
                pin: None,
                windows: vec![window.clone()],
            }),
        }
    }
    order.retain(|key| others.iter().any(|a| a.key == *key));
    for app in &others {
        if !order.contains(&app.key) {
            order.push(app.key.clone());
        }
    }
    others.sort_by_key(|a| order.iter().position(|key| *key == a.key));
    for app in apps.iter_mut().chain(&mut others) {
        // The front window changes all the time: the previews keep their order.
        app.windows.sort_by_key(|w| w.handle);
    }
    apps.extend(others);
    apps
}

/// What to change when the app `from` is dropped at the place `to`.
#[derive(Debug, PartialEq)]
pub enum Moved {
    Nothing,
    /// A pin goes from one place to another.
    Pin(usize, usize),
    /// An open app dropped among the pins becomes one.
    NewPin(usize),
    /// An open app goes to another place in `order`.
    Order(usize, usize),
}

pub fn moved(pins: usize, count: usize, from: usize, to: usize) -> Moved {
    let to = to.min(count.saturating_sub(1));
    if from == to || from >= count {
        Moved::Nothing
    } else if from < pins {
        match to.min(pins - 1) {
            to if to == from => Moved::Nothing,
            to => Moved::Pin(from, to),
        }
    } else if to < pins {
        Moved::NewPin(to)
    } else {
        Moved::Order(from - pins, to - pins)
    }
}

/// Where it goes for real: a pin stays among the pins.
pub fn landing(pins: usize, count: usize, from: usize, to: usize) -> usize {
    match moved(pins, count, from, to) {
        Moved::Nothing => from,
        Moved::Pin(_, to) | Moved::NewPin(to) => to,
        Moved::Order(_, to) => pins + to,
    }
}

pub fn shift<T>(list: &mut Vec<T>, from: usize, to: usize) {
    if from < list.len() {
        let item = list.remove(from);
        list.insert(to.min(list.len()), item);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn identity(id: &str, exe: &str) -> Identity {
        let some = |t: &str| (!t.is_empty()).then(|| t.to_string());
        Identity {
            id: some(id),
            exe: some(exe),
        }
    }

    fn window(handle: isize, id: &str, exe: &str) -> Window {
        Window {
            handle,
            title: String::new(),
            app: identity(id, exe),
            minimized: false,
        }
    }

    fn pin(id: &str, exe: &str) -> Pin {
        Pin {
            app: identity(id, exe),
            target: Target::app("x").unwrap(),
            name: "x".into(),
            profile: None,
        }
    }

    fn seen(apps: &[App]) -> Vec<(&str, Vec<isize>)> {
        let handles = |a: &App| a.windows.iter().map(|w| w.handle).collect();
        apps.iter().map(|a| (a.key.as_str(), handles(a))).collect()
    }

    #[test]
    fn windows_join_by_name_then_by_program() {
        let pins = [
            pin("Chrome", r"C:\chrome.exe"),
            pin("", r"C:\Notes.exe"),
            pin("Pad", r"C:\pad.exe"),
        ];
        let windows = [
            window(9, "chrome", r"C:\chrome.exe"),
            window(8, "Chrome.Profile1", r"C:\chrome.exe"),
            window(7, "", r"c:\notes.EXE"),
            window(6, "", r"C:\pad.exe"),
            window(5, "", r"C:\other.exe"),
            window(4, "", r"C:\other.exe"),
            window(3, "notes!App", r"C:\notes.exe"),
            window(2, "", ""),
        ];
        let mut order = Vec::new();
        let apps = group(&pins, &windows, &mut order);
        assert_eq!(
            seen(&apps),
            [
                ("chrome", vec![9]),
                (r"c:\notes.exe", vec![3, 7]),
                ("pad", vec![6]),
                // One button for each profile.
                ("chrome.profile1", vec![8]),
                (r"c:\other.exe", vec![4, 5]),
                ("", vec![2]),
            ]
        );
    }

    #[test]
    fn open_apps_keep_their_place() {
        let mut order = Vec::new();
        let (a, b, c) = (window(1, "a", ""), window(2, "b", ""), window(3, "c", ""));
        group(&[], &[a.clone(), b.clone(), c.clone()], &mut order);
        let apps = group(&[], &[c.clone(), a.clone(), b.clone()], &mut order);
        assert_eq!(
            apps.iter().map(|a| &a.key).collect::<Vec<_>>(),
            ["a", "b", "c"]
        );
        // Closed, then opened again: at the end.
        group(&[], &[c.clone(), b.clone()], &mut order);
        group(&[], &[a, b, c], &mut order);
        assert_eq!(order, ["b", "c", "a"]);
    }

    #[test]
    fn drops() {
        // Three pins, then two open apps.
        let m = |from, to| moved(3, 5, from, to);
        assert_eq!(m(0, 0), Moved::Nothing);
        assert_eq!(m(0, 1), Moved::Pin(0, 1));
        assert_eq!(m(0, 2), Moved::Pin(0, 2));
        assert_eq!(m(0, 5), Moved::Pin(0, 2), "a pin stays among the pins");
        assert_eq!(m(2, 5), Moved::Nothing);
        assert_eq!(m(2, 0), Moved::Pin(2, 0));
        assert_eq!(m(4, 1), Moved::NewPin(1));
        assert_eq!(m(4, 3), Moved::Order(1, 0));
        assert_eq!(m(3, 4), Moved::Order(0, 1));
        assert_eq!(m(9, 0), Moved::Nothing);
        assert_eq!(moved(0, 0, 0, 0), Moved::Nothing);
        let lands = |from, to| landing(3, 5, from, to);
        assert_eq!((lands(0, 4), lands(1, 1), lands(4, 1)), (2, 1, 1));
        assert_eq!((lands(3, 4), lands(4, 9)), (4, 4));
        let mut list = vec![1, 2, 3];
        shift(&mut list, 0, 2);
        assert_eq!(list, [2, 3, 1]);
        shift(&mut list, 7, 0);
        assert_eq!(list, [2, 3, 1]);
    }

    #[test]
    fn profiles() {
        for (command, name) in [
            (
                r#""C:\chrome.exe" --profile-directory="Profile 1""#,
                "Profile 1",
            ),
            (
                r#"C:\chrome.exe --profile-directory=Default --x"#,
                "Default",
            ),
            (
                r#""C:\c.exe" "--profile-directory=Profile 2" -a"#,
                "Profile 2",
            ),
        ] {
            assert_eq!(profile_in(command).as_deref(), Some(name), "{command}");
        }
        assert_eq!(profile_in("chrome.exe"), None);
        assert_eq!(
            profile_in(r#"--profile-directory="a" & calc""#).as_deref(),
            Some("a")
        );
        assert_eq!(profile("../x"), None);
        assert_eq!(profile("a\" --load"), None);
    }

    #[test]
    fn pins_read_back() {
        let mut p = pin("Chrome", r"C:\chrome.exe");
        p.profile = Some("Profile 1".into());
        assert_eq!(Pin::read(&p.write()), Some(p.clone()));
        let bad = object([("file", r"C:\evil.bat".into()), ("name", "x".into())]);
        assert_eq!(Pin::read(&bad), None);
    }
}
