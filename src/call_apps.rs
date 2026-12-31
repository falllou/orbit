//! Calls of the apps of the PC (Discord, WhatsApp, Teams…): who calls, who is there, and the
//! buttons to answer, mute, silence and hang up.
//!
//! Windows tells that a window or a notification appears. Then the buttons are looked for as a
//! screen reader does (UI Automation), by their names, and pressed by the same way: no click at a
//! place, no key. An app in a call is one that uses the microphone, as `calls` tells. Its window is
//! read only while the user sees the panel, because reading makes browsers work.
//! The Discord of today is not a browser any more: its microphone was not seen by Windows during a
//! call, and nothing tells that it rings. Its window is asked every two seconds, which costs it
//! about 15 ms, and only while it exists.
//! Its other version is a browser: it is asked when something new shows in it. Minimized, only its
//! title says that a call comes, without a name, and its sound says that a call goes on.
//! Texts of other apps are shown, and decide of nothing else.

use crate::calls::Call;
use crate::widgets::Picture;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[derive(Debug, PartialEq)]
pub struct App {
    names: [&'static str; 2],
    /// As `0xRRGGBB`, behind its initial.
    pub color: u32,
    /// Its programs, its names in the settings of the microphone, and at the top of its
    /// notifications, in lower case.
    known: &'static [&'static str],
    /// Names of its button that hangs up, which mean something else in other apps.
    hang: &'static [&'static str],
}

impl App {
    pub fn name(&self, french: bool) -> &'static str {
        self.names[usize::from(!french)]
    }

    pub fn initial(&self) -> char {
        self.names[0].chars().next().unwrap_or(' ')
    }

    /// `name` is a program without `.exe`, or a name Windows gives it.
    pub fn of(name: &str) -> Option<&'static App> {
        let name = name.trim().to_lowercase();
        APPS.iter().find(|a| a.known.contains(&&*name))
    }
}

const fn app(
    name: &'static str,
    color: u32,
    known: &'static [&'static str],
    hang: &'static [&'static str],
) -> App {
    let names = [name, name];
    App {
        names,
        color,
        known,
        hang,
    }
}

const LEAVE: &[&str] = &["leave", "quitter"];

static APPS: [App; 9] = [
    app(
        "Discord",
        0x5865f2,
        &["discord", "discordptb", "discordcanary"],
        // Not "se déconnecter", which may be to sign out.
        &["disconnect", "déconnecter"],
    ),
    app(
        "WhatsApp",
        0x25d366,
        &[
            "whatsapp",
            "whatsapp.root",
            "whatsappdesktop",
            "whatsapp beta",
        ],
        &[],
    ),
    app(
        "Teams",
        0x5b5fc7,
        &["ms-teams", "msteams", "teams", "microsoft teams"],
        LEAVE,
    ),
    app(
        "Telegram",
        0x2aabee,
        &["telegram", "telegramdesktop", "telegram desktop"],
        LEAVE,
    ),
    app(
        "Zoom",
        0x0b5cff,
        &["zoom", "zoom workplace", "zoom meetings"],
        &["leave", "quitter", "end", "fin"],
    ),
    App {
        names: ["Mobile connecté", "Phone Link"],
        color: 0x0078d4,
        known: &[
            "phoneexperiencehost",
            "yourphone",
            "phone link",
            "mobile connecté",
        ],
        hang: &[],
    },
    app("Slack", 0x611f69, &["slack", "slackdesktop"], LEAVE),
    app("Messenger", 0x0084ff, &["messenger"], &[]),
    app("Signal", 0x3a76f0, &["signal"], LEAVE),
];

/// For what is invented.
pub const FIRST: &App = &APPS[0];

// The names of the buttons, the most precise first. Compared whole, once `plain`.
const ACCEPT: &[&str] = &[
    "accept",
    "accept call",
    "answer",
    "answer call",
    "accept with audio",
    "accept audio call",
    "accept voice call",
    JOIN[0],
    JOIN[1],
    "accept with video",
    "accept video call",
    "accepter",
    "accepter l'appel",
    "décrocher",
    "répondre",
    "répondre à l'appel",
    "accepter avec l'audio",
    "accepter avec audio",
    "accepter l'appel audio",
    "accepter l'appel vocal",
    "rejoindre l'appel",
    "accepter avec la vidéo",
    "accepter avec vidéo",
    "accepter l'appel vidéo",
];
const DECLINE: &[&str] = &[
    "decline",
    "decline call",
    "reject",
    "reject call",
    "refuser",
    "refuser l'appel",
    "rejeter",
    "rejeter l'appel",
];
/// The button of Discord that answers, never about anything else.
const JOIN: [&str; 2] = ["join call", "se joindre à l'appel"];
/// The same in Discord. Elsewhere they are about anything: only beside the words of a call.
const DISMISS: &[&str] = &["dismiss", "ignorer"];
const HANG: &[&str] = &[
    "hang up",
    "end call",
    "leave call",
    "leave huddle",
    "leave meeting",
    "raccrocher",
    "terminer l'appel",
    "mettre fin à l'appel",
    "quitter l'appel",
    "quitter la réunion",
    "quitter l'appel d'équipe",
];
const MUTE: &[&str] = &[
    "mute",
    "mute mic",
    "mute microphone",
    "mute my microphone",
    "mute my audio",
    "turn off microphone",
    "couper le micro",
    "couper le microphone",
    "désactiver le micro",
    "désactiver le microphone",
    "désactiver mon micro",
    "rendre muet",
    "muet",
];
const UNMUTE: &[&str] = &[
    "unmute",
    "unmute mic",
    "unmute microphone",
    "unmute my microphone",
    "unmute my audio",
    "turn on microphone",
    "activer le micro",
    "activer le microphone",
    "activer mon micro",
    "réactiver le micro",
    "réactiver le microphone",
    "réactiver mon micro",
    "rétablir le micro",
];
/// What the apps say of a call that comes.
const INCOMING: &[&str] = &[
    "incoming voice call",
    "incoming video call",
    "incoming audio call",
    "incoming call",
    "is calling you",
    "is calling",
    "appel vocal entrant",
    "appel vidéo entrant",
    "appel audio entrant",
    "appel entrant",
    "vous appelle",
    "t'appelle",
];
/// In the name of a list of the people in a call.
const PEOPLE: &[&str] = &[
    "participant",
    "attendees",
    "in this meeting",
    "in this call",
    "dans cette réunion",
    "dans cet appel",
];
const MOST_PEOPLE: usize = 12;
/// Ids of Discord, the same in every language.
const LEAVE_ID: &str = "rtc-disconnect";
const MUTE_IDS: [&str; 2] = ["microphone-button", "user-panel-mute"];
const DEAFEN_ID: &str = "user-panel-deafen";
/// Its names in the Discord made as a browser, which has no ids.
const DEAFEN: &[&str] = &["deafen", "undeafen", "mettre en sourdine"];
/// Before the number of someone in a call.
const PERSON_ID: &str = "dm-call-avatar-";

/// A name to compare: without its shortcut, as in "Mute (Ctrl+Shift+M)", nor what follows a comma.
fn plain(name: &str) -> String {
    let name = name.split(['(', ',', '\n']).next().unwrap_or_default();
    let name = name.replace(['\u{a0}', '\u{202f}'], " ").replace('’', "'");
    name.trim().to_lowercase()
}

/// What another app wrote, made short and harmless to draw.
fn clean(text: &str, most: usize) -> String {
    // Marks of direction could make a text look like another one.
    let marks = |c: &char| !matches!(c, '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}');
    let text: String = (text.chars().take(4 * most))
        .filter(marks)
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = text.split_whitespace().collect();
    words.join(" ").chars().take(most).collect()
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
enum Is {
    Button,
    /// Of a list.
    Item,
    List,
    Text,
    #[default]
    Other,
}

/// A part of a window, as a screen reader sees it.
#[derive(Clone, Debug, Default)]
struct Node {
    is: Is,
    name: String,
    /// Given by the makers of the app.
    id: String,
    /// Of a button that stays down.
    on: Option<bool>,
    /// Place of what holds it. Only the first has itself.
    parent: usize,
}

/// The button with the first of these names, or with one of these ids.
fn button(nodes: &[Node], names: &[&[&str]], ids: &[&str]) -> Option<usize> {
    let mut all = nodes.iter().enumerate().filter(|(_, n)| n.is == Is::Button);
    if let Some((i, _)) = all.clone().find(|(_, n)| ids.contains(&&*n.id)) {
        return Some(i);
    }
    let rank = |n: &Node| {
        let name = plain(&n.name);
        names.iter().copied().flatten().position(|x| *x == name)
    };
    // Of two equal ones, the first.
    all.by_ref()
        .filter_map(|(i, n)| Some((rank(n)?, i)))
        .min()
        .map(|(_, i)| i)
}

fn accept(nodes: &[Node]) -> Option<usize> {
    button(nodes, &[ACCEPT], &[])
}

fn decline(nodes: &[Node]) -> Option<usize> {
    let of_call = || {
        nodes
            .iter()
            .any(|n| says(&n.name) || JOIN.contains(&&*plain(&n.name)))
    };
    button(nodes, &[DECLINE], &[]).or_else(|| button(nodes, &[DISMISS], &[]).filter(|_| of_call()))
}

fn hang(nodes: &[Node], app: &App) -> Option<usize> {
    button(nodes, &[HANG, app.hang], &["hangup-button", LEAVE_ID])
}

/// The button that mutes, and whether it did. Only beside the one that hangs up: elsewhere,
/// "Mute" is often about the messages of a discussion.
fn mute(nodes: &[Node], app: &App) -> Option<(usize, bool)> {
    hang(nodes, app)?;
    let i = button(nodes, &[MUTE, UNMUTE], &MUTE_IDS)?;
    let undoes = UNMUTE.contains(&&*plain(&nodes[i].name));
    Some((i, undoes || nodes[i].on == Some(true)))
}

/// The button of the app that cuts the sound of the call, and whether it did.
fn deafen(nodes: &[Node]) -> Option<(usize, bool)> {
    let i = button(nodes, &[DEAFEN], &[DEAFEN_ID])?;
    Some((i, nodes[i].on?))
}

/// Whether the page of Discord is in a call: "Disconnect" alone may be about an account.
fn in_call(nodes: &[Node]) -> bool {
    nodes.iter().any(|n| n.id == LEAVE_ID) || mute(nodes, FIRST).is_some()
}

/// In a whole window, the parts of the call that rings: the smallest that say so and hold both
/// buttons. Elsewhere, "Accept" may be about a friend.
fn around(nodes: &[Node]) -> Option<Vec<usize>> {
    let declines = nodes.iter().enumerate().filter(|(_, n)| {
        let name = plain(&n.name);
        n.is == Is::Button && (DECLINE.contains(&&*name) || DISMISS.contains(&&*name))
    });
    // The words are a text, or the name of a box.
    let said = |n: &Node| matches!(n.is, Is::Text | Is::Other) && says(&n.name);
    // The page of Discord is flat: what tells who calls may be far from the two buttons.
    let beside = |i: usize| {
        let near = |n: &Node| n.parent == nodes[i].parent && n.is == Is::Button;
        let joins = |n: &Node| JOIN.contains(&&*plain(&n.name));
        let join = nodes.iter().position(|n| near(n) && joins(n))?;
        Some(
            nodes
                .iter()
                .position(said)
                .into_iter()
                .chain([join, i])
                .collect(),
        )
    };
    let part = |mut top: usize| {
        while top != 0 {
            top = nodes[top].parent;
            let mut inside = vec![false; nodes.len()];
            inside[top] = true;
            // What holds a part comes before it.
            for i in top + 1..nodes.len() {
                inside[i] = inside[nodes[i].parent];
            }
            let held: Vec<usize> = (0..nodes.len()).filter(|i| inside[*i]).collect();
            let some: Vec<Node> = held.iter().map(|i| nodes[*i].clone()).collect();
            if accept(&some).is_some() && some.iter().any(said) {
                return Some(held);
            }
        }
        None
    };
    declines
        .take(8)
        .filter_map(|(i, _)| beside(i).or_else(|| part(i)))
        .min_by_key(Vec::len)
}

/// Whether a text is about a call that comes.
fn says(text: &str) -> bool {
    let text = text.to_lowercase().replace('’', "'");
    INCOMING.iter().any(|p| text.contains(p))
}

/// The names in the list of the people of a call, `None` without such a list.
fn people(nodes: &[Node]) -> Option<Vec<Person>> {
    let of_people = |n: &Node| {
        let name = n.name.to_lowercase();
        n.is == Is::List && PEOPLE.iter().any(|p| name.contains(p))
    };
    // What holds a part comes before it.
    let mut inside = vec![false; nodes.len()];
    let mut found: Vec<Person> = Vec::new();
    for (i, n) in nodes.iter().enumerate() {
        let held = i > 0 && inside.get(n.parent) == Some(&true);
        inside[i] = held || of_people(n);
        if held && n.is == Is::Item || n.id.starts_with(PERSON_ID) {
            let name = n.name.split([',', '(']).next().unwrap_or_default();
            let name = clean(name, 40);
            let new = !name.is_empty() && found.iter().all(|p| p.name != name);
            if new && found.len() < MOST_PEOPLE {
                let id = n.id.strip_prefix(PERSON_ID).unwrap_or_default().into();
                let photo = None;
                found.push(Person { name, id, photo });
            }
        }
    }
    (!found.is_empty()).then_some(found)
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Kind {
    Unknown,
    Voice,
    Video,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Ring {
    pub app: &'static App,
    /// Empty when the app does not tell.
    pub caller: String,
    pub kind: Kind,
    /// Its buttons were found: without them, the app has to be opened.
    pub buttons: bool,
}

/// The app that sent a notification. `title` is that of the notification for screen readers.
fn sender(nodes: &[Node], title: &str) -> Option<&'static App> {
    let texts = || nodes.iter().filter(|n| n.is == Is::Text);
    let named = texts().find(|n| n.id.contains("Sender")).or(texts().next());
    if let Some(app) = named.and_then(|n| App::of(&n.name)) {
        return Some(app);
    }
    let title = title.to_lowercase();
    let from = title.split_once(" from ").or(title.split_once(" de "))?.1;
    App::of(from.split(',').next()?)
}

/// `text` without the words that say it is a call: what is left is who calls.
fn who(text: &str) -> String {
    let lower = text.to_lowercase();
    let found = INCOMING
        .iter()
        .find_map(|p| Some((lower.find(p)?, p.len())))
        // Some letters change length in lower case: their places would be wrong.
        .filter(|_| lower.len() == text.len());
    let Some((at, len)) = found else {
        return text.into();
    };
    let (before, after) = (text.get(..at), text.get(at + len..));
    let noise = |c: char| c.is_whitespace() || ".…:·-,!".contains(c);
    let after = after.unwrap_or_default().trim_matches(noise);
    let after = after
        .strip_prefix("from ")
        .or(after.strip_prefix("de "))
        .unwrap_or(after);
    let before = before.unwrap_or_default().trim_matches(noise);
    let rest = if before.is_empty() { after } else { before };
    rest.into()
}

/// The call that rings in what was read. A window must have both buttons; a notification may have
/// none, when its words are those of a call.
fn ringing(nodes: &[Node], app: &'static App, title: &str, toast: bool) -> Option<Ring> {
    let buttons = accept(nodes).is_some() && decline(nodes).is_some();
    let texts: Vec<String> = (nodes.iter())
        .filter(|n| n.is == Is::Text)
        // The name of the box last: it says more than who calls.
        .chain(nodes.iter().filter(|n| n.is == Is::Other && says(&n.name)))
        .map(|n| clean(&n.name, 80))
        .chain((!toast).then(|| clean(title, 80)))
        .collect();
    if !buttons && !(toast && texts.iter().any(|t| says(t))) {
        return None;
    }
    let of_button = |t: &str| {
        let t = plain(t);
        [ACCEPT, DECLINE, DISMISS].iter().any(|b| b.contains(&&*t))
    };
    let caller = (texts
        .iter()
        .filter(|t| !of_button(t) && App::of(t).is_none()))
    .map(|t| who(t))
    // Not the time, nor the drawing of a button.
    .find(|t| t.chars().any(char::is_alphabetic) && App::of(t).is_none())
    // Discord adds what it is: "Camille (message privé)".
    .map(|t| t.split(" (").next().unwrap_or_default().to_string());
    let all = texts.join(" ").to_lowercase();
    let has = |words: &[&str]| words.iter().any(|w| all.contains(w));
    Some(Ring {
        app,
        caller: clean(&caller.unwrap_or_default(), 40),
        kind: if has(&["video", "vidéo"]) {
            Kind::Video
        } else if has(&["voice call", "audio call", "appel vocal", "appel audio"]) {
            Kind::Voice
        } else {
            Kind::Unknown
        },
        buttons,
    })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Person {
    pub name: String,
    /// The number the app gives them. Empty when it gives none.
    id: String,
    /// As the window of the app shows it.
    pub photo: Option<Arc<Picture>>,
}

impl Person {
    pub fn named(name: &str) -> Person {
        Person {
            name: name.into(),
            id: String::new(),
            photo: None,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum People {
    /// Not read yet.
    #[default]
    Unknown,
    /// The app does not show them.
    Hidden,
    Names(Vec<Person>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Live {
    pub app: &'static App,
    pub since: Instant,
    /// Who called, when it began by ringing here.
    pub caller: String,
    /// Whether the own button of the app has muted the user, `None` while it is not in sight.
    pub muted: Option<bool>,
    /// The sound of the app is cut by the island.
    pub silent: bool,
    pub people: People,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub ring: Option<Ring>,
    pub live: Option<Live>,
    /// The last one that rang, to name who is in the call that follows.
    rang: Option<(&'static App, String, Instant)>,
    /// The one the user does not want to see, and when it was last there.
    ignored: Option<(Ring, Instant)>,
}

/// Between the click that answers and the microphone in use.
const ANSWERED: Duration = Duration::from_secs(20);
/// Not there for longer, an ignored call is over: the next one of the same person shows.
const IGNORED: Duration = Duration::from_secs(5);

impl State {
    fn set_ring(&mut self, mut ring: Option<Ring>, now: Instant) {
        if let (Some(new), Some(old)) = (&mut ring, &self.ring)
            && new.caller.is_empty()
            && new.app == old.app
        {
            // The same call, where less is told.
            new.clone_from(old);
        }
        if let Some(r) = &ring {
            self.rang = Some((r.app, r.caller.clone(), now));
        }
        self.ring = ring.filter(|r| !self.ignores(r, now));
    }

    /// Hides the call that rings until it is over. The app is told nothing.
    fn ignore(&mut self, now: Instant) {
        if let Some(ring) = self.ring.take() {
            self.ignored = Some((ring, now));
        }
    }

    /// Whether this is the ignored call, also when it rings in another place.
    fn ignores(&mut self, ring: &Ring, now: Instant) -> bool {
        let Some((ignored, seen)) = &mut self.ignored else {
            return false;
        };
        let nameless = ignored.caller.is_empty() || ring.caller.is_empty();
        let same = ignored.app == ring.app && (nameless || ignored.caller == ring.caller);
        let still = same && now < *seen + IGNORED;
        if still {
            *seen = now;
        }
        still
    }

    /// `calls` are the apps that use the microphone, the oldest first. True when the call shown is
    /// not the same one any more.
    fn follow(&mut self, calls: &[Call], now: Instant) -> bool {
        let known = |c: &Call| Some((App::of(&c.app)?, c.since));
        // The last one: a voice room may stay open for hours before a call.
        let new = calls.iter().filter_map(known).max_by_key(|c| c.1);
        if new == self.live.as_ref().map(|l| (l.app, l.since)) {
            return false;
        }
        self.live = new.map(|(app, since)| {
            let answered = (self.rang.take()).filter(|r| r.0 == app && now < r.2 + ANSWERED);
            // Answered here or in the app.
            self.ring.take_if(|r| r.app == app);
            Live {
                app,
                since,
                caller: answered.map_or(String::new(), |r| r.1),
                muted: None,
                silent: false,
                people: People::Unknown,
            }
        });
        true
    }

    /// What was read of the windows of the app: the one with the call first.
    fn read(&mut self, windows: &[&[Node]]) {
        let Some(live) = &mut self.live else {
            return;
        };
        live.muted = windows.iter().find_map(|w| Some(mute(w, live.app)?.1));
        if let Some((_, on)) = windows.iter().find_map(|w| deafen(w)) {
            live.silent = on;
        }
        live.people = match windows.iter().find_map(|w| people(w)) {
            Some(names) => People::Names(names),
            None => People::Hidden,
        };
    }
}

/// The calls Windows tells, with the one read in the window of an app: that one stays the same when
/// the microphone starts or stops.
fn with_own(told: &[Call], own: Option<&(&'static App, Instant)>) -> Vec<Call> {
    let Some((app, since)) = own else {
        return told.to_vec();
    };
    let mut all: Vec<Call> = (told.iter())
        .filter(|c| App::of(&c.app).is_none_or(|a| a != *app))
        .cloned()
        .collect();
    all.push(Call {
        app: app.known[0].into(),
        since: *since,
    });
    all
}

/// What a click on the microphone does: turn every microphone on or off, press the button of the
/// app. `cut` is whether all are off, `app` whether the app has muted the user.
pub fn mute_steps(cut: Option<bool>, app: Option<bool>) -> (bool, bool) {
    if cut == Some(true) || app == Some(true) {
        return (cut == Some(true), app == Some(true));
    }
    (app.is_none(), app.is_some())
}

/// The known app a process belongs to. The sound and the page of some apps come from a program of
/// Windows they started. `all`: the parent and the name of each process.
fn owner(all: &HashMap<u32, (u32, String)>, mut process: u32) -> Option<&'static App> {
    for _ in 0..8 {
        let (parent, name) = all.get(&process)?;
        let name = name.to_lowercase();
        if let Some(app) = App::of(name.strip_suffix(".exe").unwrap_or(&name)) {
            return Some(app);
        }
        process = *parent;
    }
    None
}

pub struct Texts {
    pub calls: &'static str,
    pub incoming: &'static str,
    pub kinds: [&'static str; 3],
    pub accept: &'static str,
    pub decline: &'static str,
    pub ignore: &'static str,
    pub open: &'static str,
    /// The button of the app, then the microphones of the PC.
    pub mute: [&'static str; 2],
    pub muted: &'static str,
    pub silence: [&'static str; 2],
    pub hang: &'static str,
    /// In place of the names, and in the closed island.
    pub live: &'static str,
    finish: &'static str,
    answer: &'static str,
    no_sound: &'static str,
}

pub fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            calls: "t'appelle",
            incoming: "Appel entrant",
            kinds: ["Appel", "Appel vocal", "Appel vidéo"],
            accept: "Accepter",
            decline: "Refuser",
            ignore: "Ignorer",
            open: "Ouvrir",
            mute: ["Micro", "Micro du PC"],
            muted: "Micro coupé",
            silence: ["Son", "Son coupé"],
            hang: "Quitter",
            live: "En appel",
            finish: "Raccroche dans",
            answer: "Réponds dans",
            no_sound: "Aucun son à couper dans",
        }
    } else {
        &Texts {
            calls: "is calling",
            incoming: "Incoming call",
            kinds: ["Call", "Voice call", "Video call"],
            accept: "Accept",
            decline: "Decline",
            ignore: "Ignore",
            open: "Open",
            mute: ["Mute", "Mute the PC"],
            muted: "Unmute",
            silence: ["Deafen", "Undeafen"],
            hang: "Leave",
            live: "In a call",
            finish: "Hang up in",
            answer: "Answer in",
            no_sound: "No sound to cut in",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Do {
    /// Accepts the call that rings, or declines it.
    Answer(bool),
    /// Hides it without a word to the app, where it goes on ringing.
    Ignore,
    /// Shows the app that rings, or the one in a call.
    Open,
    Mute,
    Silence,
    Hang,
}

/// What the module tells the island, from its thread.
pub enum News {
    Changed,
    Say(String),
    /// The button of the app is gone: the microphones of the PC are to be cut instead.
    Mic,
}

#[cfg(windows)]
pub use win::{CallApps, probe, watch};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::calls::{load, save};
    use crate::devices::Devices;
    use crate::launcher;
    use crate::panel::{self, Waker};
    use crate::taskbar::shell;
    use std::cell::{Cell, RefCell};
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::Storage::Xps::{PRINT_WINDOW_FLAGS, PrintWindow};
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Interface, Result};

    /// Sessions of sound to restore, for the next start if this one ends badly.
    const SILENCED: &str = "muted-call-sounds.txt";
    /// When to look at a window that just appeared: a page fills after its window.
    const LOOKS: [u64; 4] = [150, 500, 1000, 2000];
    /// Between two looks at what rings.
    const RINGS: Duration = Duration::from_millis(800);
    /// Between two readings of the panel, while it is seen.
    const READ: Duration = Duration::from_secs(4);
    /// Between two looks at the photos: the app draws them darker until the person answers.
    const PHOTOS: Duration = Duration::from_secs(20);
    /// The app may ask to confirm.
    const HANGING: Duration = Duration::from_secs(3);
    /// Parts read in a window, and the time it may take.
    const MOST: usize = 3000;
    const LONGEST: Duration = Duration::from_millis(1500);
    /// For one answer of an app that hangs.
    const TIMEOUT: u32 = 1000;
    /// Class of a window that tells what it shows even when it is minimized, at little cost.
    const NATIVE: &str = "Zed::Window";
    /// Class of the windows of the other Discord, made as a browser.
    const PAGE: &str = "Chrome_WidgetWin_1";
    /// Between two looks at such a window.
    const ASK: Duration = Duration::from_secs(2);
    /// The same for a page where nothing new came: it may have missed telling it.
    const ASK_PAGE: Duration = Duration::from_secs(30);
    /// How long the title of a page may show something else while a call rings.
    const BLINK: Duration = Duration::from_secs(4);
    /// For a page that comes back on the screen to show its buttons.
    const BACK: Duration = Duration::from_secs(4);
    /// A page that is covered stays as it was: its call cannot ring for longer.
    const LONGEST_RING: Duration = Duration::from_secs(60);

    enum Msg {
        Calls(Vec<Call>),
        /// Whether the panel of the call is seen.
        Seen(bool),
        Do(Do),
        /// Answers once the sound is back.
        Stop(Sender<()>),
    }

    pub struct CallApps {
        state: Arc<Mutex<State>>,
        tx: Sender<Msg>,
        waker: Option<Waker>,
        told: RefCell<(Vec<Call>, bool)>,
    }

    impl CallApps {
        /// `notify` runs on the thread of the module. Restores what a previous run left silent.
        pub fn start(french: bool, notify: impl Fn(News) + Send + 'static) -> CallApps {
            let state = Arc::new(Mutex::new(State::default()));
            let (tx, rx) = channel();
            let (ready, wait) = channel();
            let shared = state.clone();
            std::thread::spawn(move || {
                let _ = ready.send(Waker::here());
                run(&shared, &rx, texts(french), french, &notify);
            });
            CallApps {
                state,
                tx,
                waker: wait.recv().ok(),
                told: Default::default(),
            }
        }

        pub fn state(&self) -> State {
            self.state.lock().unwrap().clone()
        }

        /// To be called with `calls::State::calls` each time it may have changed.
        pub fn set_calls(&self, calls: &[Call]) {
            if self.told.borrow().0 != calls {
                self.told.borrow_mut().0 = calls.to_vec();
                self.send(Msg::Calls(calls.to_vec()));
            }
        }

        /// The windows of the app are only read while this is on.
        pub fn set_seen(&self, seen: bool) {
            if std::mem::replace(&mut self.told.borrow_mut().1, seen) != seen {
                self.send(Msg::Seen(seen));
            }
        }

        pub fn act(&self, act: Do) {
            self.send(Msg::Do(act));
        }

        fn send(&self, msg: Msg) {
            let _ = self.tx.send(msg);
            if let Some(waker) = self.waker {
                waker.wake();
            }
        }
    }

    impl Drop for CallApps {
        /// Waits until the sound is back, before the process ends.
        fn drop(&mut self) {
            let (done, wait) = channel();
            self.send(Msg::Stop(done));
            let _ = wait.recv_timeout(Duration::from_secs(3));
        }
    }

    thread_local! {
        static SHOWN: RefCell<Vec<HWND>> = const { RefCell::new(Vec::new()) };
        /// The pages where a call may ring, and whether something new came in one.
        static PAGES: RefCell<(Vec<HWND>, bool)> = const { RefCell::new((Vec::new(), false)) };
        /// The page whose title last said that a call comes, and when.
        static TITLE: Cell<Option<(HWND, Instant)>> = const { Cell::new(None) };
    }

    /// For every window of the PC, so only the least is done.
    extern "system" fn on_shown(
        _: HWINEVENTHOOK,
        event: u32,
        window: HWND,
        object: i32,
        child: i32,
        _: u32,
        _: u32,
    ) {
        let whole = object == OBJID_WINDOW.0 && child == 0;
        if event == EVENT_OBJECT_NAMECHANGE {
            let page = || PAGES.with_borrow(|(pages, _)| pages.contains(&window));
            if whole && page() && says(&shell::title(window)) {
                TITLE.set(Some((window, Instant::now())));
                PAGES.with_borrow_mut(|p| p.1 = true);
                Waker::here().wake();
            }
        } else if !whole {
            let new = PAGES.with_borrow_mut(|(pages, new)| {
                let here =
                    !pages.is_empty() && pages.contains(&unsafe { GetAncestor(window, GA_ROOT) });
                here && !std::mem::replace(new, true)
            });
            if new {
                Waker::here().wake();
            }
        } else if unsafe { GetAncestor(window, GA_ROOT) } == window {
            SHOWN.with_borrow_mut(|s| {
                if !s.contains(&window) {
                    s.push(window);
                }
            });
            // Otherwise the wait of the thread would go on.
            Waker::here().wake();
        }
    }

    /// The title goes back and forth every second between the call and the page.
    fn titled(window: HWND) -> bool {
        TITLE
            .get()
            .is_some_and(|(w, at)| w == window && at.elapsed() < BLINK)
    }

    struct Hook(HWINEVENTHOOK);

    impl Hook {
        fn new(event: u32) -> Hook {
            Hook::of(event, 0)
        }

        /// Of this process only.
        fn of(event: u32, process: u32) -> Hook {
            let flags = WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS;
            Hook(unsafe { SetWinEventHook(event, event, None, Some(on_shown), process, 0, flags) })
        }
    }

    impl Drop for Hook {
        fn drop(&mut self) {
            let _ = unsafe { UnhookWinEvent(self.0) };
        }
    }

    /// Where a call may ring.
    #[derive(Clone, Copy, PartialEq)]
    enum Place {
        /// The notifications of Windows.
        Toast(HWND),
        Window(HWND, &'static App),
    }

    impl Place {
        fn window(self) -> HWND {
            match self {
                Place::Toast(w) | Place::Window(w, _) => w,
            }
        }

        /// `None` for a window that cannot be about a call.
        fn of(window: HWND) -> Option<Place> {
            let toast = class(window) == "Windows.UI.Core.CoreWindow";
            let name = stem(&shell::program(process(window), false)?);
            if toast {
                return (name == "shellexperiencehost").then_some(Place::Toast(window));
            }
            let app = App::of(&name)?;
            // The main window of an app has other buttons with these names.
            let mut r = RECT::default();
            unsafe { GetWindowRect(window, &mut r) }.ok()?;
            let dpi = unsafe { GetDpiForWindow(window) }.max(96) as i32;
            let small =
                (r.right - r.left) * 96 / dpi <= 900 && (r.bottom - r.top) * 96 / dpi <= 760;
            small.then_some(Place::Window(window, app))
        }
    }

    fn class(window: HWND) -> String {
        let mut class = [0; 32];
        let n = unsafe { GetClassNameW(window, &mut class) }.max(0) as usize;
        String::from_utf16_lossy(&class[..n])
    }

    /// The app of a window that is asked again and again, as calls ring inside it.
    fn native(window: HWND) -> Option<&'static App> {
        let class = class(window);
        if class != NATIVE && class != PAGE {
            return None;
        }
        let app = App::of(&stem(&shell::program(process(window), false)?))?;
        (class == NATIVE || app == FIRST).then_some(app)
    }

    fn process(window: HWND) -> u32 {
        let mut id = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut id)) };
        id
    }

    /// Of a path, in lower case and without its extension.
    fn stem(path: &str) -> String {
        let name = path.rsplit('\\').next().unwrap_or(path).to_lowercase();
        name.strip_suffix(".exe").unwrap_or(&name).into()
    }

    fn on_screen(window: HWND) -> bool {
        let mut cloaked = 0u32;
        unsafe {
            let _ = DwmGetWindowAttribute(
                window,
                DWMWA_CLOAKED,
                (&raw mut cloaked).cast(),
                size_of::<u32>() as u32,
            );
            cloaked == 0 && IsWindowVisible(window).as_bool()
        }
    }

    fn processes() -> HashMap<u32, (u32, String)> {
        let mut found = HashMap::new();
        unsafe {
            let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return found;
            };
            let mut entry = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut more = Process32FirstW(all, &mut entry);
            while more.is_ok() {
                let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
                let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
                found.insert(entry.th32ProcessID, (entry.th32ParentProcessID, name));
                more = Process32NextW(all, &mut entry);
            }
            let _ = CloseHandle(all);
        }
        found
    }

    fn all_windows() -> Vec<HWND> {
        extern "system" fn each(window: HWND, list: LPARAM) -> windows::core::BOOL {
            // SAFETY: the list below, for the time of the call.
            let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
            list.push(window);
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
        all
    }

    /// Windows of the app that have a title, the smallest first: that of a call is often apart.
    fn windows_of(app: &App) -> Vec<HWND> {
        let mut all = all_windows();
        let running = processes();
        all.retain(|w| {
            on_screen(*w)
                && owner(&running, process(*w)).is_some_and(|a| a == app)
                && !shell::title(*w).is_empty()
        });
        all.sort_by_key(|w| {
            let mut r = RECT::default();
            let _ = unsafe { GetWindowRect(*w, &mut r) };
            i64::from(r.right - r.left) * i64::from(r.bottom - r.top)
        });
        all
    }

    /// Puts the app in front. Without a window, as when it only has an icon beside the clock, it is
    /// started again: it then shows its window.
    fn open(app: &App) {
        // The largest is its main one, or that of the call when it is alone.
        if let Some(w) = windows_of(app).last() {
            return shell::activate(w.0 as isize);
        }
        let all = processes();
        let first = all.iter().find(|(id, (parent, _))| {
            owner(&all, **id).is_some_and(|a| a == app) && owner(&all, *parent).is_none()
        });
        let Some((&id, _)) = first else {
            return;
        };
        let target = match shell::program(id, true) {
            Some(name) => format!("shell:AppsFolder\\{name}"),
            None => match shell::program(id, false) {
                Some(path) => path,
                None => return,
            },
        };
        launcher::on_shell_thread(move || crate::app::open(target.as_ref()));
    }

    /// A call known by a title only: its buttons are there once the page is on the screen.
    fn nameless(app: &'static App) -> Ring {
        Ring {
            app,
            caller: String::new(),
            kind: Kind::Unknown,
            buttons: true,
        }
    }

    /// A page does not change what it tells while it is so.
    fn hidden(window: HWND) -> bool {
        !on_screen(window) || unsafe { IsIconic(window) }.as_bool()
    }

    /// A window as it was just read. The two lists go together.
    #[derive(Default)]
    struct Seen {
        nodes: Vec<Node>,
        elements: Vec<IUIAutomationElement>,
    }

    /// Reads and presses as a screen reader does.
    struct Reader {
        client: IUIAutomation,
        cache: IUIAutomationCacheRequest,
        all: IUIAutomationCondition,
        /// The buttons that tell of a call.
        signs: IUIAutomationCondition,
    }

    impl Reader {
        fn new() -> Result<Reader> {
            unsafe {
                let client: IUIAutomation =
                    CoCreateInstance(&CUIAutomation8, None, CLSCTX_INPROC_SERVER)?;
                let limits: IUIAutomation2 = client.cast()?;
                limits.SetConnectionTimeout(TIMEOUT)?;
                limits.SetTransactionTimeout(TIMEOUT)?;
                let cache = client.CreateCacheRequest()?;
                for property in [
                    UIA_NamePropertyId,
                    UIA_AutomationIdPropertyId,
                    UIA_ControlTypePropertyId,
                    UIA_IsEnabledPropertyId,
                    UIA_ToggleToggleStatePropertyId,
                ] {
                    cache.AddProperty(property)?;
                }
                let all = client.ControlViewCondition()?;
                let leave = VARIANT::from(LEAVE_ID);
                let mut signs =
                    client.CreatePropertyCondition(UIA_AutomationIdPropertyId, &leave)?;
                let any_case = PropertyConditionFlags_IgnoreCase;
                for name in [DECLINE, DISMISS, ACCEPT, HANG, FIRST.hang, MUTE, UNMUTE]
                    .into_iter()
                    .flatten()
                {
                    let name = VARIANT::from(*name);
                    let name =
                        client.CreatePropertyConditionEx(UIA_NamePropertyId, &name, any_case)?;
                    signs = client.CreateOrCondition(&signs, &name)?;
                }
                Ok(Reader {
                    client,
                    cache,
                    all,
                    signs,
                })
            }
        }

        fn window(&self, window: HWND) -> Seen {
            let root = unsafe { self.client.ElementFromHandleBuildCache(window, &self.cache) };
            root.map_or(Seen::default(), |r| self.below(r))
        }

        /// Whether a native window is in a call, and whether one may ring in it. `None` when it did
        /// not answer.
        fn ask(&self, window: HWND) -> Option<(bool, bool)> {
            let page = class(window) == PAGE;
            unsafe {
                let root = self.client.ElementFromHandle(window).ok()?;
                let scope = TreeScope_Descendants;
                let found = root
                    .FindAllBuildCache(scope, &self.signs, &self.cache)
                    .ok()?;
                let found = (0..found.Length().ok()?).filter_map(|i| found.GetElement(i).ok());
                let found: Vec<Node> = found.map(|e| node(&e, 0)).collect();
                let live = match page {
                    true => in_call(&found),
                    false => found.iter().any(|n| n.id == LEAVE_ID),
                };
                let dismiss = button(&found, &[DISMISS], &[]).and(accept(&found));
                Some((live, decline(&found).or(dismiss).is_some()))
            }
        }

        /// The nearest parts first, within the limits.
        fn below(&self, root: IUIAutomationElement) -> Seen {
            let end = Instant::now() + LONGEST;
            let mut seen = Seen {
                nodes: vec![node(&root, 0)],
                elements: vec![root],
            };
            let mut i = 0;
            while i < seen.elements.len() && seen.elements.len() < MOST && Instant::now() < end {
                let found = unsafe {
                    seen.elements[i].FindAllBuildCache(TreeScope_Children, &self.all, &self.cache)
                };
                let count = |f: &IUIAutomationElementArray| unsafe { f.Length() }.unwrap_or(0);
                // A part that went away has no more parts.
                for n in 0..found.as_ref().map_or(0, count) {
                    if seen.elements.len() >= MOST {
                        break;
                    }
                    if let Ok(e) = found
                        .as_ref()
                        .map_err(Clone::clone)
                        .and_then(|f| unsafe { f.GetElement(n) })
                    {
                        seen.nodes.push(node(&e, i));
                        seen.elements.push(e);
                    }
                }
                i += 1;
            }
            seen
        }

        /// The call that rings there, with what was read to press its buttons.
        fn ring(&self, place: Place) -> Option<(Ring, Seen)> {
            let window = place.window();
            if let Place::Window(_, app) = place
                && titled(window)
                && hidden(window)
            {
                return Some((nameless(app), Seen::default()));
            }
            if !on_screen(window) {
                return None;
            }
            let seen = self.window(window);
            match place {
                Place::Window(_, app) if native(window).is_some() => {
                    let Some(held) = around(&seen.nodes) else {
                        // Under another window, it does not show what is new.
                        return titled(window).then(|| (nameless(app), Seen::default()));
                    };
                    let part = Seen {
                        nodes: held.iter().map(|i| seen.nodes[*i].clone()).collect(),
                        elements: held.iter().map(|i| seen.elements[*i].clone()).collect(),
                    };
                    Some((ringing(&part.nodes, app, "", false)?, part))
                }
                Place::Window(_, app) => {
                    let ring = ringing(&seen.nodes, app, &shell::title(window), false)?;
                    Some((ring, seen))
                }
                Place::Toast(_) => {
                    // Several may be there at once, each with its own buttons.
                    let toasts = seen.nodes.iter().zip(&seen.elements);
                    let mut toasts: Vec<Seen> = toasts
                        .filter(|(n, _)| n.id.contains("ToastView"))
                        .map(|(_, e)| self.below(e.clone()))
                        .collect();
                    if toasts.is_empty() {
                        toasts.push(seen);
                    }
                    toasts.into_iter().find_map(|t| {
                        let title = t.nodes.first()?.name.clone();
                        let app = sender(&t.nodes, &title)?;
                        Some((ringing(&t.nodes, app, &title, true)?, t))
                    })
                }
            }
        }

        /// Puts the page on the screen, where its buttons work. Declined, it goes back. The call it
        /// answered, which tells more than a title did.
        fn answer_page(&self, place: Place, shown: &Ring, yes: bool) -> Option<Ring> {
            let window = place.window();
            let away = hidden(window);
            match on_screen(window) {
                true => shell::activate(window.0 as isize),
                false => open(shown.app),
            }
            let end = Instant::now() + BACK;
            while Instant::now() < end {
                std::thread::sleep(Duration::from_millis(200));
                if hidden(window) {
                    continue;
                }
                let seen = self.window(window);
                let Some(held) = around(&seen.nodes) else {
                    continue;
                };
                let part: Vec<Node> = held.iter().map(|i| seen.nodes[*i].clone()).collect();
                // Another call may have taken the place of the one the user saw.
                let ring = ringing(&part, shown.app, "", false)
                    .filter(|r| shown.caller.is_empty() || r.caller == shown.caller)?;
                let i = if yes { accept(&part) } else { decline(&part) };
                let pressed = self.press(&seen.elements[held[i?]]);
                if pressed && !yes && away {
                    shell::minimize(window.0 as isize);
                }
                return pressed.then_some(ring);
            }
            None
        }

        fn press(&self, element: &IUIAutomationElement) -> bool {
            unsafe {
                let invoke = element
                    .GetCurrentPatternAs::<IUIAutomationInvokePattern>(UIA_InvokePatternId)
                    .and_then(|p| p.Invoke());
                invoke
                    .or_else(|_| {
                        element
                            .GetCurrentPatternAs::<IUIAutomationTogglePattern>(UIA_TogglePatternId)
                            .and_then(|p| p.Toggle())
                    })
                    .inspect_err(|e| crate::log(&format!("call button: {}", e.code())))
                    .is_ok()
            }
        }

        /// Presses a button in one of the windows of the app.
        fn press_in(&self, app: &App, find: impl Fn(&[Node]) -> Option<usize>) -> bool {
            let mut windows = shown(app);
            windows.any(|w| {
                let seen = self.window(w);
                find(&seen.nodes).is_some_and(|i| self.press(&seen.elements[i]))
            })
        }
    }

    /// The windows worth reading: a browser forgets the content of those that are minimized.
    fn shown(app: &App) -> impl Iterator<Item = HWND> {
        let all = windows_of(app).into_iter();
        all.filter(|w| !unsafe { IsIconic(*w) }.as_bool() || class(*w) == NATIVE)
            .take(4)
    }

    fn node(e: &IUIAutomationElement, parent: usize) -> Node {
        unsafe {
            let kind = e.CachedControlType().unwrap_or_default();
            let usable = e.CachedIsEnabled().is_ok_and(|b| b.as_bool());
            #[allow(non_upper_case_globals)]
            let is = match kind {
                UIA_ButtonControlTypeId
                | UIA_SplitButtonControlTypeId
                | UIA_CheckBoxControlTypeId
                    if usable =>
                {
                    Is::Button
                }
                UIA_ListItemControlTypeId
                | UIA_TreeItemControlTypeId
                | UIA_DataItemControlTypeId => Is::Item,
                UIA_ListControlTypeId
                | UIA_TreeControlTypeId
                | UIA_GroupControlTypeId
                | UIA_DataGridControlTypeId => Is::List,
                UIA_TextControlTypeId => Is::Text,
                _ => Is::Other,
            };
            let on = e.GetCachedPropertyValue(UIA_ToggleToggleStatePropertyId);
            let on = on.ok().and_then(|v| i32::try_from(&v).ok());
            Node {
                is,
                name: clean(
                    &String::from_utf16_lossy(&e.CachedName().unwrap_or_default()),
                    200,
                ),
                id: clean(
                    &String::from_utf16_lossy(&e.CachedAutomationId().unwrap_or_default()),
                    80,
                ),
                on: match on {
                    Some(0) => Some(false),
                    Some(1) => Some(true),
                    // Neither, or not such a button.
                    _ => None,
                },
                parent,
            }
        }
    }

    /// What a window shows in these places of the screen, also under other windows. The rest of it
    /// is forgotten at once. `None` for what cannot be a photo.
    fn photos(window: HWND, places: &[RECT]) -> Option<Vec<Option<Arc<Picture>>>> {
        let mut r = RECT::default();
        unsafe { GetWindowRect(window, &mut r) }.ok()?;
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if !(1..=16384).contains(&w) || !(1..=16384).contains(&h) {
            return None;
        }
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
        let part = |all: &[u8], place: &RECT| {
            let (x, y) = (place.left - r.left, place.top - r.top);
            let side = (place.right - place.left).min(place.bottom - place.top);
            let inside = x >= 0 && y >= 0 && x + side <= w && y + side <= h;
            if !inside || !(16..=400).contains(&side) {
                return None;
            }
            let mut pixels = Vec::with_capacity((side * side * 4) as usize);
            for line in y..y + side {
                let start = (line * w + x) as usize * 4;
                pixels.extend_from_slice(&all[start..start + side as usize * 4]);
            }
            let (points, _) = pixels.as_chunks_mut::<4>();
            points.iter_mut().for_each(|p| p[3] = 255);
            let blank = points.iter().all(|p| *p == points[0]);
            let (w, h) = (side as u32, side as u32);
            (!blank).then(|| Arc::new(Picture { w, h, pixels }))
        };
        unsafe {
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let bitmap = CreateDIBSection(None, &info, DIB_RGB_COLORS, &mut bits, None, 0);
            let found = bitmap.ok().and_then(|bitmap| {
                let old = SelectObject(dc, bitmap.into());
                // PW_RENDERFULLCONTENT: also what the graphics card draws.
                let done = PrintWindow(window, dc, PRINT_WINDOW_FLAGS(2)).as_bool();
                let _ = GdiFlush();
                let found = done.then(|| {
                    let size = w as usize * h as usize * 4;
                    // SAFETY: a 32-bit bitmap has no padding, and lives until `DeleteObject`.
                    let all = std::slice::from_raw_parts(bits as *const u8, size);
                    places.iter().map(|p| part(all, p)).collect()
                });
                SelectObject(dc, old);
                let _ = DeleteObject(bitmap.into());
                found
            });
            let _ = DeleteDC(dc);
            found
        }
    }

    /// The photos of the people seen in calls, by their number, and when they were looked at.
    #[derive(Default)]
    struct Album {
        kept: HashMap<String, Arc<Picture>>,
        at: Option<Instant>,
    }

    impl Album {
        fn fill(&mut self, people: &mut People, windows: &[(HWND, Seen)]) {
            let People::Names(people) = people else {
                return;
            };
            let missing =
                (people.iter()).any(|p| !p.id.is_empty() && !self.kept.contains_key(&p.id));
            let wait = if missing { READ } else { PHOTOS };
            if self.at.is_none_or(|at| at.elapsed() >= wait) {
                self.at = Some(Instant::now());
                for (window, seen) in windows {
                    self.look(*window, seen);
                }
            }
            for p in people {
                p.photo = self.kept.get(&p.id).cloned();
            }
        }

        fn look(&mut self, window: HWND, seen: &Seen) {
            let found = seen.nodes.iter().zip(&seen.elements).filter_map(|(n, e)| {
                let id = n.id.strip_prefix(PERSON_ID)?;
                Some((id, unsafe { e.CurrentBoundingRectangle() }.ok()?))
            });
            let (ids, places): (Vec<&str>, Vec<RECT>) = found.take(MOST_PEOPLE).unzip();
            if ids.is_empty() || unsafe { IsIconic(window) }.as_bool() {
                return;
            }
            if self.kept.len() > 4 * MOST_PEOPLE {
                self.kept.clear();
            }
            for (id, photo) in ids.iter().zip(photos(window, &places).unwrap_or_default()) {
                if let Some(photo) = photo {
                    self.kept.insert(id.to_string(), photo);
                }
            }
        }
    }

    /// A sound a program plays on one of the outputs.
    struct Session {
        /// The same one each time the program starts: Windows keeps its level by it.
        id: String,
        process: u32,
        /// Something is played now.
        active: bool,
        volume: ISimpleAudioVolume,
    }

    fn sessions() -> Vec<Session> {
        let read = |device: &IMMDevice| -> Result<Vec<Session>> {
            let mut found = vec![];
            unsafe {
                let manager: IAudioSessionManager2 = device.Activate(CLSCTX_ALL, None)?;
                let all = manager.GetSessionEnumerator()?;
                for i in 0..all.GetCount()? {
                    let one = || -> Result<Session> {
                        let control: IAudioSessionControl2 = all.GetSession(i)?.cast()?;
                        let raw = control.GetSessionIdentifier()?;
                        let id = raw.to_string().unwrap_or_default();
                        CoTaskMemFree(Some(raw.0.cast()));
                        Ok(Session {
                            id,
                            process: control.GetProcessId()?,
                            active: control.GetState()? == AudioSessionStateActive,
                            volume: control.cast()?,
                        })
                    };
                    // One may end meanwhile.
                    found.extend(one());
                }
            }
            Ok(found)
        };
        let devices = Devices::watch(|| ()).and_then(|d| d.active(eRender));
        let devices = devices.unwrap_or_default();
        devices
            .iter()
            .filter_map(|d| read(d).ok())
            .flatten()
            .collect()
    }

    fn plays(app: &App) -> bool {
        let running = processes();
        let of_app = |s: &Session| owner(&running, s.process).is_some_and(|a| a == app);
        sessions().iter().any(|s| s.active && of_app(s))
    }

    /// Cuts what the app plays and is not cut yet. `held` are those cut by the island. False when
    /// the app plays nothing.
    fn silence(app: &App, held: &mut Vec<String>) -> bool {
        let running = processes();
        let mut all = sessions();
        all.retain(|s| owner(&running, s.process).is_some_and(|a| a == app));
        let any = !all.is_empty();
        let new = |s: &Session| {
            let on = unsafe { s.volume.GetMute() }.is_ok_and(|m| !m.as_bool());
            on && !held.contains(&s.id)
        };
        let new: Vec<Session> = all.into_iter().filter(new).collect();
        if !new.is_empty() {
            held.extend(new.iter().map(|s| s.id.clone()));
            // On disk first: a crash in between must not leave the app silent for good.
            save(SILENCED, held);
        }
        for s in new {
            if let Err(e) = unsafe { s.volume.SetMute(true, std::ptr::null()) } {
                crate::log(&format!("sound of a call not cut: {e}"));
            }
        }
        any
    }

    /// Gives back what the island cut. What is not there now stays in `held` for later.
    fn restore(held: &mut Vec<String>) {
        if held.is_empty() {
            return;
        }
        let mut back = vec![];
        for s in sessions().into_iter().filter(|s| held.contains(&s.id)) {
            if unsafe { s.volume.SetMute(false, std::ptr::null()) }.is_ok() {
                back.push(s.id);
            }
        }
        if !back.is_empty() {
            held.retain(|id| !back.contains(id));
            save(SILENCED, held);
        }
    }

    fn run(
        shared: &Mutex<State>,
        rx: &Receiver<Msg>,
        t: &Texts,
        french: bool,
        notify: &dyn Fn(News),
    ) {
        // Fails only if the thread already has COM, and this thread is ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let _hooks = [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED].map(Hook::new);
        let mut held = load(SILENCED);
        restore(&mut held);
        // Only made for the first window to read.
        let mut reader: Option<Reader> = None;
        let mut state = State::default();
        let mut seen = false;
        // Windows to look at: when, and how many times it was done.
        let mut looks: Vec<(Place, Instant, usize)> = vec![];
        let mut rings: Option<(Place, Instant, u8)> = None;
        let mut read_at: Option<Instant> = None;
        let mut hanging: Option<Instant> = None;
        // Native windows and when to ask them, the call read there, and what Windows tells.
        let mut natives: Vec<(HWND, &'static App)> = (all_windows().into_iter())
            .filter_map(|w| Some((w, native(w)?)))
            .collect();
        let mut ask_at = Instant::now();
        let mut asked = ask_at;
        let mut rang = ask_at;
        // Something came in a page since it was asked.
        let mut news = true;
        let mut _titles: Vec<Hook> = vec![];
        let mut own: Option<(&'static App, Instant)> = None;
        let mut told: Vec<Call> = vec![];
        let mut album = Album::default();
        let there = |place: Place| on_screen(place.window()) || titled(place.window());
        let say = |what: &str, app: &App| {
            notify(News::Say(format!("{what} {}", app.name(french))));
        };
        loop {
            let next = (looks.iter().map(|l| l.1))
                .chain(rings.map(|r| r.1))
                .chain(read_at)
                .chain(hanging)
                .chain((!natives.is_empty()).then_some(ask_at))
                .min();
            let wait = next.map(|t| t.saturating_duration_since(Instant::now()));
            if panel::wait(wait).is_none() {
                return restore(&mut held);
            }
            let now = Instant::now();
            for window in SHOWN.take() {
                if let Some(app) = native(window)
                    && natives.iter().all(|n| n.0 != window)
                {
                    natives.push((window, app));
                    ask_at = now;
                }
                let Some(place) = Place::of(window) else {
                    continue;
                };
                // An app that was closed when its sound was to be given back.
                if state.live.is_none() {
                    restore(&mut held);
                }
                let known = rings.is_some_and(|r| r.0 == place);
                looks.retain(|l| l.0 != place);
                if !known {
                    looks.push((place, now + Duration::from_millis(LOOKS[0]), 0));
                }
            }
            let msgs: Vec<Msg> = rx.try_iter().collect();
            if PAGES.with_borrow_mut(|(_, new)| std::mem::take(new)) {
                news = true;
                let rings = natives.iter().any(|n| titled(n.0));
                ask_at = ask_at.min(if rings { now } else { asked + ASK });
            }
            let ask = !natives.is_empty() && now >= ask_at;
            let due = ask
                || looks.iter().any(|l| now >= l.1)
                || rings.is_some_and(|r| now >= r.1)
                || read_at.is_some_and(|at| now >= at)
                || msgs.iter().any(|m| matches!(m, Msg::Do(_)));
            if due && reader.is_none() {
                reader = Reader::new()
                    .inspect_err(|e| crate::log(&format!("calls of apps: {e}")))
                    .ok();
            }

            if ask {
                natives.retain(|n| unsafe { IsWindow(Some(n.0)) }.as_bool());
                // One that did not answer is as before.
                let mut live = natives.is_empty().then_some(None);
                // A page says nothing new while it is not on the screen.
                let (pages, others): (Vec<HWND>, Vec<HWND>) =
                    natives.iter().map(|n| n.0).partition(|w| class(*w) == PAGE);
                for (window, app) in &natives {
                    if titled(*window) && rings.is_none() {
                        looks.push((Place::Window(*window, app), now, LOOKS.len()));
                        continue;
                    }
                    if pages.contains(window) {
                        let here = own.as_ref().is_some_and(|o| o.0 == *app);
                        let away = hidden(*window);
                        // Its sound tells whether a call goes on, at no cost for the app.
                        if here && (away || !news) && plays(app) {
                            live = Some(Some(*app));
                            continue;
                        }
                        if away {
                            live.get_or_insert(None);
                            continue;
                        }
                    }
                    match reader.as_ref().and_then(|r| r.ask(*window)) {
                        Some((true, _)) => live = Some(Some(*app)),
                        Some((_, rings_there)) => {
                            live.get_or_insert(None);
                            if rings_there && rings.is_none() {
                                looks.push((Place::Window(*window, app), now, LOOKS.len()));
                            }
                        }
                        None => {}
                    }
                }
                if let Some(live) = live {
                    let since = |app| {
                        let before = told.iter().find(|c| App::of(&c.app) == Some(app));
                        before.map_or(now, |c| c.since)
                    };
                    own = live.map(|app| match own {
                        Some(o) if o.0 == app => o,
                        _ => (app, since(app)),
                    });
                }
                news = false;
                asked = Instant::now();
                let calm = others.is_empty() && own.is_none();
                ask_at = asked + if calm { ASK_PAGE } else { ASK };
                if PAGES.with_borrow(|p| p.0 != pages) {
                    let mut ids: Vec<u32> = pages.iter().map(|w| process(*w)).collect();
                    ids.sort_unstable();
                    ids.dedup();
                    _titles = (ids.into_iter())
                        .map(|id| Hook::of(EVENT_OBJECT_NAMECHANGE, id))
                        .collect();
                    PAGES.with_borrow_mut(|p| p.0 = pages);
                }
            }
            // A window that just appeared.
            for (place, at, times) in std::mem::take(&mut looks) {
                if now < at {
                    looks.push((place, at, times));
                    continue;
                }
                let found = reader.as_ref().and_then(|r| r.ring(place));
                if let Some((ring, _)) = found {
                    if !state.ignores(&ring, now) {
                        rang = now;
                    }
                    state.set_ring(Some(ring), now);
                    rings = Some((place, Instant::now() + RINGS, 0));
                } else if times + 1 < LOOKS.len() && there(place) {
                    let next = Instant::now() + Duration::from_millis(LOOKS[times + 1]);
                    looks.push((place, next, times + 1));
                }
            }
            let stuck = |r: &(Place, _, _)| class(r.0.window()) == PAGE;
            if now >= rang + LONGEST_RING && rings.as_ref().is_some_and(stuck) {
                state.ignore(now);
            }
            // What rings, until it is over.
            if let Some((place, at, missed)) = rings
                && now >= at
            {
                let ring = reader.as_ref().and_then(|r| r.ring(place)).map(|r| r.0);
                let missed = if ring.is_some() { 0 } else { missed + 1 };
                // Once may be an app that was busy.
                if missed < 2 && there(place) {
                    rings = Some((place, Instant::now() + RINGS, missed));
                    if let Some(ring) = ring
                        && !state.ignores(&ring, now)
                        && state.ring.is_some()
                    {
                        state.set_ring(Some(ring), now);
                    }
                } else {
                    rings = None;
                    state.set_ring(None, now);
                }
            }
            if hanging.is_some_and(|at| now >= at) {
                hanging = None;
                if let Some(live) = &state.live {
                    open(live.app);
                    say(t.finish, live.app);
                }
            }

            for msg in msgs {
                match msg {
                    Msg::Calls(calls) => told = calls,
                    Msg::Seen(on) => {
                        seen = on;
                        let silent = state.live.as_ref().is_some_and(|l| l.silent);
                        read_at = ((on || silent) && state.live.is_some()).then_some(now);
                    }
                    Msg::Do(Do::Answer(yes)) => {
                        let (Some(shown), Some((place, ..))) = (state.ring.clone(), rings) else {
                            continue;
                        };
                        let pressed = reader.as_ref().is_some_and(|r| {
                            // Another call may have taken the place of the one the user saw.
                            let found = r.ring(place).filter(|(ring, _)| *ring == shown);
                            let button = found.and_then(|(_, s)| {
                                let i = if yes {
                                    accept(&s.nodes)
                                } else {
                                    decline(&s.nodes)
                                };
                                s.elements.into_iter().nth(i?)
                            });
                            if button.is_some_and(|b| r.press(&b)) {
                                return true;
                            }
                            if class(place.window()) != PAGE {
                                return false;
                            }
                            let answered = r.answer_page(place, &shown, yes);
                            if let Some(ring) = &answered {
                                // The title goes on for a moment, without the name.
                                state.set_ring(Some(ring.clone()), Instant::now());
                            }
                            answered.is_some()
                        });
                        if !pressed {
                            open(shown.app);
                            say(t.answer, shown.app);
                        }
                    }
                    Msg::Do(Do::Ignore) => state.ignore(now),
                    Msg::Do(Do::Open) => {
                        let app = state.ring.as_ref().map(|r| r.app);
                        if let Some(app) = app.or(state.live.as_ref().map(|l| l.app)) {
                            open(app);
                        }
                    }
                    Msg::Do(act) => {
                        let Some(live) = &mut state.live else {
                            continue;
                        };
                        let app = live.app;
                        let press = |find: &dyn Fn(&[Node]) -> Option<usize>| {
                            reader.as_ref().is_some_and(|r| r.press_in(app, find))
                        };
                        match act {
                            Do::Mute if press(&|n| Some(mute(n, app)?.0)) => {
                                live.muted = live.muted.map(|m| !m);
                                // The app takes a moment to change its button.
                                read_at = seen.then(|| Instant::now() + Duration::from_millis(400));
                            }
                            Do::Mute => {
                                live.muted = None;
                                notify(News::Mic);
                            }
                            Do::Silence if press(&|n| Some(deafen(n)?.0)) => {
                                live.silent = !live.silent;
                                read_at = seen.then(|| Instant::now() + Duration::from_millis(400));
                            }
                            Do::Silence if live.silent => {
                                live.silent = false;
                                restore(&mut held);
                            }
                            Do::Silence => {
                                live.silent = silence(app, &mut held);
                                if live.silent {
                                    read_at.get_or_insert(Instant::now() + READ);
                                } else {
                                    say(t.no_sound, app);
                                }
                            }
                            _ if press(&|n| hang(n, app)) => {
                                hanging = Some(Instant::now() + HANGING);
                            }
                            _ => {
                                open(app);
                                say(t.finish, app);
                            }
                        }
                    }
                    Msg::Stop(done) => {
                        restore(&mut held);
                        let _ = done.send(());
                        return;
                    }
                }
            }

            let silent = state.live.as_ref().is_some_and(|l| l.silent);
            if state.follow(&with_own(&told, own.as_ref()), now) {
                hanging = None;
                if silent || state.live.is_some() {
                    restore(&mut held);
                }
                read_at = (seen && state.live.is_some()).then_some(now);
            }
            if read_at.is_some_and(|at| Instant::now() >= at) {
                read_at = None;
                if let Some(live) = &state.live {
                    let (app, silent) = (live.app, live.silent);
                    // It may have opened another output since. Nothing is held when the app itself
                    // cut its sound.
                    if silent && !held.is_empty() {
                        silence(app, &mut held);
                    }
                    if let Some(r) = reader.as_ref().filter(|_| seen) {
                        let windows: Vec<_> = shown(app).map(|w| (w, r.window(w))).collect();
                        state.read(&windows.iter().map(|w| &*w.1.nodes).collect::<Vec<_>>());
                        if let Some(live) = &mut state.live {
                            album.fill(&mut live.people, &windows);
                        }
                    }
                    if seen || silent {
                        read_at = Some(Instant::now() + READ);
                    }
                }
            }
            let changed = {
                let mut shared = shared.lock().unwrap();
                let changed = shared.ring != state.ring || shared.live != state.live;
                *shared = state.clone();
                changed
            };
            if changed {
                notify(News::Changed);
            }
        }
    }

    /// What may be told of a part around a call: no word that another person wrote.
    fn told(n: &Node) -> Option<String> {
        const WORDS: [&str; 14] = [
            "accept", "answer", "join", "declin", "reject", "ignor", "dismiss", "call", "appel",
            "refus", "rejet", "rejoin", "répond", "décroch",
        ];
        let name = n.name.to_lowercase();
        let (known, says) = (plain(&n.name), says(&n.name));
        let button = ACCEPT.contains(&&*known) || DECLINE.contains(&&*known);
        if !button && !says && !WORDS.iter().any(|w| name.contains(w) || n.id.contains(w)) {
            return None;
        }
        // Only the words above, and how long the rest is.
        let words: Vec<String> = (name.split_whitespace())
            .map(|w| match WORDS.iter().any(|x| w.contains(x)) {
                true => clean(w, 24),
                false => "?".repeat(w.chars().count().min(24)),
            })
            .collect();
        let name = if button { known } else { words.join(" ") };
        let id = n.id.replace(|c: char| c.is_ascii_digit(), "#");
        Some(format!("{:?} \"{name}\" id \"{id}\" says {says}", n.is))
    }

    /// `--probe-call-apps ring`: for 20 minutes, notes what changes about calls in the windows of
    /// the known apps and in the notifications, without a name. To be run before one rings.
    pub fn watch() {
        let log = |line: String| crate::log(&format!("ring probe: {line}"));
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let reader = match Reader::new() {
            Ok(r) => r,
            Err(e) => return log(format!("no reader: {}", e.code())),
        };
        log("ready".into());
        let mut before: HashMap<isize, (usize, Vec<String>)> = HashMap::new();
        let mut windows: Vec<(HWND, bool)> = vec![];
        let mut sounds = vec![];
        let began = Instant::now();
        let end = Instant::now() + Duration::from_secs(1200);
        while Instant::now() < end {
            let running = processes();
            let at = began.elapsed().as_secs();
            let heard: Vec<(&str, bool)> = (sessions().iter())
                .map(|s| {
                    (
                        owner(&running, s.process).map_or("other", |a| a.name(false)),
                        s.active,
                    )
                })
                .collect();
            if heard != sounds {
                log(format!("{at} s, sounds {heard:?}"));
                sounds = heard;
            }
            // Every window that comes, hides or shows. The other apps stay without a name.
            let all: Vec<(HWND, bool)> = (all_windows().into_iter())
                .map(|w| (w, on_screen(w)))
                .collect();
            for (w, on) in all.iter().filter(|w| !windows.contains(w)) {
                let path = shell::program(process(*w), false).unwrap_or_default();
                let system = path.to_lowercase().starts_with("c:\\windows\\");
                let app = owner(&running, process(*w)).map(|a| a.name(false).to_string());
                let Some(name) = app.or(system.then(|| stem(&path))) else {
                    continue;
                };
                let mut r = RECT::default();
                let _ = unsafe { GetWindowRect(*w, &mut r) };
                let (wide, high) = (r.right - r.left, r.bottom - r.top);
                let class = class(*w);
                if *on || !windows.is_empty() {
                    log(format!(
                        "{at} s, window of {name}: {class}, {wide}x{high}, shown {on}"
                    ));
                }
            }
            windows = all;
            for w in all_windows().into_iter().filter(|w| on_screen(*w)) {
                let (class, app) = (class(w), owner(&running, process(w)));
                let toast = matches!(Place::of(w), Some(Place::Toast(_)));
                if app.is_none() && !toast {
                    continue;
                }
                let start = Instant::now();
                let seen = reader.window(w);
                let ms = start.elapsed().as_millis();
                let parts: Vec<String> = seen.nodes.iter().filter_map(told).take(60).collect();
                let now = (seen.nodes.len(), parts);
                if before.get(&(w.0 as isize)) == Some(&now) {
                    continue;
                }
                let parts = &now.1;
                let known = before.get(&(w.0 as isize)).is_some_and(|b| b.1 == *parts);
                let mut r = RECT::default();
                let _ = unsafe { GetWindowRect(w, &mut r) };
                log(format!(
                    "{at} s, {} {class}, {}x{}, {} parts in {ms} ms, small {}, both buttons {}, together {}",
                    app.map_or("notifications", |a| a.name(false)),
                    r.right - r.left,
                    r.bottom - r.top,
                    seen.nodes.len(),
                    Place::of(w).is_some(),
                    accept(&seen.nodes).is_some() && decline(&seen.nodes).is_some(),
                    around(&seen.nodes).is_some(),
                ));
                for part in parts.iter().filter(|_| !known) {
                    log(format!("  {part}"));
                }
                before.insert(w.0 as isize, now);
                if let Some(app) = native(w) {
                    let start = Instant::now();
                    let asked = reader.ask(w);
                    log(format!(
                        "  asked in {} ms: {asked:?}",
                        start.elapsed().as_millis()
                    ));
                    if let Some(held) = around(&seen.nodes) {
                        let part: Vec<Node> = held.iter().map(|i| seen.nodes[*i].clone()).collect();
                        let ring = ringing(&part, app, "", false);
                        let who = ring.as_ref().map(|r| r.caller.clone()).unwrap_or_default();
                        log(format!("  a call of {} letters", who.chars().count()));
                    }
                }
            }
            std::thread::sleep(Duration::from_millis(700));
        }
        log("done".into());
    }

    /// `--probe-call-apps`: which known apps run, and what would be recognised in their windows and
    /// in the notifications on the screen, to be run while one rings or is in a call. Logs counts
    /// and names of the known buttons only, and presses nothing.
    pub fn probe() {
        let log = |line: String| crate::log(&format!("call apps probe: {line}"));
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let reader = match Reader::new() {
            Ok(r) => r,
            Err(e) => return log(format!("no reader: {}", e.code())),
        };
        let running = processes();
        let sounds = sessions();
        let report = |what: String, nodes: &[Node], hang: Option<usize>| {
            let buttons = nodes.iter().filter(|n| n.is == Is::Button).count();
            let yes = |b: Option<usize>| if b.is_some() { "yes" } else { "no" };
            let mute = button(nodes, &[MUTE, UNMUTE], &MUTE_IDS);
            log(format!(
                "{what}: {} nodes, {buttons} buttons, accept {}, decline {}, hang up {}, mute {}, people {}",
                nodes.len(),
                yes(accept(nodes)),
                yes(decline(nodes)),
                yes(hang),
                yes(mute),
                people(nodes).map_or(0, |p| p.len()),
            ));
        };
        for app in &APPS {
            let of = |id: u32| owner(&running, id).is_some_and(|a| a == app);
            let count = running.keys().filter(|id| of(**id)).count();
            if count == 0 {
                continue;
            }
            let sounds = sounds.iter().filter(|s| of(s.process)).count();
            log(format!(
                "{}: {count} processes, {sounds} sounds",
                app.name(false)
            ));
            for w in shown(app) {
                // A browser only builds what it tells once it was asked.
                reader.window(w);
                std::thread::sleep(Duration::from_millis(700));
                let start = Instant::now();
                let nodes = reader.window(w).nodes;
                let ms = start.elapsed().as_millis();
                let small = matches!(Place::of(w), Some(Place::Window(..)));
                let what = format!("  window, small {small}, {ms} ms");
                report(what, &nodes, hang(&nodes, app));
                if native(w).is_some() {
                    let start = Instant::now();
                    let asked = reader.ask(w);
                    let ms = start.elapsed().as_millis();
                    log(format!("  asked in {ms} ms: in a call, may ring {asked:?}"));
                }
            }
        }
        let calls = CallApps::start(false, |_| ());
        calls.set_seen(true);
        std::thread::sleep(Duration::from_secs(4));
        log(match calls.state().live {
            Some(l) => {
                let (people, photos) = match &l.people {
                    People::Names(all) => {
                        (all.len(), all.iter().filter(|p| p.photo.is_some()).count())
                    }
                    _ => (0, 0),
                };
                format!(
                    "the island shows a call of {}: muted {:?}, silent {}, people {people}, photos {photos}",
                    l.app.name(false),
                    l.muted,
                    l.silent
                )
            }
            None => "the island shows no call".into(),
        });
        drop(calls);
        log("notifications for 60 s: make one ring now".into());
        let _hooks = [EVENT_OBJECT_SHOW, EVENT_OBJECT_UNCLOAKED].map(Hook::new);
        let end = Instant::now() + Duration::from_secs(60);
        while Instant::now() < end && panel::wait(Some(end - Instant::now())).is_some() {
            for place in SHOWN.take().into_iter().filter_map(Place::of) {
                for wait in LOOKS {
                    std::thread::sleep(Duration::from_millis(wait));
                    let seen = reader.window(place.window());
                    let what = match place {
                        Place::Toast(_) => {
                            let toasts = seen.nodes.iter().filter(|n| n.id.contains("ToastView"));
                            format!("notifications, {} views", toasts.count())
                        }
                        Place::Window(_, app) => format!("new window of {}", app.name(false)),
                    };
                    report(what, &seen.nodes, None);
                    if let Some((ring, _)) = reader.ring(place) {
                        let (app, known) = (ring.app.name(false), !ring.caller.is_empty());
                        let (kind, b) = (ring.kind, ring.buttons);
                        log(format!(
                            "  rings: {app}, {kind:?}, caller {known}, buttons {b}"
                        ));
                        break;
                    }
                }
            }
        }
        log("done".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn n(is: Is, name: &str) -> Node {
        Node {
            is,
            name: name.into(),
            ..Default::default()
        }
    }

    fn app(name: &str) -> &'static App {
        App::of(name).unwrap()
    }

    #[test]
    fn apps_by_all_their_names() {
        for (name, found) in [
            ("Discord", "Discord"),
            ("MSTeams", "Teams"),
            ("ms-teams", "Teams"),
            ("WhatsApp.Root", "WhatsApp"),
            ("WhatsAppDesktop", "WhatsApp"),
            ("YourPhone", "Mobile connecté"),
        ] {
            assert_eq!(app(name).name(true), found);
        }
        assert_eq!(app("yourphone").name(false), "Phone Link");
        assert!(App::of("chrome").is_none() && App::of("").is_none());
    }

    #[test]
    fn buttons_by_their_whole_name() {
        let nodes = [
            n(Is::Text, "Accept"),
            n(Is::Button, "Accept the terms"),
            n(Is::Button, "Accept with video"),
            n(Is::Button, "Accept with audio (Ctrl+Shift+S)"),
            n(Is::Button, "Refuser"),
        ];
        assert_eq!(accept(&nodes), Some(3), "the voice before the camera");
        assert_eq!(decline(&nodes), Some(4));
        assert_eq!(
            accept(&[n(Is::Button, "Accepter l’appel\u{a0}")]),
            Some(0),
            "the other apostrophe"
        );
        // Signing out must never pass for hanging up.
        let out = [n(Is::Button, "Se déconnecter"), n(Is::Button, "Quitter")];
        assert_eq!(hang(&out, app("discord")), None);
        assert_eq!(hang(&out, app("teams")), Some(1));
        assert_eq!(hang(&out, app("whatsapp")), None);
        let id = Node {
            id: "hangup-button".into(),
            ..n(Is::Button, "Auflegen")
        };
        assert_eq!(hang(&[id], app("teams")), Some(0));
    }

    #[test]
    fn mute_only_beside_the_end_of_the_call() {
        let zoom = app("zoom");
        let (end, is) = (n(Is::Button, "End, Alt+Q"), Is::Button);
        assert_eq!(mute(&[n(is, "Mute")], zoom), None);
        let muted = |name| mute(&[end.clone(), n(is, name)], zoom);
        assert_eq!(muted("Mute, currently unmuted, Alt+A"), Some((1, false)));
        assert_eq!(muted("Unmute, currently muted, Alt+A"), Some((1, true)));
        assert_eq!(muted("Mute notifications"), None);
        let down = Node {
            on: Some(true),
            ..n(is, "Mute")
        };
        assert_eq!(mute(&[end, down], zoom), Some((1, true)));
    }

    #[test]
    fn a_notification_rings() {
        let nodes = [
            n(Is::Other, ""),
            n(Is::Text, "WhatsApp"),
            n(Is::Text, "12:05"),
            n(Is::Text, "Daniel"),
            n(Is::Text, "Appel vidéo entrant"),
            n(Is::Button, "Accepter"),
            n(Is::Button, "Refuser"),
        ];
        let whatsapp = sender(&nodes, "").unwrap();
        let ring = ringing(&nodes, whatsapp, "", true).unwrap();
        assert_eq!(whatsapp.name(true), "WhatsApp");
        assert_eq!((&*ring.caller, ring.kind), ("Daniel", Kind::Video));
        assert!(ring.buttons);
        // Without its buttons, it can only be opened.
        let ring = ringing(&nodes[..6], whatsapp, "", true).unwrap();
        assert!(!ring.buttons);
        assert!(ringing(&nodes[..4], whatsapp, "", true).is_none());
        assert!(ringing(&nodes[..6], whatsapp, "", false).is_none());
        let title = "New notification from Phone Link, Daniel, Incoming call";
        assert_eq!(sender(&[], title).unwrap().name(false), "Phone Link");
        assert!(sender(&nodes[3..], "Mail").is_none());
    }

    #[test]
    fn a_window_rings_with_the_name_of_who_calls() {
        let nodes = [
            n(Is::Button, "Accept"),
            n(Is::Button, "Decline"),
            n(Is::Text, "is calling you..."),
        ];
        let ring = ringing(&nodes, app("telegram"), "Camille", false).unwrap();
        assert_eq!((&*ring.caller, ring.kind), ("Camille", Kind::Unknown));
    }

    #[test]
    fn who_calls() {
        for (text, name) in [
            ("Daniel is calling", "Daniel"),
            ("Appel entrant de Zoé", "Zoé"),
            ("Incoming video call from Ana Ruiz", "Ana Ruiz"),
            ("Incoming call", ""),
            ("Noé", "Noé"),
            // Longer in lower case.
            ("İ is calling", "İ is calling"),
        ] {
            assert_eq!(who(text), name);
        }
    }

    #[test]
    fn hostile_texts_are_tamed() {
        assert_eq!(clean("a\u{202e}b\r\n\tc\0 d", 60), "ab c d");
        assert_eq!(clean(&"é".repeat(100_000), 40).chars().count(), 40);
        for text in ["", "is calling", "(", ",", "é is calling é", "\u{202e}"] {
            who(text);
            plain(text);
            sender(&[n(Is::Text, text)], text);
            ringing(&[n(Is::Text, text)], app("slack"), text, true);
        }
    }

    #[test]
    fn people_of_their_list_only() {
        let at = |parent, is, name| Node {
            parent,
            ..n(is, name)
        };
        let nodes = [
            at(0, Is::Other, ""),
            at(0, Is::List, "Discussions"),
            at(0, Is::List, "Participants panel"),
            at(1, Is::Item, "Équipe"),
            at(2, Is::Other, ""),
            at(4, Is::Item, "Camille (Host), muted"),
            at(4, Is::Item, "Noé, unmuted"),
            at(4, Is::Item, "Noé, camera off"),
        ];
        let names = people(&nodes).unwrap().into_iter().map(|p| p.name);
        assert_eq!(names.collect::<Vec<_>>(), ["Camille", "Noé"]);
        assert_eq!(people(&nodes[..4]), None);
        assert_eq!(people(&[at(0, Is::List, "Participants")]), None);
    }

    #[test]
    fn the_window_of_discord() {
        let part = |parent, is, name, id: &str, on| Node {
            parent,
            id: id.into(),
            on,
            ..n(is, name)
        };
        let nodes = [
            part(0, Is::Other, "", "", None),
            part(0, Is::List, "", "user-panels", None),
            part(0, Is::Button, "Disconnect", "", None),
            part(0, Is::List, "", "dm-call-avatars", None),
            part(1, Is::Button, "Trennen", LEAVE_ID, None),
            part(1, Is::Button, "Stumm", "user-panel-mute", Some(true)),
            part(1, Is::Button, "Taub", DEAFEN_ID, Some(false)),
            part(3, Is::Item, "", "", None),
            part(7, Is::Button, "camille, Muet", "dm-call-avatar-79", None),
        ];
        assert_eq!(hang(&nodes, app("discord")), Some(4), "in any language");
        assert_eq!(mute(&nodes, app("discord")), Some((5, true)));
        assert_eq!(deafen(&nodes), Some((6, false)));
        let camille = &people(&nodes).unwrap()[0];
        assert_eq!((&*camille.name, &*camille.id), ("camille", "79"));
    }

    #[test]
    fn a_call_rings_among_other_things() {
        let at = |parent, is, name| Node {
            parent,
            ..n(is, name)
        };
        let mut nodes = vec![
            at(0, Is::Other, ""),
            at(0, Is::Text, "Messages privés"),
            at(0, Is::Button, "Accepter"),
            at(0, Is::Other, ""),
            at(3, Is::Text, "Camille"),
            at(3, Is::Text, "Appel entrant…"),
            at(3, Is::Other, ""),
            at(6, Is::Button, "Refuser"),
            at(6, Is::Button, "Accepter"),
        ];
        let held = around(&nodes).unwrap();
        assert_eq!(held, [3, 4, 5, 6, 7, 8]);
        let part: Vec<Node> = held.iter().map(|i| nodes[*i].clone()).collect();
        let ring = ringing(&part, app("discord"), "", false).unwrap();
        assert_eq!((&*ring.caller, ring.buttons), ("Camille", true));
        nodes[5].name = "Demande d'ami".into();
        assert_eq!(around(&nodes), None);
        assert_eq!(around(&[]), None);
    }

    #[test]
    fn a_call_read_in_a_window_stays_the_same() {
        let start = Instant::now();
        let call = |app: &str, s| Call {
            app: app.into(),
            since: start + Duration::from_secs(s),
        };
        let own = Some((app("discord"), start));
        let told = [call("Discord", 5), call("chrome", 6)];
        assert_eq!(with_own(&told, None), told);
        let all = [call("chrome", 6), call("discord", 0)];
        assert_eq!(with_own(&told, own.as_ref()), all);
    }

    #[test]
    fn a_call_rings_in_the_page_of_discord() {
        let in_ = |parent, is, name: &str| Node {
            parent,
            ..n(is, name)
        };
        let mut all = vec![
            in_(0, Is::Other, "Amis - Discord"),
            in_(0, Is::Button, "Ignorer"),
            in_(0, Is::Button, "Accepter"),
            in_(0, Is::Other, "Camille Dupont, appel entrant"),
            in_(3, Is::Text, "Camille"),
            in_(3, Is::Button, "Se joindre à l'appel"),
            in_(3, Is::Button, "Ignorer"),
        ];
        assert_eq!(around(&all), Some(vec![3, 5, 6]));
        let ring = ringing(&all[3..], FIRST, "", false).unwrap();
        assert_eq!((&*ring.caller, ring.buttons), ("Camille", true));
        all[4].name.clear();
        let ring = ringing(&all[3..], FIRST, "", false).unwrap();
        assert_eq!(ring.caller, "Camille Dupont");
        // Its box is flat, and what tells who calls is far away.
        let all = [
            in_(0, Is::Other, "Discord"),
            in_(0, Is::Text, "Mon pseudo"),
            in_(0, Is::Button, "Rejoindre l'appel vidéo"),
            in_(0, Is::Button, "Se joindre à l'appel"),
            in_(0, Is::Button, "Ignorer"),
            in_(
                0,
                Is::Other,
                "Camille (message privé), appel entrant, en ligne",
            ),
        ];
        let part = around(&all).unwrap();
        assert_eq!(part, [5, 3, 4]);
        let part: Vec<Node> = part.into_iter().map(|i| all[i].clone()).collect();
        let ring = ringing(&part, FIRST, "", false).unwrap();
        assert_eq!((&*ring.caller, ring.buttons), ("Camille", true));
        assert_eq!((accept(&part), decline(&part)), (Some(1), Some(2)));
        // Once declined, the first button stays.
        assert_eq!(around(&all[..4]), None);
        // A friend, not a call.
        let all = [
            in_(0, Is::Other, "Amis - Discord"),
            in_(0, Is::Button, "Ignorer"),
            in_(0, Is::Button, "Accepter"),
        ];
        assert_eq!(decline(&all), None);
        assert_eq!(around(&all), None);
    }

    #[test]
    fn the_page_of_discord_in_a_call() {
        let mut all = vec![
            n(Is::Other, "Discord"),
            n(Is::Button, "Rendre muet"),
            n(Is::Button, "Déconnecter"),
            n(Is::Button, "Mettre en sourdine"),
        ];
        assert!(in_call(&all));
        assert_eq!(hang(&all, FIRST), Some(2));
        assert_eq!(mute(&all, FIRST), Some((1, false)));
        assert_eq!(deafen(&all), None, "it does not tell whether it is cut");
        all[3].on = Some(false);
        assert_eq!(deafen(&all), Some((3, false)));
        all[2].name = "Se déconnecter".into();
        assert!(!in_call(&all));
        all.remove(1);
        all[1].name = "Déconnecter".into();
        assert!(!in_call(&all), "an account");
    }

    #[test]
    fn an_ignored_call_stays_hidden_until_it_is_over() {
        let ring = |caller: &str| Ring {
            app: FIRST,
            caller: caller.into(),
            kind: Kind::Voice,
            buttons: true,
        };
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let mut state = State::default();
        state.set_ring(Some(ring("Camille")), at(0));
        state.ignore(at(0));
        assert_eq!(state.ring, None);
        // Seen again and again, here or in a notification that does not say who calls.
        for (s, caller) in [(3, "Camille"), (7, ""), (11, "Camille")] {
            state.set_ring(Some(ring(caller)), at(s));
            assert_eq!(state.ring, None, "{s}");
        }
        state.set_ring(Some(ring("Alex")), at(12));
        assert!(state.ring.is_some());
        state.set_ring(None, at(13));
        // Camille calls again.
        state.set_ring(Some(ring("Camille")), at(20));
        assert!(state.ring.is_some());
    }

    #[test]
    fn from_ringing_to_the_end() {
        let start = Instant::now();
        let at = |s| start + Duration::from_secs(s);
        let call = |app: &str, since| Call {
            app: app.into(),
            since,
        };
        let ring = |app| Ring {
            app,
            caller: "Daniel".into(),
            kind: Kind::Voice,
            buttons: true,
        };
        let mut s = State::default();
        // A room that was open before does not end what rings.
        let room = call("Discord", at(0));
        assert!(s.follow(&[room.clone(), call("chrome", at(1))], at(1)));
        s.set_ring(Some(ring(app("whatsapp"))), at(5));
        assert!(!s.follow(std::slice::from_ref(&room), at(6)));
        assert!(s.ring.is_some());
        let both = [room.clone(), call("WhatsApp.Root", at(9))];
        assert!(s.follow(&both, at(9)));
        assert_eq!(s.ring, None, "answered");
        let live = s.live.as_mut().unwrap();
        assert_eq!((live.app.name(true), &*live.caller), ("WhatsApp", "Daniel"));
        live.silent = true;
        assert!(!s.follow(&both, at(10)));
        assert!(s.live.as_ref().unwrap().silent);
        // Back to the room, which is another call.
        assert!(s.follow(&[room], at(60)));
        let live = s.live.as_ref().unwrap();
        assert_eq!((live.app.name(true), live.silent), ("Discord", false));
        assert!(live.caller.is_empty());
        assert!(s.follow(&[], at(61)) && s.live.is_none());
        // Declined, then a call made long after: it is not from the same one.
        s.set_ring(Some(ring(app("zoom"))), at(70));
        s.set_ring(None, at(75));
        s.follow(&[call("Zoom", at(120))], at(120));
        assert!(s.live.as_ref().unwrap().caller.is_empty());
    }

    #[test]
    fn reading_says_when_the_people_are_not_shown() {
        let mut s = State::default();
        s.read(&[]);
        let since = Instant::now();
        let app = "Discord".into();
        s.follow(&[Call { app, since }], since);
        assert_eq!(s.live.as_ref().unwrap().people, People::Unknown);
        let room = vec![n(Is::Button, "Disconnect"), n(Is::Button, "Unmute")];
        s.read(&[&[], &room]);
        let live = s.live.unwrap();
        assert_eq!((live.muted, live.people), (Some(true), People::Hidden));
    }

    #[test]
    fn the_microphone_ends_as_the_user_asked() {
        for (cut, app, steps) in [
            (Some(false), Some(false), (false, true)),
            (Some(false), Some(true), (false, true)),
            (Some(false), None, (true, false)),
            (Some(true), None, (true, false)),
            (Some(true), Some(true), (true, true)),
            (Some(true), Some(false), (true, false)),
        ] {
            assert_eq!(mute_steps(cut, app), steps);
        }
    }

    #[test]
    fn a_page_belongs_to_the_app_that_started_it() {
        let all = [
            (1, (0, "explorer.exe")),
            (2, (1, "ms-teams.exe")),
            (3, (2, "msedgewebview2.exe")),
            (4, (3, "msedgewebview2.exe")),
            (5, (5, "loop.exe")),
        ];
        let all: HashMap<_, _> = (all.into_iter())
            .map(|(id, (parent, name))| (id, (parent, name.to_string())))
            .collect();
        assert_eq!(owner(&all, 4), App::of("teams"));
        assert_eq!(owner(&all, 1), None);
        assert_eq!(owner(&all, 5), None);
        assert_eq!(owner(&all, 9), None);
    }
}
