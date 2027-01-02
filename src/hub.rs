//! The tabs made of lines: controls, tools and agents. Each line says what a click on it does.

use crate::agents::{self, Agent, Agents, Runner};
use crate::call_apps::{self, CallApps};
use crate::calls::{self, Alert, Calls};
use crate::camera::Camera;
use crate::capture::{self, Capture};
use crate::chat::Chat;
use crate::claude_app::{self, ClaudeApp};
use crate::controls::{self, Controls, Power};
use crate::extras::{Do, Extras, Part};
use crate::face::Mood;
use crate::hotkeys::{ACTIONS, Binding, Hotkeys, Shortcut};
use crate::icons;
use crate::json::Json;
use crate::launcher::{self, Launcher, Slot};
use crate::levels::Levels;
use crate::logic::{self, Tab};
use crate::media::Track;
use crate::panes::{AgentsView, Asked, CallsView, Chip, PhoneView, Side, SitesView};
use crate::panes::{InCallView, Pane, RingView};
use crate::phone;
use crate::privacy::Use;
use crate::prompt;
use crate::record::Sound;
use crate::scripts::{Local, Tile, Tiles};
use crate::settings::{Change, Kind, Page, Row, Section};
use crate::store;
use std::cell::RefCell;
use std::path::PathBuf;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

/// What the threads of the modules tell the island.
pub enum News {
    /// A shortcut was pressed.
    Press(&'static str),
    Capture(capture::Event),
    /// What the user chose for a place of the launcher.
    Place(usize, Slot),
    /// The apps the user can put in a place.
    Apps(usize, Vec<Slot>),
    Say(String),
    ChatClosed,
    /// From the phone. Private: never logged.
    Phone(phone::Event),
    /// A dialog of the extras ended.
    Extra(Do),
    Changed,
}

/// What a click does.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Nothing,
    Expand(Group),
    Mic,
    Wifi(bool),
    Network(String),
    FindNetworks,
    Bluetooth(bool),
    Night(bool),
    Quiet(bool),
    Power(Power),
    Device(String),
    /// These three take the place of the click on the line.
    Volume,
    Brightness,
    Strength,
    MuteSound(bool),
    /// An app that uses the microphone without being a call, or is one again.
    Ignore(String, bool),
    TestMic(bool),
    /// On the call of an app of the PC.
    Call(call_apps::Do),
    Chime,
    Camera,
    Screenshot,
    Snip,
    Color,
    /// With the sound of the PC, with the microphone.
    Film(bool, bool),
    /// A place of the launcher.
    Open(usize),
    Choose(usize, bool),
    PickApp(usize),
    Empty(usize),
    Show(PathBuf),
    /// "claude" or "codex".
    Connect(&'static str),
    /// Shows this one. The rest is in its menu.
    Agent(String, String),
    /// To the question of this number: whether it is allowed.
    Answer(u64, bool),
    /// To the question of this number, which has choices.
    Pick(u64, agents::Pick),
    NewTalk(String, String),
    StopAgent(String, String),
    Reply(String, String),
    Forget(String, String),
    ClearTile(String),
    /// A text the phone sent.
    CopyText(String),
    /// The panel that searches the copies.
    Paste,
    Extra(Do),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Group {
    Networks,
    Paired,
    Night,
    Captures,
}

pub struct Item {
    pub text: String,
    /// Under the text, where there is room for it.
    pub sub: String,
    pub icon: &'static str,
    pub bright: bool,
    /// On, or the one in use.
    pub marked: bool,
    /// Draws a bar, 0 to 1.
    pub level: Option<f32>,
    pub act: Act,
    /// The list its chevron opens.
    pub group: Option<Group>,
}

/// A line that only says something.
pub fn note(text: impl Into<String>) -> Item {
    Item {
        text: text.into(),
        sub: String::new(),
        icon: "",
        bright: false,
        marked: false,
        level: None,
        act: Act::Nothing,
        group: None,
    }
}

pub fn line(text: impl Into<String>, act: Act) -> Item {
    Item {
        bright: true,
        icon: icon(&act),
        act,
        ..note(text)
    }
}

/// Empty for those that have no picture of their own.
pub fn icon(act: &Act) -> &'static str {
    match act {
        Act::Expand(Group::Captures) | Act::Show(_) => icons::IMAGE,
        Act::Color => icons::PIPETTE,
        Act::Volume => icons::VOLUME_2,
        Act::Brightness => icons::SUN,
        Act::Strength => icons::MOON,
        Act::Network(_) => icons::WIFI,
        Act::FindNetworks => icons::SEARCH,
        Act::Agent(..) => icons::BOT,
        Act::Connect(_) => icons::LINK,
        Act::ClearTile(_) => icons::TERMINAL,
        Act::CopyText(_) | Act::Paste => icons::CLIPBOARD,
        Act::Extra(what) => match what {
            Do::NewReminder => icons::ALARM_CLOCK,
            Do::Done(_) => icons::BELL_RING,
            Do::AddSource => icons::PLUS,
            Do::DropSource(_) | Do::Unfold(Part::Sources) => icons::CALENDAR,
            Do::Unfold(Part::Widgets) | Do::Widget(_) => icons::LAYOUT_DASHBOARD,
            Do::ShowDrawer => icons::GLOBE,
            Do::AllowFrames => icons::GAUGE,
            Do::Unfold(Part::Live) | Do::Send(_) => icons::RADIO,
            _ => icons::VIDEO,
        },
        _ => "",
    }
}

/// A tile of the controls: its name, and what it is now.
fn tile(icon: &'static str, name: &str, sub: impl Into<String>, on: bool, act: Act) -> Item {
    Item {
        sub: sub.into(),
        icon,
        ..switch(name, on, act)
    }
}

pub fn switch(text: &str, on: bool, act: Act) -> Item {
    Item {
        marked: on,
        ..line(text, act)
    }
}

pub fn bar(text: &str, percent: u8, act: Act) -> Item {
    Item {
        level: Some(f32::from(percent.min(100)) / 100.0),
        ..line(text, act)
    }
}

/// Start of the names of the shortcuts among the settings.
const KEYS: &str = "keys.";
/// Start of the names of the buttons that copy what an agent needs to talk to the island.
pub const SETUP: &str = "setup.";
pub const CLAUDE: &str = "agents.claude";
pub const CODEX: &str = "agents.codex";
pub const LIMITS: &str = "agents.limits";

struct Texts {
    color: &'static str,
    film: &'static str,
    film_sound: &'static str,
    film_voice: &'static str,
    captures: &'static str,
    file: &'static str,
    folder: &'static str,
    app: &'static str,
    empty: &'static str,
    open: &'static str,
    copied: &'static str,
    saved: &'static str,
    not_opened: &'static str,
    not_saved: &'static str,
    on_off: [&'static str; 2],
    sound: [&'static str; 2],
    silence: &'static str,
    battery: &'static str,
    supply: [&'static str; 3],
    mute: &'static str,
    unmute: &'static str,
    heed: &'static str,
    reply: &'static str,
    connect: &'static str,
    stop: &'static str,
    new_talk: &'static str,
    forget: &'static str,
    call: &'static str,
}

fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            color: "Pipette",
            film: "Filmer l'écran",
            film_sound: "Filmer avec le son du PC",
            film_voice: "Filmer avec le son du PC et le micro",
            captures: "Captures",
            file: "Choisir un programme…",
            folder: "Choisir un dossier…",
            app: "Depuis le menu Démarrer…",
            empty: "Libérer cette place",
            open: "Ouvrir",
            copied: "Copié",
            saved: "Enregistré",
            not_opened: "Impossible à ouvrir",
            not_saved: "Non enregistré",
            on_off: ["Éteint", "Allumé"],
            sound: ["Coupé", "Actif"],
            silence: "Son",
            battery: "Batterie",
            supply: ["", ", charge", ", secteur"],
            mute: "Couper le son",
            unmute: "Rétablir le son",
            heed: "Suivre de nouveau",
            reply: "Répondre…",
            connect: "Connecter",
            stop: "Arrêter",
            new_talk: "Nouvelle discussion",
            forget: "Retirer de la liste",
            call: "Micro",
        }
    } else {
        &Texts {
            color: "Colour picker",
            film: "Record the screen",
            film_sound: "Record with the sound of the PC",
            film_voice: "Record with the sound and the microphone",
            captures: "Captures",
            file: "Choose a program…",
            folder: "Choose a folder…",
            app: "From the Start menu…",
            empty: "Empty this place",
            open: "Open",
            copied: "Copied",
            saved: "Saved",
            not_opened: "Could not open",
            not_saved: "Not saved",
            on_off: ["Off", "On"],
            sound: ["Muted", "On"],
            silence: "Sound",
            battery: "Battery",
            supply: ["", ", charging", ", mains"],
            mute: "Mute the sound",
            unmute: "Unmute the sound",
            heed: "Heed again",
            reply: "Answer…",
            connect: "Connect",
            stop: "Stop",
            new_talk: "New discussion",
            forget: "Remove from the list",
            call: "Mic",
        }
    }
}

/// What must end well even when Windows closes the session: microphones and sound put back, film
/// finished, frames no longer counted.
struct Vital {
    calls: Calls,
    /// `None` while the user does not want them.
    apps: Option<CallApps>,
    capture: Option<Capture>,
    extras: Extras,
}

thread_local! {
    static VITAL: RefCell<Option<Vital>> = const { RefCell::new(None) };
}

/// Waits until the microphones are back and the film is saved.
pub fn end() {
    // The session can end while a call made with it borrowed waits: a panic would restore nothing.
    let vital = VITAL.with(|v| v.try_borrow_mut().ok()?.take());
    drop(vital);
}

fn vital<T>(f: impl FnOnce(&mut Vital) -> T) -> Option<T> {
    VITAL.with_borrow_mut(|v| v.as_mut().map(f))
}

pub struct Hub {
    french: bool,
    t: &'static Texts,
    tell: Arc<dyn Fn(News) + Send + Sync>,
    /// Only while its tab is open: it watches the radios.
    controls: Option<Controls>,
    expanded: Option<Group>,
    camera: Option<Camera>,
    hotkeys: Option<Hotkeys>,
    /// What `enable` was last asked.
    enabled: Option<(bool, bool, bool)>,
    chat_key: Option<String>,
    launcher: Launcher,
    local: Option<Local>,
    tiles: Arc<Mutex<Tiles>>,
    agents: Arc<Mutex<Agents>>,
    claude_app: Option<ClaudeApp>,
    runner: Runner,
    chat: Option<Chat>,
    muted: Option<bool>,
    alert: Option<Alert>,
    /// What was said of each agent that stopped, to announce only changes.
    stopped: Vec<(String, String, agents::State)>,
    /// The agent the user chose to see, and the number of the newest question by then.
    chosen: Option<(String, String, Option<u64>)>,
    /// Number of the last question the island opened on.
    asked: Option<u64>,
    /// The home shows whether Windows is quiet, which `controls` knows.
    pub home_quiet: bool,
}

impl Hub {
    pub fn start(french: bool, tell: impl Fn(News) + Send + Sync + 'static) -> Hub {
        let tell: Arc<dyn Fn(News) + Send + Sync> = Arc::new(tell);
        let changed = || {
            let tell = tell.clone();
            move || tell(News::Changed)
        };
        let calls = Calls::start(changed());
        let shot = tell.clone();
        let capture = Capture::start(move |e| shot(News::Capture(e)));
        VITAL.set(Some(Vital {
            calls,
            apps: None,
            capture,
            extras: Extras::start(french, tell.clone()),
        }));
        let press = tell.clone();
        let hotkeys = Hotkeys::start(move |action| press(News::Press(action)));
        Hub {
            french,
            t: texts(french),
            controls: None,
            expanded: None,
            camera: None,
            hotkeys,
            enabled: None,
            chat_key: None,
            launcher: Launcher::load(),
            local: None,
            tiles: Default::default(),
            agents: Default::default(),
            claude_app: None,
            runner: Default::default(),
            chat: None,
            muted: None,
            alert: None,
            stopped: vec![],
            chosen: None,
            asked: None,
            home_quiet: false,
            tell,
        }
    }

    /// Starts or stops what the user turns on.
    pub fn enable(&mut self, scripts: bool, agents: bool, chat: bool, key: &Option<String>) {
        if self.chat_key != *key {
            self.chat_key = key.clone();
            // Started again below, with the new key.
            self.chat = None;
            self.enabled = None;
        }
        if self.enabled.replace((scripts, agents, chat)) == Some((scripts, agents, chat)) {
            return;
        }
        self.local = None;
        // Nothing would ever clear what the closed island shows of them.
        if !scripts {
            self.tiles = Default::default();
        }
        if !agents {
            // It writes in the list that goes away.
            self.claude_app = None;
            self.agents = Default::default();
        }
        if scripts || agents {
            let tell = self.tell.clone();
            let tiles = scripts.then(|| self.tiles.clone());
            let agents = agents.then(|| self.agents.clone());
            self.local = store::path("local.json").and_then(|file| {
                Local::start(file, tiles, agents, move |_| tell(News::Changed))
                    .inspect_err(|e| crate::log(&format!("scripts: {e}")))
                    .ok()
            });
        }
        if !chat {
            self.chat = None;
        } else if self.chat.is_none() {
            let tell = self.tell.clone();
            let closed = move || tell(News::ChatClosed);
            self.chat = Some(Chat::start(
                self.french,
                key.clone(),
                store::path("chat.json"),
                closed,
            ));
        }
    }

    /// Follows the sessions of the cloud in Claude Desktop, or not. After `enable`.
    pub fn enable_cloud(&mut self, on: bool) {
        if !on {
            self.claude_app = None;
            self.agents.lock().unwrap().forget_cloud();
        } else if self.claude_app.is_none() {
            let tell = self.tell.clone();
            let changed = move || tell(News::Changed);
            self.claude_app = Some(ClaudeApp::start(self.agents.clone(), changed));
        }
    }

    /// Shows the calls of the apps of the PC, or not.
    pub fn enable_calls(&self, on: bool) {
        vital(|v| {
            if !on {
                v.apps = None;
            } else if v.apps.is_none() {
                let tell = self.tell.clone();
                v.apps = Some(CallApps::start(self.french, move |news| {
                    tell(match news {
                        call_apps::News::Changed => News::Changed,
                        call_apps::News::Say(text) => News::Say(text),
                        call_apps::News::Mic => News::Press("mute-mic"),
                    })
                }));
            }
        });
    }

    fn call_state(&self) -> call_apps::State {
        vital(|v| v.apps.as_ref().map(CallApps::state))
            .flatten()
            .unwrap_or_default()
    }

    /// Whether a call rings, and whether one goes on.
    pub fn in_call(&self) -> (bool, bool) {
        let state = self.call_state();
        (state.ring.is_some(), state.live.is_some())
    }

    /// Whether `call_pane` with the call going on is on the screen.
    pub fn see_call(&self, seen: bool) {
        vital(|v| v.apps.as_ref().map(|a| a.set_seen(seen)));
    }

    /// The call that rings, or else, if `live`, the one going on.
    pub fn call_pane(&self, live: bool) -> Option<Pane> {
        let french = self.french;
        let state = self.call_state();
        if let Some(ring) = state.ring {
            return Some(Pane::Ring(RingView { french, ring }));
        }
        let call = state.live.filter(|_| live)?;
        Some(Pane::InCall(InCallView {
            french,
            time: calls::clock(call.since.elapsed()),
            cut: vital(|v| v.calls.state().muted).flatten(),
            call,
        }))
    }

    /// What the closed island shows of a call: its app, a name, its time.
    pub fn closed_call(&self) -> Option<(&'static call_apps::App, String, String)> {
        let state = self.call_state();
        if let Some(r) = state.ring {
            let t = call_apps::texts(self.french);
            let who = Some(r.caller).filter(|c| !c.is_empty());
            return Some((r.app, who.unwrap_or(t.incoming.into()), String::new()));
        }
        let live = state.live?;
        let other = vital(|v| {
            v.capture.as_ref().is_some_and(|c| c.filming().is_some()) || v.extras.status().is_some()
        });
        let time = calls::clock(live.since.elapsed());
        let who = Some(live.caller).filter(|c| !c.is_empty());
        let who = who.unwrap_or(call_apps::texts(self.french).live.into());
        (other == Some(false)).then_some((live.app, who, time))
    }

    /// The tab the open island shows, `None` when it is closed.
    pub fn show(&mut self, tab: Option<Tab>) {
        let home = tab == Some(Tab::Board) && self.home_quiet;
        if !home && !matches!(tab, Some(Tab::Controls | Tab::Calls)) {
            self.controls = None;
        } else if self.controls.is_none() {
            let tell = self.tell.clone();
            self.controls = Some(Controls::open(move || tell(News::Changed)));
        }
        if tab != Some(Tab::Calls) {
            vital(|v| v.calls.test_mic(false));
        }
        if tab.is_none() {
            self.chosen = None;
            self.expanded = None;
            vital(|v| v.extras.fold());
        }
    }

    pub fn sites_view(&self, first: usize) -> SitesView {
        let sites = vital(|v| v.extras.sites()).flatten();
        SitesView {
            french: self.french,
            on: sites.is_some(),
            sites: sites.unwrap_or_default(),
            first,
        }
    }

    pub fn phone_view(&self) -> PhoneView {
        let devices = vital(|v| v.extras.devices()).flatten();
        PhoneView {
            french: self.french,
            on: devices.is_some(),
            devices: devices.unwrap_or_default(),
        }
    }

    pub fn calls_view(&self, open: Option<Side>, levels: &Levels) -> CallsView {
        let sounds = self.controls_state();
        let state = vital(|v| v.calls.state()).unwrap_or_default();
        let calls = state.calls.iter().map(|call| {
            let time = calls::clock(call.since.elapsed());
            format!("{} · {time}", logic::one_line(&call.app))
        });
        let calls: Vec<_> = calls.collect();
        CallsView {
            french: self.french,
            muted: state.muted,
            call: (!calls.is_empty()).then(|| calls.join(", ")),
            outputs: sounds.outputs,
            inputs: sounds.inputs,
            open,
            volume: levels.state.lock().unwrap().volume,
            level: state.level,
            test_failed: state.test_failed,
            camera: self.camera.as_ref().is_some_and(Camera::is_open),
        }
    }

    /// The mode of Windows that keeps the notifications silent, once known.
    pub fn quiet(&self) -> Option<bool> {
        self.controls_state().quiet
    }

    /// Every microphone is off. `None` without any.
    pub fn mic_off(&self) -> Option<bool> {
        vital(|v| v.calls.state())?.muted
    }

    /// For the home: how many agents work, then the folder and the state of the one that waits
    /// for the user, or of the first.
    pub fn agents_glance(&self) -> Option<(usize, String, String)> {
        let all = self.agents.lock().unwrap();
        let list = all.list();
        let waits = list.iter().find(|a| a.state == agents::State::Waiting);
        let a = waits.or(list.first())?;
        let work = list.iter().filter(|a| a.state == agents::State::Running);
        let state = format!("{} · {}", a.name(), a.state.label(self.french));
        let folder = Some(a.folder_name()).filter(|f| !f.is_empty());
        Some((work.count(), folder.unwrap_or(a.name()).into(), state))
    }

    pub fn agenda_changed(&self) {
        vital(|v| v.extras.agenda_changed());
    }

    pub fn volume_changed(&self) {
        vital(|v| v.extras.volume_changed());
    }

    pub fn set_track(&self, track: Option<&Track>) {
        vital(|v| v.extras.set_track(track));
    }

    pub fn set_still(&self, still: bool) {
        vital(|v| v.extras.set_still(still));
    }

    /// See `crate::ambience`.
    pub fn ambience_changed(&self) {
        vital(|v| v.extras.ambience_changed());
    }

    pub fn set_badges(&self, badges: impl FnOnce() -> Vec<(String, u32)>) {
        vital(|v| v.extras.set_badges(badges));
    }

    pub fn set_uses(&self, uses: &[Use]) {
        vital(|v| v.calls.set_uses(uses));
    }

    /// What deserves a message since the last call, and whether the user is asked something: it
    /// takes longer to read.
    pub fn announce(&mut self) -> Option<(String, bool)> {
        let c = calls::texts(self.french);
        let state = vital(|v| v.calls.state())?;
        vital(|v| v.apps.as_ref().map(|a| a.set_calls(&state.calls)));
        let (muted, alert) = (state.muted, state.alert);
        let was = std::mem::replace(&mut self.muted, muted);
        let warned = std::mem::replace(&mut self.alert, alert);
        let stopped: Vec<_> = (self.agents.lock().unwrap().list().iter())
            .filter(|a| a.state != agents::State::Running)
            .map(|a| (a.agent.clone(), a.id.clone(), a.state))
            .collect();
        let before = std::mem::replace(&mut self.stopped, stopped);
        if alert.is_some() && alert != warned {
            let text = match alert? {
                Alert::Speaking => c.speaking,
                Alert::Listening => c.listening,
            };
            return Some((text.into(), false));
        }
        if let (Some(was), Some(now)) = (was, muted)
            && was != now
        {
            return Some((if now { c.muted } else { c.live }.into(), false));
        }
        let new = self.stopped.iter().find(|w| !before.contains(w))?;
        let list = self.agents.lock().unwrap();
        let a = list
            .list()
            .iter()
            .find(|a| (&a.agent, &a.id) == (&new.0, &new.1))?;
        Some((list.news(a, self.french), a.state == agents::State::Waiting))
    }

    /// See `Agents::claude_asks`.
    pub fn claude_asks(&self) -> Option<String> {
        self.agents.lock().unwrap().claude_asks(self.french)
    }

    /// Shown in the closed island in place of the time: a film, a call, a tile of a script.
    pub fn status(&self) -> Option<String> {
        if let Some((_, name, time)) = self.closed_call() {
            return Some(format!("{name} {time}"));
        }
        let (film, call, obs) = vital(|v| {
            let film = v.capture.as_ref().and_then(Capture::filming);
            let call = v.calls.state().calls.into_iter().next();
            (film, call, v.extras.status())
        })?;
        if let Some(time) = film {
            return Some(format!("REC {}", calls::clock(time)));
        }
        if obs.is_some() {
            return obs;
        }
        if let Some(call) = call {
            let time = calls::clock(call.since.elapsed());
            return Some(format!("{} {time}", self.t.call));
        }
        let tiles = self.tiles.lock().unwrap();
        let tile = tiles.list().first()?;
        Some(match tile.progress {
            Some(p) => format!("{} {p} %", tile.text),
            None => tile.text.clone(),
        })
    }

    pub fn next_event(&self) -> Option<String> {
        vital(|v| v.extras.next_event()).flatten()
    }

    /// When the drawing has to change by itself.
    pub fn next(&self) -> Option<Duration> {
        let counts = vital(|v| {
            v.capture.as_ref().is_some_and(|c| c.filming().is_some())
                || !v.calls.state().calls.is_empty()
                || v.extras.counts()
        });
        let second = (counts == Some(true)).then_some(Duration::from_secs(1));
        // On each second of the call: a pause of one second would drift, then skip some.
        let call = self.call_state().live.map(|l| {
            Duration::from_secs(1) - Duration::from_nanos(l.since.elapsed().subsec_nanos().into())
        });
        let tiles = self.tiles.lock().unwrap().expire(Instant::now());
        [second, call, tiles].into_iter().flatten().min()
    }

    pub fn filming(&self) -> bool {
        vital(|v| v.capture.as_ref().is_some_and(|c| c.filming().is_some())) == Some(true)
    }

    pub fn items(&self, tab: Tab, levels: &Levels) -> Vec<Item> {
        match tab {
            Tab::Day => vital(|v| v.extras.day_items()).unwrap_or_default(),
            Tab::Controls => self.control_items(levels),
            Tab::Tools => self.tool_items(),
            Tab::Agents => self.agent_items(),
            _ => vec![],
        }
    }

    fn controls_state(&self) -> controls::State {
        let controls = self.controls.as_ref();
        controls.map(Controls::state).unwrap_or_default()
    }

    /// The list the controls show in place of their tiles.
    fn unfolded(&self) -> Option<Group> {
        self.expanded.filter(|g| *g != Group::Captures)
    }

    pub fn is_unfolded(&self) -> bool {
        self.unfolded().is_some()
    }

    /// The upright bars of the controls, 0 to 1.
    pub fn gauges(&self, levels: &Levels) -> Vec<(Act, f32)> {
        let state = levels.state.lock().unwrap();
        let part = |p: u8| f32::from(p.min(100)) / 100.0;
        let light = state.brightness.map(|b| (Act::Brightness, part(b)));
        let sound = state.volume.map(|v| (Act::Volume, part(v.percent)));
        light.into_iter().chain(sound).collect()
    }

    /// The modes of power, each with its name and whether it is the one in use.
    pub fn powers(&self) -> Option<[(Power, &'static str, bool); logic::POWER]> {
        let c = controls::texts(self.french);
        let now = self.controls_state().power?;
        let modes = [
            (Power::Efficiency, c.efficiency),
            (Power::Balanced, c.balanced),
            (Power::Performance, c.performance),
        ];
        Some(modes.map(|(mode, name)| (mode, name, mode == now)))
    }

    fn control_items(&self, levels: &Levels) -> Vec<Item> {
        let (t, c) = (self.t, controls::texts(self.french));
        let s = self.controls_state();
        if let Some(g) = self.unfolded() {
            return self.group_items(g, s);
        }
        let level = levels.state.lock().unwrap().clone();
        let state = |on: bool| t.on_off[usize::from(on)];
        let holds = |item: Item, group, list: bool| Item {
            group: list.then_some(group),
            ..item
        };
        let mut items = vec![];
        if let Some(on) = s.wifi {
            let name = s.networks.iter().find(|n| on && s.nearby && n.connected);
            let name = name.map_or(state(on), |n| &n.name);
            let icon = if on { icons::WIFI } else { icons::WIFI_OFF };
            let list = on && !s.networks.is_empty();
            let item = tile(icon, c.wifi, name, on, Act::Wifi(!on));
            items.push(holds(item, Group::Networks, list));
        }
        if let Some(on) = s.bluetooth {
            let name = s.paired.iter().find(|p| on && p.connected);
            let name = name.map_or(state(on), |p| &p.name);
            let item = tile(icons::BLUETOOTH, c.bluetooth, name, on, Act::Bluetooth(!on));
            items.push(holds(item, Group::Paired, on && !s.paired.is_empty()));
        }
        if let Some(n) = s.night {
            let item = tile(icons::MOON, c.night, state(n.on), n.on, Act::Night(!n.on));
            items.push(holds(item, Group::Night, n.on && n.strength.is_some()));
        }
        if let Some(on) = s.quiet {
            let icon = if on { icons::BELL_OFF } else { icons::BELL };
            items.push(tile(icon, c.quiet, state(on), on, Act::Quiet(!on)));
        }
        if let Some(v) = level.volume {
            let icon = if v.muted {
                icons::VOLUME_X
            } else {
                icons::VOLUME_2
            };
            let sub = t.sound[usize::from(!v.muted)];
            items.push(tile(
                icon,
                t.silence,
                sub,
                v.muted,
                Act::MuteSound(!v.muted),
            ));
        }
        if let Some(b) = level.battery {
            let (icon, sub) = match (b.charging, b.plugged, b.percent) {
                (true, ..) => (icons::BATTERY_CHARGING, t.supply[1]),
                (_, true, _) => (icons::BATTERY_FULL, t.supply[2]),
                (.., ..=20) => (icons::BATTERY_LOW, t.supply[0]),
                (.., ..=70) => (icons::BATTERY_MEDIUM, t.supply[0]),
                _ => (icons::BATTERY_FULL, t.supply[0]),
            };
            let sub = format!("{} %{sub}", b.percent);
            items.push(tile(icon, t.battery, sub, false, Act::Nothing));
        }
        items
    }

    /// What a tile holds, under a line that folds it.
    fn group_items(&self, group: Group, s: controls::State) -> Vec<Item> {
        let c = controls::texts(self.french);
        let title = match group {
            Group::Networks => c.networks,
            Group::Paired => c.bluetooth,
            Group::Night => c.night,
            Group::Captures => self.t.captures,
        };
        let mut items = vec![Item {
            icon: icons::CHEVRON_LEFT,
            ..line(title, Act::Expand(group))
        }];
        match group {
            Group::Networks => {
                if let Some(a) = &s.attempt {
                    let state = if a.failed { c.failed } else { c.connecting };
                    items.push(note(format!("{} : {state}", a.name)));
                }
                items.extend(s.networks.iter().map(|n| {
                    let signal = n.signal.map(|p| format!(" ({p} %)")).unwrap_or_default();
                    let act = Act::Network(n.name.clone());
                    // Without the location, which one is connected is not known.
                    let on = s.nearby && n.connected;
                    switch(&format!("{}{signal}", n.name), on, act)
                }));
                if s.location_refused {
                    items.push(note(c.location));
                } else if !s.nearby {
                    items.push(line(c.find, Act::FindNetworks));
                }
            }
            Group::Paired => items.extend(s.paired.iter().map(|p| Item {
                marked: p.connected,
                bright: p.connected,
                icon: icons::BLUETOOTH,
                ..note(&*p.name)
            })),
            Group::Night => {
                let strength = s.night.and_then(|n| n.strength);
                items.extend(strength.map(|p| bar(c.strength, p, Act::Strength)));
            }
            Group::Captures => {}
        }
        items
    }

    /// What the large buttons of the tools do. `None` where Windows cannot capture.
    pub fn quick(&self, i: usize) -> Option<Act> {
        vital(|v| v.capture.is_some()).filter(|ready| *ready)?;
        Some(match i {
            0 => Act::Screenshot,
            1 => Act::Snip,
            _ => Act::Film(false, false),
        })
    }

    /// How long the film has lasted.
    pub fn film_time(&self) -> Option<String> {
        let time = vital(|v| v.capture.as_ref().and_then(Capture::filming)).flatten()?;
        Some(calls::clock(time))
    }

    pub fn slots(&self) -> [Option<Slot>; launcher::SLOTS] {
        self.launcher.slots()
    }

    /// What a click on a place of the launcher does.
    pub fn slot(&self, i: usize) -> Act {
        match self.launcher.slots().get(i) {
            Some(Some(_)) => Act::Open(i),
            _ => Act::PickApp(i),
        }
    }

    /// The buttons under the launcher. The last two unfold their list among `tool_items`.
    pub fn tools(&self) -> Vec<Item> {
        let t = self.t;
        let mut items = vec![];
        let capture = vital(|v| v.capture.as_ref().map(Capture::history)).flatten();
        if let Some(history) = capture {
            items.push(line(t.color, Act::Color));
            if !history.is_empty() {
                let open = self.expanded == Some(Group::Captures);
                items.push(switch(t.captures, open, Act::Expand(Group::Captures)));
            }
        }
        items.extend(vital(|v| v.extras.widgets_button()));
        items
    }

    fn tool_items(&self) -> Vec<Item> {
        let mut items = vec![];
        if self.expanded == Some(Group::Captures) {
            let history = vital(|v| v.capture.as_ref().map(Capture::history)).flatten();
            items.extend(history.unwrap_or_default().into_iter().map(|h| {
                let name = h.file_name().unwrap_or_default().to_string_lossy();
                line(format!("    {name}"), Act::Show(h.clone()))
            }));
        }
        items.extend(vital(|v| v.extras.tool_items()).unwrap_or_default());
        items
    }

    fn agent_items(&self) -> Vec<Item> {
        let mut items: Vec<Item> = (self.tiles.lock().unwrap().list().iter())
            .map(|t| Item {
                level: t.progress.map(|p| f32::from(p) / 100.0),
                ..line(logic::one_line(&t.text), Act::ClearTile(t.id.clone()))
            })
            .collect();
        if self.links().is_empty() && self.agents.lock().unwrap().list().is_empty() {
            for (name, agent) in [("Claude Code", "claude"), ("Codex", "codex")] {
                let text = format!("{} {name}", self.t.connect);
                items.push(line(text, Act::Connect(agent)));
            }
        }
        items
    }

    /// What a right click on a line offers.
    pub fn menu(&self, act: &Act) -> Vec<(String, Act)> {
        let t = self.t;
        let own = |text: &str, act| (text.to_string(), act);
        match act {
            Act::Open(i) => vec![
                own(t.open, Act::Open(*i)),
                own(t.app, Act::PickApp(*i)),
                own(t.file, Act::Choose(*i, false)),
                own(t.folder, Act::Choose(*i, true)),
                own(t.empty, Act::Empty(*i)),
            ],
            Act::PickApp(i) => vec![
                own(t.app, Act::PickApp(*i)),
                own(t.file, Act::Choose(*i, false)),
                own(t.folder, Act::Choose(*i, true)),
            ],
            Act::Film(..) if !self.filming() => vec![
                own(t.film, Act::Film(false, false)),
                own(t.film_sound, Act::Film(true, false)),
                own(t.film_voice, Act::Film(true, true)),
            ],
            Act::Agent(agent, id) if agent == agents::CLOUD => vec![
                own(t.open, Act::Show(claude_app::link(id).into())),
                own(t.forget, Act::Forget(agent.clone(), id.clone())),
            ],
            Act::Agent(agent, id) => {
                let (name, id) = (agent.clone(), id.clone());
                let agent = self.agent(agent, &id);
                let mut all = vec![];
                // While its window is open, only that window can answer.
                if agent.as_ref().is_some_and(|a| !a.open) {
                    all.push(own(t.reply, Act::Reply(name.clone(), id.clone())));
                }
                let folder = agent.map(|a| a.folder).unwrap_or_default();
                all.extend([
                    own(t.new_talk, Act::NewTalk(name.clone(), folder)),
                    own(t.stop, Act::StopAgent(name.clone(), id.clone())),
                    own(t.forget, Act::Forget(name, id)),
                ]);
                all
            }
            Act::Volume => vec![
                own(t.mute, Act::MuteSound(true)),
                own(t.unmute, Act::MuteSound(false)),
            ],
            Act::Mic => vital(|v| {
                let ignore = calls::texts(self.french).ignore;
                let calls = v
                    .calls
                    .state()
                    .calls
                    .into_iter()
                    .map(|c| (ignore, c.app, true));
                let ignored = v.calls.ignored().into_iter().map(|a| (t.heed, a, false));
                let apps = calls.chain(ignored);
                apps.map(|(text, app, on)| (format!("{text} : {app}"), Act::Ignore(app, on)))
                    .collect()
            })
            .unwrap_or_default(),
            Act::Extra(what) => vital(|v| v.extras.menu(what)).unwrap_or_default(),
            _ => vec![],
        }
    }

    /// Names of the agents that are connected and followed.
    fn links(&self) -> Vec<&'static str> {
        let follows = self.enabled.is_some_and(|e| e.1);
        let all = [
            ("Claude", agents::connected()),
            ("Codex", agents::codex_connected()),
        ];
        let all = all.into_iter().filter(|a| follows && a.1);
        all.map(|a| a.0).collect()
    }

    /// `None` until an agent is connected or speaks: the tab is then the list of `agent_items`.
    pub fn agents_view(&self, first: usize, still: bool) -> Option<Box<AgentsView>> {
        static START: LazyLock<Instant> = LazyLock::new(Instant::now);
        let all = self.agents.lock().unwrap();
        let list = all.in_order();
        let links = self.links();
        if links.is_empty() && list.is_empty() {
            return None;
        }
        let asks = |a: &Agent| all.question(&a.agent, &a.id).is_some();
        // A question that came since goes before the choice, unless it is one too.
        let chosen = |a: &&&Agent| {
            let chosen = self.chosen.as_ref();
            chosen.is_some_and(|(agent, id, newest)| {
                (agent, id) == (&a.agent, &a.id) && (asks(a) || all.newest() <= *newest)
            })
        };
        let shown = list.iter().find(chosen).or(list.first());
        let shown = shown.map(|a| Agent::clone(a));
        let question = shown.as_ref().and_then(|a| all.question(&a.agent, &a.id));
        let question = question.map(|q| Asked {
            number: q.number,
            tool: q.tool.clone(),
            lines: q.lines.clone(),
            whole: q.whole,
            choice: q.choices.get(q.at).cloned(),
            picked: q.picks.get(q.at).cloned().unwrap_or_default(),
            at: q.at,
            count: q.choices.len(),
        });
        let chip = |a: &Agent| Chip {
            text: Some(a.folder_name())
                .filter(|f| !f.is_empty())
                .unwrap_or(a.name())
                .into(),
            state: Some(a.state),
            shown: (shown.as_ref()).is_some_and(|s| (&a.agent, &a.id) == (&s.agent, &s.id)),
            act: Act::Agent(a.agent.clone(), a.id.clone()),
        };
        let tiles = self.tiles.lock().unwrap();
        let tile = |t: &Tile| Chip {
            text: match t.progress {
                Some(p) => format!("{p} % {}", t.text),
                None => t.text.clone(),
            },
            state: None,
            shown: false,
            act: Act::ClearTile(t.id.clone()),
        };
        let chips = list
            .iter()
            .map(|a| chip(a))
            .chain(tiles.list().iter().map(tile));
        let heard = all.heard().unwrap_or(*START);
        Some(Box::new(AgentsView {
            french: self.french,
            links,
            mood: Mood::of(shown.as_ref().map(|a| a.state), heard.elapsed()),
            time: (!still).then(|| START.elapsed().as_secs_f64()),
            at: Instant::now(),
            chips: chips.collect(),
            first,
            question,
            shown,
        }))
    }

    /// A question came since the last call: the island opens on it, once.
    pub fn newly_asked(&mut self) -> bool {
        let newest = self.agents.lock().unwrap().newest();
        let new = newest > self.asked;
        self.asked = newest.max(self.asked);
        new
    }

    fn agent(&self, agent: &str, id: &str) -> Option<Agent> {
        let list = self.agents.lock().unwrap();
        let mut list = list.list().iter();
        list.find(|a| a.agent == agent && a.id == id).cloned()
    }

    /// What a shortcut does.
    pub fn press(&self, action: &str) -> Act {
        match action {
            "mute-mic" => Act::Mic,
            "pick-color" => Act::Color,
            "screenshot" => Act::Screenshot,
            "snip" => Act::Snip,
            "record" => Act::Film(false, false),
            "paste" => Act::Paste,
            _ => (action.strip_prefix("app-"))
                .and_then(|n| n.parse::<usize>().ok()?.checked_sub(1))
                .map_or(Act::Nothing, Act::Open),
        }
    }

    /// `at` is how far along the line the click was, 0 to 1. Returns what to tell the user.
    pub fn act(&mut self, act: Act, at: f32, levels: &Levels) -> Option<String> {
        let t = self.t;
        let percent = (at.clamp(0.0, 1.0) * 100.0).round() as u8;
        let say = {
            let tell = self.tell.clone();
            move |text: String| tell(News::Say(text))
        };
        match act {
            Act::Nothing => {}
            Act::Agent(agent, id) => {
                let newest = self.agents.lock().unwrap().newest();
                self.chosen = Some((agent, id, newest));
            }
            Act::Answer(number, allow) => {
                let mut agents = self.agents.lock().unwrap();
                agents.answer(number, allow, Instant::now());
            }
            Act::Pick(number, pick) => {
                let mut agents = self.agents.lock().unwrap();
                agents.pick(number, pick, Instant::now());
            }
            Act::Expand(g) => self.expanded = (self.expanded != Some(g)).then_some(g),
            Act::Mic => {
                vital(|v| v.calls.toggle_mic());
            }
            Act::Volume => levels.set_volume(percent),
            Act::MuteSound(muted) => levels.set_muted(muted),
            Act::Ignore(app, on) => {
                vital(|v| v.calls.ignore(&app, on));
            }
            Act::Brightness => levels.set_brightness(percent),
            Act::TestMic(on) => {
                vital(|v| v.calls.test_mic(on));
            }
            Act::Call(call_apps::Do::Mute) => {
                vital(|v| {
                    let app = v.apps.as_ref()?;
                    let muted = app.state().live?.muted;
                    let (all, own) = call_apps::mute_steps(v.calls.state().muted, muted);
                    if all {
                        v.calls.toggle_mic();
                    }
                    if own {
                        app.act(call_apps::Do::Mute);
                    }
                    Some(())
                });
            }
            Act::Call(what) => {
                vital(|v| v.apps.as_ref().map(|a| a.act(what)));
            }
            Act::Chime => calls::play_chime(),
            Act::Camera => {
                let open = self.camera.take().is_some_and(|c| c.is_open());
                if !open {
                    self.camera = Some(Camera::open(40, 80, self.french));
                }
            }
            Act::Screenshot => {
                vital(|v| v.capture.as_ref().map(Capture::screen));
            }
            Act::Snip => {
                vital(|v| v.capture.as_ref().map(Capture::snip));
            }
            Act::Color => {
                vital(|v| v.capture.as_ref().map(Capture::pick_color));
            }
            Act::Film(pc, microphone) => {
                vital(|v| {
                    let c = v.capture.as_mut()?;
                    if c.filming().is_some() {
                        c.stop_film();
                    } else {
                        c.film(Sound { pc, microphone });
                    }
                    Some(())
                });
            }
            Act::Open(i) => self.launcher.open(i, move |done| {
                if let Err(e) = done {
                    crate::log(&format!("launcher: {}", e.code()));
                    say(t.not_opened.into());
                }
            }),
            Act::Choose(i, folder) => {
                let tell = self.tell.clone();
                launcher::browse(folder, self.french, move |slot| {
                    if let Some(slot) = slot {
                        tell(News::Place(i, slot));
                    }
                });
            }
            Act::PickApp(i) => {
                let tell = self.tell.clone();
                launcher::list_apps(move |apps| {
                    // Without them, a file can still be chosen.
                    let apps = apps.inspect_err(|e| crate::log(&format!("apps: {e}")));
                    tell(News::Apps(i, apps.unwrap_or_default()));
                });
            }
            Act::Empty(i) => return self.place(i, None),
            Act::Show(path) => crate::app::open(path.as_os_str()),
            Act::NewTalk(agent, folder) => {
                if let Err(e) = agents::open_new(&agent, &folder, "") {
                    return Some(e.label(self.french).into());
                }
            }
            Act::StopAgent(agent, id) => {
                let (list, french) = (self.agents.clone(), self.french);
                let tell = self.tell.clone();
                self.runner
                    .stop(&self.agent(&agent, &id)?, move |done| match done {
                        Ok(()) => {
                            list.lock().unwrap().remove(&agent, &id);
                            tell(News::Changed);
                        }
                        Err(e) => say(e.label(french).into()),
                    });
            }
            Act::Reply(agent, id) => {
                let (agent, runner) = (self.agent(&agent, &id)?, self.runner.clone());
                let french = self.french;
                prompt::open(prompt::Kind::Reply, french, move |form| {
                    let say = say.clone();
                    let sent = runner.reply(&agent, &form.text, move |good| {
                        if !good {
                            say(agents::Refused::Failed.label(french).into());
                        }
                    });
                    sent.map_err(|e| e.label(french))
                });
            }
            Act::Forget(agent, id) => self.agents.lock().unwrap().remove(&agent, &id),
            Act::ClearTile(id) => self.tiles.lock().unwrap().clear(&id),
            // The clipboard and the settings belong to the island.
            Act::Connect(_) | Act::CopyText(_) | Act::Paste => {}
            Act::Extra(what) => return vital(|v| v.extras.act(what)).flatten(),
            act => self.control(act, percent),
        }
        None
    }

    fn control(&self, act: Act, percent: u8) {
        let Some(c) = &self.controls else {
            return;
        };
        match act {
            Act::Wifi(on) => c.set_wifi(on),
            Act::Network(name) => c.connect(&name),
            Act::FindNetworks => c.find_networks(),
            Act::Bluetooth(on) => c.set_bluetooth(on),
            Act::Night(on) => c.set_night(on),
            Act::Strength => c.set_night_strength(percent),
            Act::Quiet(on) => c.set_quiet(on),
            Act::Power(mode) => c.set_power(mode),
            Act::Device(id) => c.set_default(&id),
            _ => {}
        }
    }

    pub fn place(&self, i: usize, slot: Option<Slot>) -> Option<String> {
        let failed = self.launcher.set(i, slot).err()?;
        crate::log(&format!("launcher: {failed}"));
        Some(self.t.not_saved.into())
    }

    /// Files can be sent to the phone.
    pub fn phone_on(&self) -> bool {
        vital(|v| v.extras.phone_on()) == Some(true)
    }

    pub fn send_to_phone(&self, path: PathBuf) {
        vital(|v| v.extras.send_to_phone(path));
    }

    /// What to say of what the phone did.
    pub fn phoned(&self, event: phone::Event) -> Option<String> {
        vital(|v| v.extras.phoned(event))
    }

    /// What the settings window shows of the modules.
    pub fn sections(&self) -> Vec<Section> {
        let mut all = vital(|v| v.extras.sections()).unwrap_or_default();
        let bindings = self.hotkeys.as_ref().map(Hotkeys::bindings);
        all.extend(describe(self.french, &bindings.unwrap_or_default()));
        all
    }

    /// `None` when the setting is not one of the modules, else what went wrong with it.
    pub fn change(&mut self, change: &Change) -> Option<Option<String>> {
        let Some(action) = change.id.strip_prefix(KEYS) else {
            return vital(|v| v.extras.change(change)).flatten();
        };
        let Json::String(text) = &change.value else {
            return Some(None);
        };
        let shortcut = Shortcut::parse(text);
        if shortcut.is_none() && !text.is_empty() {
            return Some(Some(self.t.not_saved.into()));
        }
        let done = self.hotkeys.as_ref()?.set(action, shortcut);
        Some(done.err().map(|p| p.text(self.french)))
    }

    /// What to say of a capture that ended.
    pub fn captured(&self, event: capture::Event) -> Option<String> {
        match event {
            capture::Event::Saved => Some(self.t.saved.into()),
            capture::Event::Color(code) => Some(format!("{} : {code}", self.t.copied)),
            capture::Event::Cancelled => None,
            capture::Event::Failed(f) => Some(f.text(self.french)),
        }
    }
}

/// The setups of the agents and the shortcuts, for the settings window.
pub fn describe(french: bool, bindings: &[Binding]) -> Vec<Section> {
    let say = |fr: &'static str, en: &'static str| if french { fr } else { en };
    let claude = Row::new(
        CLAUDE,
        say("Connecter Claude", "Connect Claude"),
        Kind::Switch(agents::connected()),
    )
    .help(say(
        "Claude Code et l'onglet Code de Claude Desktop. Ajoute ORBIT à leur fichier settings.json, dont une copie est gardée à côté. L'îlot montre alors ce que Claude fait, et tu peux y accepter ou refuser ce qu'il demande, et répondre à ses questions. Éteindre retire tout. Il faut Claude Code 2.1.335 ou plus récent.",
        "Claude Code and the Code tab of Claude Desktop. Adds ORBIT to their settings.json file, and keeps a copy next to it. The island then shows what Claude does, and lets you allow or refuse what it asks, and answer its questions. Turning this off removes it all. Needs Claude Code 2.1.335 or later.",
    ));
    let limits = Row::new(
        LIMITS,
        say("Limites de Claude", "Claude limits"),
        Kind::Switch(agents::limits_connected()),
    )
    .help(say(
        "Pour voir les pourcentages des 5 heures et de la semaine dans le widget de consommation, avec un abonnement Claude. Ajoute une ligne d'état en bas de Claude Code dans le terminal, qui les affiche aussi. Si tu as déjà la tienne, rien ne change.",
        "To see the percentages of the 5 hours and of the week in the usage widget, with a Claude subscription. Adds a status line at the bottom of Claude Code in the terminal, which shows them too. If you already have your own, nothing changes.",
    ));
    let codex = Row::new(
        CODEX,
        say("Connecter Codex", "Connect Codex"),
        Kind::Switch(agents::codex_connected()),
    )
    .help(say(
        "Ajoute ORBIT au fichier config.toml de Codex, dont une copie est gardée à côté. Tape ensuite /hooks dans Codex pour l'autoriser. L'îlot dit alors quand Codex travaille, attend ton accord ou a fini. Éteindre retire tout.",
        "Adds ORBIT to the config.toml file of Codex, and keeps a copy next to it. Then type /hooks in Codex to trust it. The island then tells when Codex works, waits for your approval or is done. Turning this off removes it all.",
    ));
    let setups = [
        ("Codex (notify)", "codex-notify"),
        ("Antigravity", "antigravity"),
        ("Hermes", "hermes"),
    ];
    let setups = setups.map(|(name, agent)| {
        let kind = Kind::Button {
            label: say("Copier", "Copy").into(),
            confirm: false,
        };
        let help = agents::setup_help(agent, french);
        Row::new(&format!("{SETUP}{agent}"), name, kind).help(help)
    });
    let row = |b: &Binding| {
        let names = ACTIONS.iter().find(|a| a.0 == b.action).map(|a| a.2);
        let name = names.map_or(b.action, |n| n[usize::from(!french)]);
        let keys = b.shortcut.map_or(String::new(), |s| s.to_string());
        let help = match b.action {
            "mute-mic" => say(
                "Dans toutes les apps à la fois. L'îlot te montre s'il est coupé.",
                "In all apps at once. The island shows whether it is muted.",
            ),
            "pick-color" => say(
                "Copie le code de la couleur que tu montres.",
                "Copies the code of the colour you point at.",
            ),
            "screenshot" => say(
                "L'écran où se trouve la souris.",
                "The screen the pointer is on.",
            ),
            "snip" => say("La zone que tu dessines.", "The area you draw."),
            "record" => say(
                "Une fois pour commencer, une fois pour finir.",
                "Once to start, once to end.",
            ),
            "paste" => say(
                "Cherche dans ton historique. Entrée colle là où tu écris.",
                "Searches your history. Enter pastes where you are writing.",
            ),
            _ => say(
                "Ouvre l'app rangée à cette place dans l'onglet Outils.",
                "Opens the app kept at this place in the Tools tab.",
            ),
        };
        let problem = b.problem.as_ref().map(|p| p.text(french));
        Row::new(&format!("{KEYS}{}", b.action), name, Kind::Keys(keys))
            .help(problem.as_deref().unwrap_or(help))
    };
    let (apps, tools): (Vec<_>, Vec<_>) =
        bindings.iter().partition(|b| b.action.starts_with("app-"));
    let hint = Row::new(
        "keys-hint",
        say("Changer un raccourci", "Changing a shortcut"),
        Kind::Info(String::new()),
    )
    .help(say(
        "Clique dessus puis appuie sur les touches. Retour arrière l'enlève. Si rien ne s'inscrit, un autre programme garde cette combinaison pour lui.",
        "Click it then press the keys. Backspace removes it. If nothing shows, another program keeps this combination for itself.",
    ));
    let mut rows = vec![hint];
    rows.extend(tools.into_iter().map(row));
    vec![
        Section::new(
            Page::Agents,
            say("Branchement", "Connection"),
            [claude, codex, limits].into_iter().chain(setups).collect(),
        ),
        Section::new(
            Page::Shortcuts,
            say("Partout dans Windows", "Everywhere in Windows"),
            rows,
        ),
        Section::new(
            Page::Shortcuts,
            say("Lanceur d'apps", "App launcher"),
            apps.into_iter().map(row).collect(),
        ),
    ]
}

/// `--probe-memory`: starts one after the other what the island always starts, and logs what each
/// adds in private memory and in threads. Changes nothing.
pub fn probe_memory() {
    use windows::Win32::System::ProcessStatus::*;
    use windows::Win32::System::Threading::GetCurrentProcess;
    let private = || {
        let mut m = PROCESS_MEMORY_COUNTERS_EX::default();
        let size = size_of_val(&m) as u32;
        let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) };
        m.PrivateUsage as f32 / 1048576.0
    };
    let mut before = private();
    crate::log(&format!("memory: {before:.1} MB at first"));
    let mut step = |name: &str| {
        std::thread::sleep(Duration::from_secs(4));
        let now = private();
        crate::log(&format!("memory: {name} {:+.1} MB", now - before));
        before = now;
    };
    let _calls = Calls::start(|| {});
    step("calls");
    let _capture = Capture::start(|_| {});
    step("capture");
    let _hotkeys = Hotkeys::start(|_| {});
    step("shortcuts");
    let _panel = crate::panel::Panel::new(Default::default());
    step("a window");
    let _extras = Extras::start(false, Arc::new(|_| {}));
    step("extras");
    let _levels = Levels::start(|_| {});
    step("levels");
    let _media = crate::media::Media::start(Default::default(), || {});
    step("media");
}
