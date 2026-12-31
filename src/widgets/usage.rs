//! Time spent in each app, counted from the changes of active window. It stays on this PC.

use super::time::DAY;
use crate::json::{Json, object, parse_json};

const DAYS: i64 = 7;
/// Apps kept for a day.
const APPS: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct App {
    pub name: String,
    pub seconds: f64,
    pub game: bool,
}

/// Times are in seconds from 1970, UTC, and `offset` leads to the time of this PC.
#[derive(Debug, Default, PartialEq)]
pub struct Usage {
    /// The number of each day, with its apps.
    days: Vec<(i64, Vec<App>)>,
    /// The active app, and from when it is not counted yet.
    current: Option<(String, bool, f64)>,
}

impl Usage {
    /// Another app is active, or none: the screen is off or locked.
    pub fn switch(&mut self, now: f64, offset: f64, app: Option<(String, bool)>) {
        self.count(now, offset);
        self.current = app.map(|(name, game)| (name, game, now));
    }

    /// Adds the time of the active app up to now.
    pub fn count(&mut self, now: f64, offset: f64) {
        let Some((name, game, since)) = &mut self.current else {
            return;
        };
        let elapsed = now - *since;
        *since = now;
        // The clock was changed, or the PC slept without a word.
        if !(0.0..DAY).contains(&elapsed) {
            return;
        }
        let (name, game) = (name.clone(), *game);
        let today = ((now + offset) / DAY).floor() as i64;
        let since_midnight = (now + offset).rem_euclid(DAY);
        self.add(today, &name, game, elapsed.min(since_midnight));
        if elapsed > since_midnight {
            self.add(today - 1, &name, game, elapsed - since_midnight);
        }
        self.days
            .retain(|d| (today - DAYS + 1..=today).contains(&d.0));
    }

    fn add(&mut self, day: i64, name: &str, game: bool, seconds: f64) {
        let i = match self.days.iter().position(|d| d.0 == day) {
            Some(i) => i,
            None => {
                self.days.push((day, Vec::new()));
                self.days.len() - 1
            }
        };
        let apps = &mut self.days[i].1;
        if let Some(app) = apps.iter_mut().find(|a| a.name == name) {
            app.seconds += seconds;
            app.game |= game;
        } else if apps.len() < APPS {
            apps.push(App {
                name: name.into(),
                seconds,
                game,
            });
        }
    }

    /// Apps of a day, the most used first.
    pub fn day(&self, day: i64, games: bool) -> Vec<&App> {
        let days = self.days.iter().filter(|d| d.0 == day);
        let mut apps: Vec<&App> = days
            .flat_map(|d| &d.1)
            .filter(|a| a.game || !games)
            .collect();
        apps.sort_by(|a, b| b.seconds.total_cmp(&a.seconds));
        apps
    }

    /// Seconds over the last seven days.
    pub fn week(&self, games: bool) -> f64 {
        let apps = self.days.iter().flat_map(|d| &d.1);
        apps.filter(|a| a.game || !games).map(|a| a.seconds).sum()
    }

    pub fn clear(&mut self) {
        self.days.clear();
    }

    pub fn write(&self) -> String {
        let app = |a: &App| {
            object([
                ("name", a.name.as_str().into()),
                ("seconds", Json::Number(a.seconds.round())),
                ("game", Json::Bool(a.game)),
            ])
        };
        let day = |(number, apps): &(i64, Vec<App>)| {
            object([
                ("day", Json::Number(*number as f64)),
                ("apps", Json::Array(apps.iter().map(app).collect())),
            ])
        };
        object([("days", Json::Array(self.days.iter().map(day).collect()))]).to_string()
    }

    pub fn read(bytes: &[u8]) -> Usage {
        let app = |a: &Json| {
            Some(App {
                name: a.str("name")?.chars().take(100).collect(),
                seconds: a.number("seconds")?.clamp(0.0, DAY),
                game: a.bool("game")?,
            })
        };
        let day = |d: &Json| {
            let apps = d.list("apps").iter().filter_map(app).take(APPS);
            Some((d.number("day")? as i64, apps.collect()))
        };
        let json = parse_json(bytes).unwrap_or(Json::Null);
        let days = json.list("days").iter().filter_map(day);
        Usage {
            days: days.take(DAYS as usize).collect(),
            current: None,
        }
    }
}

/// "3 h 05" or "12 min".
pub fn show(seconds: f64) -> String {
    let minutes = (seconds / 60.0) as u64;
    match minutes / 60 {
        0 => format!("{minutes} min"),
        h => format!("{h} h {:02}", minutes % 60),
    }
}

/// Is this program in the folder of a game store?
// shortcut: a game installed elsewhere only counts while it has the screen for itself, let the user
// mark games if some are missed
pub fn is_game(path: &str) -> bool {
    let path = path.to_lowercase();
    [
        "\\steamapps\\common\\",
        "\\epic games\\",
        "\\xboxgames\\",
        "\\gog galaxy\\games\\",
        "\\gog games\\",
        "\\riot games\\",
        "\\ubisoft game launcher\\games\\",
        "\\ea games\\",
        "\\battle.net\\games\\",
        "\\origin games\\",
        "\\rockstar games\\",
        "\\amazon games\\library\\",
        "\\roblox\\versions\\",
        // The Java that comes with Minecraft.
        "\\runtime\\java-runtime-",
    ]
    .iter()
    .any(|folder| path.contains(folder))
        // The stores themselves live there too.
        && !["launcher", "riotclient"].iter().any(|n| {
            path.rsplit('\\').next().is_some_and(|file| file.contains(n))
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn app(name: &str, game: bool) -> Option<(String, bool)> {
        Some((name.into(), game))
    }

    fn seconds(usage: &Usage, day: i64, games: bool) -> Vec<(&str, f64)> {
        let apps = usage.day(day, games).into_iter();
        apps.map(|a| (a.name.as_str(), a.seconds)).collect()
    }

    #[test]
    fn time_goes_to_the_active_app_and_its_day() {
        let mut u = Usage::default();
        let noon = 100.0 * DAY + DAY / 2.0;
        u.switch(noon, 0.0, app("a", false));
        u.switch(noon + 60.0, 0.0, app("game", true));
        u.switch(noon + 160.0, 0.0, None);
        u.switch(noon + 5000.0, 0.0, app("a", false));
        u.count(noon + 5010.0, 0.0);
        u.count(noon + 5010.0, 0.0);
        assert_eq!(seconds(&u, 100, false), [("game", 100.0), ("a", 70.0)]);
        assert_eq!(seconds(&u, 100, true), [("game", 100.0)]);
        assert_eq!((u.week(false), u.week(true)), (170.0, 100.0));
        u.current = None;
        assert_eq!(Usage::read(u.write().as_bytes()), u);
    }

    #[test]
    fn midnight_is_the_one_of_this_pc() {
        let mut u = Usage::default();
        // 22:59:50 UTC is ten seconds before midnight at UTC+1.
        let t = 100.0 * DAY + 23.0 * 3600.0 - 10.0;
        u.switch(t, 3600.0, app("a", false));
        u.count(t + 30.0, 3600.0);
        assert_eq!(seconds(&u, 100, false), [("a", 10.0)]);
        assert_eq!(seconds(&u, 101, false), [("a", 20.0)]);
        // A week later, the first days are forgotten. The jump itself is not time in the app.
        u.count(t + 7.0 * DAY, 3600.0);
        u.count(t + 7.0 * DAY + 5.0, 3600.0);
        assert_eq!(seconds(&u, 100, false), []);
        assert_eq!(seconds(&u, 107, false), [("a", 5.0)]);
        // The clock goes back.
        u.count(t, 3600.0);
        assert_eq!(u.week(false), 25.0);
    }

    #[test]
    fn damaged_files_and_too_many_apps() {
        for file in ["", "3", "{\"days\":[{\"day\":1,\"apps\":[{}]},{}]}"] {
            assert_eq!(Usage::read(file.as_bytes()).week(false), 0.0);
        }
        let mut u = Usage::default();
        for i in 0..1000 {
            u.switch(DAY + i as f64, 0.0, app(&i.to_string(), false));
        }
        assert_eq!(u.day(1, false).len(), APPS);
    }

    #[test]
    fn games_are_known_by_their_folder() {
        assert!(is_game(r"D:\SteamLibrary\steamapps\common\Hades\Hades.exe"));
        assert!(is_game(r"C:\XboxGames\Forza\Content\forza.exe"));
        assert!(!is_game(
            r"C:\Program Files (x86)\Epic Games\Launcher\EpicGamesLauncher.exe"
        ));
        assert!(!is_game(
            r"C:\Riot Games\Riot Client\RiotClientServices.exe"
        ));
        assert!(!is_game(r"C:\Program Files\Google\Chrome\chrome.exe"));
        assert!(is_game(
            r"C:\Users\a\AppData\Roaming\.minecraft\runtime\java-runtime-gamma\bin\javaw.exe"
        ));
        assert!(!is_game(r"C:\Program Files\Java\jre\bin\javaw.exe"));
    }

    #[test]
    fn durations_in_words() {
        assert_eq!(show(59.0), "0 min");
        assert_eq!(show(11_130.0), "3 h 05");
    }
}
