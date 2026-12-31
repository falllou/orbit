//! The settings window. It knows no option: it shows a description and reports what changes.
//!
//! ```ignore
//! // A module describes its options with their current values…
//! fn section(config: &Config, french: bool) -> Section {
//!     let say = |fr, en| if french { fr } else { en };
//!     Section::new(Page::Streaming, "OBS", vec![
//!         Row::new("obs.on", say("Suivre OBS", "Follow OBS"), Kind::Switch(config.bool("obs.on", false))),
//!         Row::new("obs.password", say("Mot de passe", "Password"), Kind::Secret { set: config.has_secret("obs.password") }),
//!         Row::new("obs.start", say("Démarrer", "Start"), Kind::Keys(config.text("obs.start", "Ctrl+Alt+R"))),
//!     ])
//! }
//! // …the island shows them all, and hears each change on the thread of the window.
//! let window = Window::open(french, sections, move |event| { tell.send(event); wake(); })?;
//! match event {
//!     Event::Change(change) => {
//!         let done = config.apply(&change);
//!         window.update(sections);
//!         if let Err(problem) = done { window.fail(&change.id, problem.text(french)); }
//!     }
//!     Event::Closed => drop(window),
//! }
//! ```
//! Keyboard: Tab and Up/Down move, Space or Enter acts, Left/Right changes a value, Ctrl+F
//! searches, Escape goes back, then closes.

use crate::config;
use crate::hotkeys::Shortcut;
use crate::json::Json;
use crate::logic::Rect;
use crate::look::{Look, Theme, parse_rgb};
use crate::music::{BARS, Bar, VISUALS, Visual};
use std::ops::Range;

/// In the order of the window. A page without any row is not shown.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Page {
    General,
    Access,
    Look,
    Island,
    Taskbar,
    Tabs,
    Widgets,
    Wallpaper,
    Streaming,
    Games,
    Agents,
    Tools,
    Shortcuts,
    About,
}

impl Page {
    /// With their names in French and in English.
    const ALL: [(Page, &str, &str); 14] = [
        (Page::General, "Général", "General"),
        (Page::Access, "Accessibilité", "Accessibility"),
        (Page::Look, "Apparence", "Appearance"),
        (Page::Island, "Îlot", "Island"),
        (Page::Taskbar, "Barre des tâches", "Taskbar"),
        (Page::Tabs, "Onglets", "Tabs"),
        (Page::Widgets, "Widgets", "Widgets"),
        (Page::Wallpaper, "Fond d'écran", "Wallpaper"),
        (Page::Streaming, "Streaming", "Streaming"),
        (Page::Games, "Jeux", "Games"),
        (Page::Agents, "Agents IA", "AI agents"),
        (Page::Tools, "Outils", "Tools"),
        (Page::Shortcuts, "Raccourcis", "Shortcuts"),
        (Page::About, "À propos", "About"),
    ];

    fn name(self, french: bool) -> &'static str {
        let (_, fr, en) = Page::ALL[self as usize];
        if french { fr } else { en }
    }
}

/// A group of rows, under its title in the page.
#[derive(Clone, Debug, PartialEq)]
pub struct Section {
    pub page: Page,
    pub title: String,
    pub rows: Vec<Row>,
    /// What it does cannot be undone: its title and buttons are red.
    pub danger: bool,
}

impl Section {
    pub fn new(page: Page, title: &str, rows: Vec<Row>) -> Section {
        Section {
            page,
            title: title.into(),
            rows,
            danger: false,
        }
    }

    pub fn danger(mut self) -> Section {
        self.danger = true;
        self
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Name of the setting, unique in the window: `module.option`.
    pub id: String,
    pub label: String,
    /// A smaller line below the label. May be empty.
    pub help: String,
    pub kind: Kind,
    /// Shown, but without effect for now: it cannot be changed.
    pub off: bool,
}

impl Row {
    pub fn new(id: &str, label: &str, kind: Kind) -> Row {
        Row {
            id: id.into(),
            label: label.into(),
            help: String::new(),
            kind,
            off: false,
        }
    }

    pub fn help(mut self, text: &str) -> Row {
        self.help = text.into();
        self
    }

    /// Greyed out when `applies` is false.
    pub fn when(mut self, applies: bool) -> Row {
        self.off = !applies;
        self
    }
}

/// What a row holds, with its current value. The value of its changes is in brackets.
#[derive(Clone, Debug, PartialEq)]
pub enum Kind {
    /// [Bool]
    Switch(bool),
    /// Pairs of a value and its name. [String: the value]
    Choice {
        now: String,
        options: Vec<(String, String)>,
    },
    /// [Number]
    Slider {
        now: f64,
        min: f64,
        max: f64,
        step: f64,
        /// Written after the number, with its space: `" ms"`.
        unit: String,
    },
    /// [String]
    Text(String),
    /// A colour such as `#3b82f6`, or empty. [String]
    Color(String),
    /// Only says whether there is one: the window never gets the text. [String, empty to forget it]
    // No module has one for now: the password of OBS is asked in its own window.
    #[allow(dead_code)]
    Secret { set: bool },
    /// A shortcut such as `Ctrl+Alt+M`, as `hotkeys::Shortcut` writes it. [String, empty for none]
    Keys(String),
    /// Asks to press twice with `confirm`. [Null]
    Button { label: String, confirm: bool },
    /// Asks for a JSON file, to write or to read. [String: its path]
    File { label: String, save: bool },
    /// Cannot be changed.
    Info(String),
}

impl Kind {
    /// A few short options, all shown at once.
    fn pills(&self) -> bool {
        matches!(self, Kind::Choice { options, .. } if (2..=5).contains(&options.len())
            && options.iter().map(|o| o.1.chars().count()).sum::<usize>() <= 60)
    }
}

/// The dots under which a colour is written. The first one is no colour.
const SWATCHES: [&str; 8] = [
    "", "#ff7a70", "#ff9f43", "#ffd166", "#62d49b", "#5cc8ee", "#8c9bff", "#d98cff",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Change {
    pub id: String,
    pub value: Json,
    /// To be kept out of the readable settings.
    pub secret: bool,
    /// A slider still held: another change follows.
    pub live: bool,
}

impl Default for Change {
    fn default() -> Change {
        Change {
            id: String::new(),
            value: Json::Null,
            secret: false,
            live: false,
        }
    }
}

pub enum Event {
    Change(Change),
    /// By the user. Drop the `Window`.
    Closed,
}

const BACK: u16 = 0x08;
const TAB: u16 = 0x09;
const ENTER: u16 = 0x0d;
const ESCAPE: u16 = 0x1b;
const SPACE: u16 = 0x20;
const PAGE_UP: u16 = 0x21;
const PAGE_DOWN: u16 = 0x22;
const END: u16 = 0x23;
const HOME: u16 = 0x24;
const LEFT: u16 = 0x25;
const UP: u16 = 0x26;
const RIGHT: u16 = 0x27;
const DOWN: u16 = 0x28;
const DELETE: u16 = 0x2e;

/// Modifiers held with a key.
const ALT: u32 = 1;
const CTRL: u32 = 2;
const SHIFT: u32 = 4;
const WIN: u32 = 8;

/// `None` for what cannot be a shortcut for all apps, such as a modifier alone or a letter.
fn keys_text(key: u16, held: u32) -> Option<String> {
    let text = Shortcut {
        ctrl: held & CTRL != 0,
        alt: held & ALT != 0,
        shift: held & SHIFT != 0,
        win: held & WIN != 0,
        key,
    }
    .to_string();
    Shortcut::parse(&text).map(|_| text)
}

/// Lower case, without accents.
fn fold(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars().flat_map(char::to_lowercase) {
        match c {
            'à'..='å' | 'ā' | 'ă' | 'ą' => out.push('a'),
            'ç' | 'ć' | 'č' => out.push('c'),
            'è'..='ë' | 'ē' | 'ę' | 'ě' => out.push('e'),
            'ì'..='ï' | 'ī' => out.push('i'),
            'ñ' | 'ń' => out.push('n'),
            'ò'..='ö' | 'ø' | 'ō' => out.push('o'),
            'ù'..='ü' | 'ū' => out.push('u'),
            'ý' | 'ÿ' => out.push('y'),
            'œ' => out += "oe",
            'æ' => out += "ae",
            '’' => out.push('\''),
            // An accent written apart from its letter.
            '\u{300}'..='\u{36f}' => {}
            c => out.push(c),
        }
    }
    out
}

/// A line of text being edited.
#[derive(Clone, Debug, Default, PartialEq)]
struct Field {
    text: String,
    /// Places in bytes: the selection goes from one to the other.
    caret: usize,
    anchor: usize,
}

impl Field {
    const MAX: usize = 4096;

    /// All selected, so that typing replaces it.
    fn new(text: &str) -> Field {
        Field {
            text: text.into(),
            caret: text.len(),
            anchor: 0,
        }
    }

    fn selection(&self) -> Range<usize> {
        self.caret.min(self.anchor)..self.caret.max(self.anchor)
    }

    fn insert(&mut self, text: &str) {
        let clean: String = text.chars().filter(|c| !c.is_control()).collect();
        let range = self.selection();
        if self.text.len() - range.len() + clean.len() > Self::MAX {
            return;
        }
        self.text.replace_range(range.clone(), &clean);
        self.move_to(range.start + clean.len(), false);
    }

    fn move_to(&mut self, place: usize, extend: bool) {
        self.caret = place;
        if !extend {
            self.anchor = place;
        }
    }

    fn before(&self) -> usize {
        let last = self.text[..self.caret].char_indices().next_back();
        last.map_or(0, |(i, _)| i)
    }

    fn after(&self) -> usize {
        let next = self.text[self.caret..].chars().next();
        self.caret + next.map_or(0, char::len_utf8)
    }

    /// False when the key means nothing to a text.
    fn key(&mut self, key: u16, held: u32) -> bool {
        let extend = held & SHIFT != 0;
        let range = self.selection();
        let place = match key {
            LEFT if !range.is_empty() && !extend => range.start,
            RIGHT if !range.is_empty() && !extend => range.end,
            LEFT => self.before(),
            RIGHT => self.after(),
            HOME => 0,
            END => self.text.len(),
            BACK | DELETE => {
                if range.is_empty() {
                    self.anchor = if key == BACK {
                        self.before()
                    } else {
                        self.after()
                    };
                }
                self.insert("");
                return true;
            }
            _ => return false,
        };
        self.move_to(place, extend);
        true
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Node {
    Search,
    Page(Page),
    /// Shows the island of the preview closed or open.
    Preview,
    /// Section, then row in it.
    Row(usize, usize),
    Close,
}

/// A part of a row under the pointer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Part {
    Row,
    Control,
    Option(usize),
}

/// What the window has to do once the event is handled.
#[derive(Debug, PartialEq)]
enum Effect {
    Change(Change),
    Copy(String),
    Paste,
    File {
        id: String,
        save: bool,
    },
    /// Pressed at this point of the header.
    DragWindow(f32, f32),
    Close,
}

/// Width, size of the letters, bold: gives the size of a text on as many lines as it takes.
type Measure<'a> = &'a dyn Fn(&str, f32, f32, bool) -> (f32, f32);

/// A row on the screen.
#[derive(Clone, Debug)]
struct Item {
    section: usize,
    row: usize,
    /// Room for the title of the section and its line, above its first row found.
    heading: Option<Rect>,
    all: Rect,
    label: Rect,
    help: Rect,
    error: Rect,
    control: Rect,
    options: Vec<Rect>,
}

const NOWHERE: Rect = Rect {
    x: 0.0,
    y: 0.0,
    w: 0.0,
    h: 0.0,
};
const HEAD: f32 = 64.0;
/// A page in the list, and the step between two.
const PAGE_H: f32 = 45.0;
const PAGE_STEP: f32 = 47.0;
/// Where the list of pages starts.
const PAGES: f32 = 130.0;
const LINE: f32 = 34.0;
/// Between a text and its control, and above and below a row.
const GAP: f32 = 33.0;
const PAD: f32 = 18.0;
const HEADING: f32 = 58.0;
const TITLE: f32 = 17.5;
/// Letters inside the controls.
const VALUE: f32 = 15.5;
const SMALL: f32 = 15.0;
const PREVIEW: f32 = 261.0;
/// What fades out at the bottom of the page.
const FADE: f32 = 56.0;

struct Ui {
    french: bool,
    sections: Vec<Section>,
    page: Page,
    /// The preview shows the island open.
    open: bool,
    query: Field,
    focus: Node,
    /// The text of the row that has the focus, if it holds one.
    edit: Field,
    /// The row that has the focus is open (choice), listening (keys) or waiting for the second
    /// press (button).
    busy: bool,
    /// The option pointed at in an open choice.
    pick: usize,
    errors: Vec<(String, String)>,
    pressed: Option<(Node, Part)>,
    /// A slider follows the pointer.
    sliding: bool,
    hover: Option<(Node, Part)>,
    /// The keyboard was used last: the focus has to show.
    ring: bool,
    scroll: f32,
    /// Bring the focused row into view at the next layout.
    follow: bool,
    /// Where a text was clicked, until the layout tells between which letters.
    click: Option<f32>,
    size: (f32, f32),
    total: f32,
    preview: Option<Rect>,
    /// Name of the page, with the small line above.
    title: Rect,
    items: Vec<Item>,
    effects: Vec<Effect>,
}

impl Ui {
    fn new(french: bool, sections: Vec<Section>) -> Ui {
        Ui {
            french,
            sections,
            page: Page::General,
            open: true,
            query: Field::default(),
            focus: Node::Search,
            edit: Field::default(),
            busy: false,
            pick: 0,
            errors: vec![],
            pressed: None,
            sliding: false,
            hover: None,
            ring: false,
            scroll: 0.0,
            follow: false,
            click: None,
            size: (0.0, 0.0),
            total: 0.0,
            preview: None,
            title: NOWHERE,
            items: vec![],
            effects: vec![],
        }
    }

    fn say<'a>(&self, fr: &'a str, en: &'a str) -> &'a str {
        if self.french { fr } else { en }
    }

    fn row(&self, node: Node) -> Option<&Row> {
        match node {
            Node::Row(s, r) => self.sections.get(s)?.rows.get(r),
            _ => None,
        }
    }

    /// To change its value: `None` for a row that is off.
    fn row_mut(&mut self, node: Node) -> Option<&mut Row> {
        match node {
            Node::Row(s, r) => {
                let row = self.sections.get_mut(s)?.rows.get_mut(r)?;
                (!row.off).then_some(row)
            }
            _ => None,
        }
    }

    fn pages(&self) -> Vec<Page> {
        let has = |p: &Page| {
            let mut all = self.sections.iter();
            all.any(|s| s.page == *p && !s.rows.is_empty())
        };
        Page::ALL.iter().map(|p| p.0).filter(has).collect()
    }

    fn previews(&self) -> bool {
        !self.searching() && matches!(self.page, Page::Look | Page::Island)
    }

    fn is_text(&self, node: Node) -> bool {
        let kind = self.row(node).map(|r| &r.kind);
        matches!(
            kind,
            Some(Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. })
        )
    }

    /// Waits for the keys of a shortcut.
    fn listening(&self) -> bool {
        let kind = self.row(self.focus).map(|r| &r.kind);
        self.busy && matches!(kind, Some(Kind::Keys(_)))
    }

    fn searching(&self) -> bool {
        !self.query.text.trim().is_empty()
    }

    /// The rows of the page, or all those that match the search.
    fn shown(&self) -> Vec<(usize, usize)> {
        let query = fold(&self.query.text);
        let words: Vec<&str> = query.split_whitespace().collect();
        let mut found = vec![];
        for (s, section) in self.sections.iter().enumerate() {
            for (r, row) in section.rows.iter().enumerate() {
                let here = if words.is_empty() {
                    section.page == self.page
                } else {
                    let page = section.page.name(self.french);
                    let mut text = [page, &section.title, &row.label, &row.help].join("\n");
                    if let Kind::Choice { options, .. } = &row.kind {
                        text.extend(options.iter().flat_map(|o| ["\n", &o.1]));
                    }
                    let text = fold(&text);
                    words.iter().all(|w| text.contains(w))
                };
                if here {
                    found.push((s, r));
                }
            }
        }
        found
    }

    /// Everything that takes the focus, in the order of Tab.
    fn nodes(&self) -> Vec<Node> {
        let mut nodes = vec![Node::Search];
        // Opening a page ends the search.
        if !self.searching() && self.pages().contains(&self.page) {
            nodes.push(Node::Page(self.page));
        }
        if self.previews() {
            nodes.push(Node::Preview);
        }
        let rows = self.shown().into_iter().map(|(s, r)| Node::Row(s, r));
        nodes.extend(rows.filter(|n| self.row(*n).is_some_and(|r| !r.off)));
        nodes.push(Node::Close);
        nodes
    }

    fn error(&self, id: &str) -> &str {
        let found = self.errors.iter().find(|e| e.0 == id);
        found.map_or("", |e| &e.1)
    }

    fn fail(&mut self, id: String, text: String) {
        self.errors.retain(|e| e.0 != id);
        self.errors.push((id, text));
        self.follow = true;
    }

    /// New values, or other rows. What the user is typing stays.
    fn update(&mut self, sections: Vec<Section>) {
        let old = self.row(self.focus).cloned();
        let typed = self.typed();
        self.sections = sections;
        let pages = self.pages();
        if !pages.contains(&self.page) {
            self.page = pages.first().copied().unwrap_or(Page::General);
        }
        if let Node::Page(_) = self.focus {
            self.focus = Node::Page(self.page);
        }
        let Some(old) = old else {
            return;
        };
        let all = self.sections.iter().enumerate();
        let place = all
            .flat_map(|(s, section)| (0..section.rows.len()).map(move |r| (s, r)))
            .find(|&(s, r)| self.sections[s].rows[r].id == old.id);
        let Some((s, r)) = place else {
            self.focus = Node::Page(self.page);
            (self.busy, self.sliding) = (false, false);
            return;
        };
        self.focus = Node::Row(s, r);
        let row = &mut self.sections[s].rows[r];
        if self.sliding {
            // The answer to an earlier place of the slider would pull it back.
            row.kind = old.kind;
        } else if std::mem::discriminant(&row.kind) != std::mem::discriminant(&old.kind) {
            self.busy = false;
        }
        if typed.is_none() {
            self.start_edit();
        }
        if let Some(Kind::Choice { options, .. }) = self.row(self.focus).map(|r| &r.kind) {
            self.pick = self.pick.min(options.len().saturating_sub(1));
        }
    }

    fn start_edit(&mut self) {
        self.edit = match self.row(self.focus).map(|r| &r.kind) {
            Some(Kind::Text(now) | Kind::Color(now)) => Field::new(now),
            _ => Field::default(),
        };
    }

    /// The text of the focused row, if the user changed it.
    fn typed(&self) -> Option<String> {
        let changed = match &self.row(self.focus)?.kind {
            Kind::Text(now) | Kind::Color(now) => *now != self.edit.text,
            Kind::Secret { .. } => !self.edit.text.is_empty(),
            _ => false,
        };
        changed.then(|| self.edit.text.clone())
    }

    fn commit(&mut self) {
        let Some(text) = self.typed() else {
            return;
        };
        let secret = match self.row_mut(self.focus).map(|r| &mut r.kind) {
            Some(Kind::Text(now) | Kind::Color(now)) => {
                now.clone_from(&text);
                false
            }
            Some(Kind::Secret { set }) => {
                *set = true;
                true
            }
            _ => return,
        };
        self.emit(self.focus, Json::String(text), secret, false);
        self.start_edit();
    }

    fn emit(&mut self, node: Node, value: Json, secret: bool, live: bool) {
        let Some(id) = self.row(node).map(|r| r.id.clone()) else {
            return;
        };
        self.errors.retain(|e| e.0 != id);
        self.effects.push(Effect::Change(Change {
            id,
            value,
            secret,
            live,
        }));
    }

    fn set_focus(&mut self, node: Node) {
        self.follow = true;
        if node == self.focus {
            return;
        }
        self.commit();
        self.busy = false;
        self.focus = node;
        match node {
            Node::Page(page) => self.open_page(page),
            Node::Search => self.query = Field::new(&self.query.text),
            _ => self.start_edit(),
        }
    }

    fn open_page(&mut self, page: Page) {
        self.page = page;
        self.query = Field::default();
        self.scroll = 0.0;
    }

    /// Moves the focus by one, around the window with `wrap`.
    fn step(&mut self, back: bool, wrap: bool) {
        let nodes = self.nodes();
        let now = nodes.iter().position(|n| *n == self.focus).unwrap_or(0);
        let next = if back {
            now.checked_sub(1)
                .or(wrap.then_some(nodes.len().saturating_sub(1)))
        } else {
            Some(now + 1)
                .filter(|n| *n < nodes.len())
                .or(wrap.then_some(0))
        };
        if let Some(next) = next {
            self.set_focus(nodes[next]);
        }
    }

    /// The user pressed the control of a row.
    fn act(&mut self, node: Node) {
        self.set_focus(node);
        if node == Node::Close {
            self.effects.push(Effect::Close);
            return;
        }
        if node == Node::Preview {
            self.open = !self.open;
            return;
        }
        let was_busy = self.busy;
        let Some(row) = self.row_mut(node) else {
            return;
        };
        let id = row.id.clone();
        let pills = row.kind.pills();
        match &mut row.kind {
            Kind::Switch(on) => {
                *on = !*on;
                let on = *on;
                self.emit(node, Json::Bool(on), false, false);
            }
            Kind::Choice { now, options } => {
                let place = options.iter().position(|o| o.0 == *now);
                if pills {
                    let next = place.map_or(0, |p| (p + 1) % options.len());
                    self.choose(node, next);
                } else if was_busy {
                    self.choose(node, self.pick);
                } else {
                    self.pick = place.unwrap_or(0);
                    self.busy = true;
                }
            }
            Kind::Button { confirm, .. } => {
                self.busy = *confirm && !was_busy;
                if !self.busy {
                    self.emit(node, Json::Null, false, false);
                }
            }
            Kind::File { save, .. } => {
                let save = *save;
                self.effects.push(Effect::File { id, save });
            }
            Kind::Keys(_) => self.busy = true,
            Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. } => self.commit(),
            Kind::Slider { .. } | Kind::Info(_) => {}
        }
    }

    fn choose(&mut self, node: Node, option: usize) {
        self.busy = false;
        if let Some(Kind::Color(now)) = self.row_mut(node).map(|r| &mut r.kind)
            && let Some(color) = SWATCHES.get(option)
        {
            if now != color {
                *now = color.to_string();
                self.emit(node, Json::String(color.to_string()), false, false);
            }
            self.start_edit();
            return;
        }
        if let Some(Kind::Choice { now, options }) = self.row_mut(node).map(|r| &mut r.kind)
            && let Some((value, _)) = options.get(option)
            && now != value
        {
            now.clone_from(value);
            let value = Json::String(value.clone());
            self.emit(node, value, false, false);
        }
    }

    /// Puts a slider on the step closest to `to`. The end of a move is told even when it changes
    /// nothing: the steps before it were not saved.
    fn slide(&mut self, node: Node, to: f64, live: bool, end: bool) {
        let Some(Kind::Slider {
            now,
            min,
            max,
            step,
            ..
        }) = self.row_mut(node).map(|r| &mut r.kind)
        else {
            return;
        };
        let steps = ((to - *min) / *step).round();
        // Rounded: 0.1 added three times must not give 0.30000000000000004.
        let value = (((*min + steps * *step) * 1e6).round() / 1e6)
            .min(*max)
            .max(*min);
        if (value != *now || end) && value.is_finite() {
            *now = value;
            self.emit(node, Json::Number(value), false, live);
        }
    }

    fn slide_to(&mut self, x: f32, live: bool, end: bool) {
        let Node::Row(s, r) = self.focus else {
            return;
        };
        let item = self.items.iter().find(|i| (i.section, i.row) == (s, r));
        let Some(track) = item.map(|i| slider_track(i.control)) else {
            return;
        };
        if let Some(Kind::Slider { min, max, .. }) = self.row(self.focus).map(|r| &r.kind) {
            let part = ((x - track.x) / track.w).clamp(0.0, 1.0) as f64;
            let to = min + (max - min) * part;
            self.slide(self.focus, to, live, end);
        }
    }

    fn key(&mut self, key: u16, held: u32) {
        self.ring = true;
        let command = held & CTRL != 0 && held & ALT == 0;
        if self.listening() {
            let new = match key {
                ESCAPE if held == 0 => None,
                BACK | DELETE if held == 0 => Some(String::new()),
                _ => match keys_text(key, held) {
                    Some(text) => Some(text),
                    None => return,
                },
            };
            self.busy = false;
            if let Some(new) = new
                && let Some(Kind::Keys(now)) = self.row_mut(self.focus).map(|r| &mut r.kind)
                && *now != new
            {
                now.clone_from(&new);
                self.emit(self.focus, Json::String(new), false, false);
            }
            return;
        }
        match key {
            ESCAPE => {
                if self.busy {
                    self.busy = false;
                } else if self.typed().is_some() {
                    self.start_edit();
                } else if self.focus == Node::Search && !self.query.text.is_empty() {
                    self.query = Field::default();
                } else {
                    self.effects.push(Effect::Close);
                }
                return;
            }
            TAB if !command => return self.step(held & SHIFT != 0, true),
            0x46 if command => return self.set_focus(Node::Search),
            _ => {}
        }
        if self.focus == Node::Search || self.is_text(self.focus) {
            return self.text_key(key, held, command);
        }
        let open = self.busy;
        let node = self.focus;
        match (key, self.row(node).map(|r| r.kind.clone())) {
            (UP | DOWN, Some(Kind::Choice { options, .. })) if open => {
                let last = options.len().saturating_sub(1);
                self.pick = if key == UP {
                    self.pick.saturating_sub(1)
                } else {
                    (self.pick + 1).min(last)
                };
                self.follow = true;
            }
            (LEFT | RIGHT, Some(Kind::Choice { now, options })) if !options.is_empty() => {
                let place = options.iter().position(|o| o.0 == now).unwrap_or(0);
                let by = if key == LEFT { options.len() - 1 } else { 1 };
                self.choose(node, (place + by) % options.len());
            }
            (
                _,
                Some(Kind::Slider {
                    now,
                    min,
                    max,
                    step,
                    ..
                }),
            ) if matches!(key, LEFT | RIGHT | HOME | END | PAGE_UP | PAGE_DOWN) => {
                let to = match key {
                    LEFT => now - step,
                    RIGHT => now + step,
                    PAGE_DOWN => now - step * 10.0,
                    PAGE_UP => now + step * 10.0,
                    HOME => min,
                    _ => max,
                };
                self.slide(node, to, false, false);
            }
            (UP | DOWN, None) if matches!(node, Node::Page(_)) => {
                let pages = self.pages();
                let now = pages.iter().position(|p| *p == self.page).unwrap_or(0);
                let next = if key == UP {
                    now.saturating_sub(1)
                } else {
                    now + 1
                };
                if let Some(page) = pages.get(next) {
                    self.set_focus(Node::Page(*page));
                }
            }
            (RIGHT | ENTER | SPACE, None) if matches!(node, Node::Page(_)) => {
                self.step(false, false);
            }
            (LEFT | RIGHT, None) if node == Node::Preview => self.act(node),
            (UP | DOWN, _) => self.step(key == UP, false),
            (PAGE_UP, _) => self.scroll -= self.size.1 - HEAD - LINE,
            (PAGE_DOWN, _) => self.scroll += self.size.1 - HEAD - LINE,
            (ENTER | SPACE, _) => self.act(node),
            _ => {}
        }
    }

    fn text_key(&mut self, key: u16, held: u32, command: bool) {
        let search = self.focus == Node::Search;
        let secret = matches!(
            self.row(self.focus).map(|r| &r.kind),
            Some(Kind::Secret { .. })
        );
        let field = if search {
            &mut self.query
        } else {
            &mut self.edit
        };
        match key {
            _ if command && key == 0x41 => {
                (field.anchor, field.caret) = (0, field.text.len());
            }
            _ if command && key == 0x56 => self.effects.push(Effect::Paste),
            _ if command && matches!(key, 0x43 | 0x58) => {
                let range = field.selection();
                if !secret && !range.is_empty() {
                    let text = field.text[range].to_string();
                    if key == 0x58 {
                        field.insert("");
                    }
                    self.effects.push(Effect::Copy(text));
                }
            }
            ENTER if search => {
                if let Some((s, r)) = self.shown().first() {
                    self.set_focus(Node::Row(*s, *r));
                }
            }
            ENTER => self.commit(),
            UP | DOWN => return self.step(key == UP, false),
            // Nothing typed: the stored secret goes.
            BACK | DELETE if secret && field.text.is_empty() => {
                if let Some(Kind::Secret { set }) = self.row_mut(self.focus).map(|r| &mut r.kind)
                    && std::mem::take(set)
                {
                    self.emit(self.focus, Json::String(String::new()), true, false);
                }
            }
            _ => {
                field.key(key, held);
            }
        }
        if search {
            self.scroll = 0.0;
        }
    }

    /// Typed or pasted.
    fn text(&mut self, text: &str) {
        if self.focus == Node::Search {
            self.query.insert(text);
            self.scroll = 0.0;
        } else if self.is_text(self.focus) {
            self.edit.insert(text);
        }
    }

    /// Width of the list of pages.
    fn side(&self) -> f32 {
        (self.size.0 * 0.36).min(270.0)
    }

    fn search_rect(&self) -> Rect {
        Rect {
            x: 15.0,
            y: 75.0,
            w: (self.side() - 31.0).max(0.0),
            h: 42.0,
        }
    }

    fn close_rect(&self) -> Rect {
        Rect {
            x: self.size.0 - 56.0,
            y: 17.0,
            w: 36.0,
            h: 36.0,
        }
    }

    /// Of the page `i` of `count`, on the screen.
    fn page_rect(&self, i: usize, count: usize) -> Rect {
        let room = self.size.1 - PAGES - PAD / 2.0;
        // Closer to each other in a low window, then sliding up to show the open one.
        let step = (room / count as f32).clamp(36.0, PAGE_STEP);
        let pages = self.pages();
        let open = pages.iter().position(|p| *p == self.page).unwrap_or(0);
        let up = ((open + 1) as f32 * step - room).max(0.0);
        Rect {
            x: 15.0,
            y: PAGES + i as f32 * step - up,
            w: (self.side() - 31.0).max(0.0),
            h: PAGE_H - PAGE_STEP + step,
        }
    }

    /// Where the page shows.
    fn view(&self) -> Rect {
        let margin = (self.size.0 * 0.045).min(45.0);
        let x = self.side() + margin;
        Rect {
            x,
            y: HEAD,
            w: (self.size.0 - x - margin).max(0.0),
            h: (self.size.1 - HEAD - 1.0).max(0.0),
        }
    }

    fn states_names(&self) -> [&'static str; 2] {
        if self.french {
            ["Au repos", "Ouvert"]
        } else {
            ["At rest", "Open"]
        }
    }

    /// The two states of the preview, in its corner.
    fn states(&self) -> [Rect; 2] {
        let p = self.preview.unwrap_or(NOWHERE);
        let half = |x, w| Rect {
            x: p.x + p.w - x,
            y: p.y + p.h - 42.0,
            w,
            h: 28.0,
        };
        [half(176.0, 84.0), half(92.0, 74.0)]
    }

    fn rect(&self, node: Node) -> Option<Rect> {
        match node {
            Node::Search => Some(self.search_rect()),
            Node::Close => Some(self.close_rect()),
            Node::Page(page) => {
                let pages = self.pages();
                let i = pages.iter().position(|p| *p == page)?;
                Some(self.page_rect(i, pages.len()))
            }
            Node::Preview => {
                self.preview?;
                let [a, b] = self.states();
                Some(Rect {
                    x: a.x - 4.0,
                    y: a.y - 4.0,
                    w: b.x + b.w - a.x + 8.0,
                    h: a.h + 8.0,
                })
            }
            Node::Row(s, r) => {
                let mut all = self.items.iter();
                all.find(|i| (i.section, i.row) == (s, r)).map(|i| i.all)
            }
        }
    }

    fn hit(&self, x: f32, y: f32) -> Option<(Node, Part)> {
        if self.search_rect().contains(x, y) {
            return Some((Node::Search, Part::Row));
        }
        if self.close_rect().contains(x, y) {
            return Some((Node::Close, Part::Row));
        }
        let pages = self.pages();
        if y >= PAGES
            && let Some(i) =
                (0..pages.len()).find(|&i| self.page_rect(i, pages.len()).contains(x, y))
        {
            return Some((Node::Page(pages[i]), Part::Row));
        }
        if !self.view().contains(x, y) {
            return None;
        }
        if let Some(i) = self.states().iter().position(|r| r.contains(x, y)) {
            return Some((Node::Preview, Part::Option(i)));
        }
        let item = self.items.iter().find(|i| i.all.contains(x, y))?;
        let part = if let Some(i) = item.options.iter().position(|o| o.contains(x, y)) {
            Part::Option(i)
        } else if item.control.contains(x, y) {
            Part::Control
        } else {
            Part::Row
        };
        Some((Node::Row(item.section, item.row), part))
    }

    /// True when what is under the pointer changed.
    fn moved(&mut self, x: f32, y: f32) -> bool {
        if self.sliding {
            self.slide_to(x, true, false);
            return true;
        }
        let hover = self.hit(x, y);
        std::mem::replace(&mut self.hover, hover) != hover
    }

    fn down(&mut self, x: f32, y: f32) {
        self.ring = false;
        self.pressed = self.hit(x, y);
        let Some((node, part)) = self.pressed else {
            if y < HEAD {
                self.effects.push(Effect::DragWindow(x, y));
            }
            return;
        };
        if node == Node::Close {
            return;
        }
        if self.row(node).is_some_and(|r| r.off) {
            self.pressed = None;
            return;
        }
        // The row is under the pointer: it must not move away.
        self.set_focus(node);
        self.follow = false;
        let slider = matches!(self.row(node).map(|r| &r.kind), Some(Kind::Slider { .. }));
        if slider && part == Part::Control {
            self.sliding = true;
            self.slide_to(x, true, false);
        }
        if node == Node::Search || (self.is_text(node) && part == Part::Control) {
            self.click = Some(x);
        }
    }

    fn up(&mut self, x: f32, y: f32) {
        if std::mem::take(&mut self.sliding) {
            self.slide_to(x, false, true);
            return;
        }
        let Some((node, part)) = self.pressed.take().filter(|p| self.hit(x, y) == Some(*p)) else {
            return;
        };
        let kind = self.row(node).map(|r| &r.kind);
        match (part, kind) {
            (Part::Option(i), _) if node == Node::Preview => self.open = i == 1,
            (Part::Option(i), _) => self.choose(node, i),
            (_, Some(Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. })) => {}
            // Between two pills.
            (_, Some(kind)) if kind.pills() => {}
            // A large target for what is harmless, the button itself for the rest.
            (Part::Control, _) | (_, Some(Kind::Switch(_))) => self.act(node),
            _ if node == Node::Close => self.act(node),
            _ => {}
        }
    }

    fn wheel(&mut self, delta: i32) {
        self.scroll += delta as f32 * 0.6;
    }

    /// Places every row for a window of `w` by `h`.
    fn layout(&mut self, w: f32, h: f32, measure: Measure) {
        self.size = (w, h);
        let view = self.view();
        let mut items: Vec<Item> = vec![];
        let mut y = PAD;
        let mut block = |h: f32, after: f32| {
            let r = Rect {
                x: view.x,
                y,
                w: view.w,
                h,
            };
            y += h + after;
            r
        };
        self.preview = self.previews().then(|| block(PREVIEW, 20.0));
        self.title = block(70.0, 0.0);
        for (s, r) in self.shown() {
            let row = &self.sections[s].rows[r];
            let node = Node::Row(s, r);
            let mut item = Item {
                section: s,
                row: r,
                heading: None,
                all: NOWHERE,
                label: NOWHERE,
                help: NOWHERE,
                error: NOWHERE,
                control: NOWHERE,
                options: vec![],
            };
            if items.last().is_none_or(|i| i.section != s) {
                item.heading = Some(Rect {
                    x: view.x,
                    y,
                    w: view.w,
                    h: HEADING,
                });
                y += HEADING;
            }
            let busy = self.busy && self.focus == node;
            let half = view.w * 0.48;
            let pills = match &row.kind {
                Kind::Choice { options, .. } if row.kind.pills() => {
                    let width =
                        |o: &(String, String)| measure(&o.1, f32::MAX, VALUE, true).0 + 28.0;
                    pill_rects(options.iter().map(width), view.w)
                }
                _ => vec![],
            };
            let pills_w = pills.iter().fold(0.0f32, |w, r| w.max(r.x + r.w)) + 4.0;
            let below = pills_w > half;
            let mut tall = LINE;
            let wide = match &row.kind {
                Kind::Switch(_) => 58.0,
                Kind::Choice { .. } if !pills.is_empty() => {
                    tall = pills.last().map_or(0.0, |r| r.y + r.h + 4.0);
                    pills_w
                }
                Kind::Info(text) => {
                    let (w, h) = measure(text, half, VALUE, false);
                    tall = h;
                    (w + 1.0).min(half)
                }
                Kind::Button { label, .. } | Kind::File { label, .. } => {
                    let sure = self.say("Confirmer", "Confirm");
                    let text = if busy { sure } else { label };
                    (measure(text, half, VALUE, true).0 + 36.0).min(half)
                }
                Kind::Slider { .. } => 285f32.min(half),
                _ => 250f32.min(half),
            };
            let palette = matches!(row.kind, Kind::Color(_));
            if palette {
                tall += 36.0;
            }
            let text_w = if below {
                view.w
            } else {
                (view.w - wide - GAP).max(1.0)
            };
            let mut at = y + PAD;
            let mut place = |text: &str, size: f32, bold: bool| {
                if text.is_empty() {
                    return NOWHERE;
                }
                let h = measure(text, text_w, size, bold).1;
                let r = Rect {
                    x: view.x,
                    y: at,
                    w: text_w,
                    h,
                };
                at += h + 3.0;
                r
            };
            item.label = place(&row.label, TITLE, true);
            item.help = place(&row.help, SMALL, false);
            item.error = place(self.error(&row.id), SMALL, false);
            let mut line = at - 3.0 + PAD - y;
            let control_y = if below {
                line += tall;
                line + y - PAD - tall + 12.0
            } else {
                // In the middle when the control is the taller one.
                let higher = line.max(tall + PAD * 2.0);
                let down = (higher - line) / 2.0;
                for text in [&mut item.label, &mut item.help, &mut item.error] {
                    text.y += down;
                }
                line = higher;
                y + (line - tall) / 2.0
            };
            if below {
                line += 12.0;
            }
            item.control = Rect {
                x: if below {
                    view.x
                } else {
                    view.x + view.w - wide
                },
                y: control_y,
                w: wide,
                h: tall,
            };
            item.options = pills
                .iter()
                .map(|r| Rect {
                    x: r.x + item.control.x,
                    y: r.y + item.control.y,
                    ..*r
                })
                .collect();
            if palette {
                let step = (wide - 24.0) / (SWATCHES.len() - 1) as f32;
                item.options = (0..SWATCHES.len())
                    .map(|i| Rect {
                        x: item.control.x + i as f32 * step,
                        y: control_y,
                        w: 24.0,
                        h: 24.0,
                    })
                    .collect();
                item.control.y += 36.0;
                item.control.h = LINE;
            }
            if let Kind::Choice { options, .. } = &row.kind
                && busy
                && pills.is_empty()
            {
                let first = control_y + LINE + 10.0;
                item.options = (0..options.len())
                    .map(|i| Rect {
                        x: item.control.x + 4.0,
                        y: first + i as f32 * LINE,
                        w: (wide - 8.0).max(0.0),
                        h: LINE,
                    })
                    .collect();
                line = line.max(first - y + options.len() as f32 * LINE + 4.0 + PAD);
            }
            item.all = Rect {
                x: view.x,
                y,
                w: view.w,
                h: line,
            };
            y += line;
            items.push(item);
        }
        self.total = y + PAD * 2.0;
        if std::mem::take(&mut self.follow) {
            let first = items.first().map(|i| (i.section, i.row));
            let shows = match self.focus {
                Node::Preview => Some(self.title),
                Node::Row(s, r) => {
                    let item = items.iter().find(|i| (i.section, i.row) == (s, r));
                    item.map(|item| {
                        let mut shows = item.all;
                        if self.busy {
                            shows = item.options.get(self.pick).copied().unwrap_or(shows);
                        }
                        let top = item.heading.map_or(shows.y, |h| h.y);
                        // Before the first row there is the name of the page.
                        let whole = shows.y + shows.h + FADE;
                        let top = if first == Some((s, r)) && whole <= view.h {
                            0.0
                        } else {
                            top
                        };
                        shows.h += shows.y - top;
                        shows.y = top;
                        shows
                    })
                }
                _ => None,
            };
            if let Some(shows) = shows {
                // The top wins when the row is taller than the window.
                let least = shows.y + shows.h + FADE - view.h;
                self.scroll = self.scroll.max(least).min(shows.y);
                if self.focus == Node::Preview {
                    self.scroll = 0.0;
                }
            }
        }
        self.scroll = self.scroll.min(self.total - view.h).max(0.0);
        let shift = view.y - self.scroll;
        self.title.y += shift;
        if let Some(p) = &mut self.preview {
            p.y += shift;
        }
        for item in &mut items {
            let lines = [
                &mut item.all,
                &mut item.label,
                &mut item.help,
                &mut item.error,
                &mut item.control,
            ];
            let more = item.heading.iter_mut().chain(&mut item.options);
            lines.into_iter().chain(more).for_each(|r| r.y += shift);
        }
        self.items = items;
        if let Some(x) = self.click.take() {
            self.place_caret(x, measure);
        }
    }

    /// The island of the preview, from the values the window holds: it follows them at once.
    fn sample(&self) -> Sample {
        let find = |id: &str| {
            let mut rows = self.sections.iter().flat_map(|s| &s.rows);
            rows.find(|r| r.id == id).map(|r| &r.kind)
        };
        let text = |id| match find(id) {
            Some(Kind::Choice { now, .. } | Kind::Color(now)) => &**now,
            _ => "",
        };
        let part = |id| match find(id) {
            Some(Kind::Slider { now, .. }) => *now as f32,
            _ => 100.0,
        };
        let theme = Theme::from_id(text(config::THEME)).unwrap_or_default();
        let mut look = Look::new(theme, parse_rgb(text(config::ACCENT)));
        look.corners = part(config::CORNERS.id) / 100.0;
        let bar = BARS.iter().find(|b| b.1 == text(config::BAR));
        let visual = VISUALS.iter().find(|v| v.1 == text(config::VISUAL));
        Sample {
            look,
            notch: text(config::SHAPE) == "notch",
            size: part(config::SIZE.id) / 100.0,
            gap: part(config::GAP.id),
            side: match text(config::SIDE) {
                "left" => -1.0,
                "right" => 1.0,
                _ => 0.0,
            },
            bar: bar.map_or(Bar::default(), |b| b.0),
            visual: visual.map_or(Visual::default(), |v| v.0),
            colored: matches!(find(config::COVER_COLOR), Some(Kind::Switch(true))),
            rest: text(config::REST).into(),
        }
    }

    /// Puts the caret between the two letters closest to `x`.
    fn place_caret(&mut self, x: f32, measure: Measure) {
        let search = self.focus == Node::Search;
        let left = match self.rect(self.focus) {
            Some(r) if search => r.x,
            _ => match self.focus {
                Node::Row(s, r) => {
                    let mut all = self.items.iter();
                    let item = all.find(|i| (i.section, i.row) == (s, r));
                    item.map_or(0.0, |i| i.control.x)
                }
                _ => return,
            },
        };
        let shown = self.field_text();
        let width = |end: usize| measure(&shown[..end], f32::MAX, VALUE, false).0;
        let x = x - left - self.field_pad() + self.field_shift(measure);
        let ends = shown.char_indices().map(|(i, _)| i).chain([shown.len()]);
        let mut best = (f32::MAX, 0);
        // shortcut: one measure per letter up to the click, search by halves for very long texts
        for (count, end) in ends.enumerate() {
            let far = (width(end) - x).abs();
            if far > best.0 {
                break;
            }
            best = (far, count);
        }
        let field = if search {
            &mut self.query
        } else {
            &mut self.edit
        };
        let place = field.text.char_indices().nth(best.1);
        let place = place.map_or(field.text.len(), |(i, _)| i);
        field.move_to(place, false);
    }

    /// The text being edited, as it shows: dots for a secret.
    fn field_text(&self) -> String {
        match self.row(self.focus).map(|r| &r.kind) {
            Some(Kind::Secret { .. }) => dots(self.edit.text.chars().count()),
            Some(_) => self.edit.text.clone(),
            None => self.query.text.clone(),
        }
    }

    /// A place of the text being edited, once shown.
    fn shown_place(&self, place: usize) -> usize {
        match self.row(self.focus).map(|r| &r.kind) {
            Some(Kind::Secret { .. }) => self.edit.text[..place].chars().count() * '•'.len_utf8(),
            _ => place,
        }
    }

    fn field(&self) -> &Field {
        if self.focus == Node::Search {
            &self.query
        } else {
            &self.edit
        }
    }

    /// How far a long text slides to the left to show its caret.
    fn field_shift(&self, measure: Measure) -> f32 {
        let room = match self.focus {
            Node::Search => self.search_rect().w,
            Node::Row(s, r) => {
                let mut all = self.items.iter();
                let item = all.find(|i| (i.section, i.row) == (s, r));
                item.map_or(0.0, |i| i.control.w)
            }
            _ => return 0.0,
        } - self.field_pad()
            - FIELD_PAD;
        let shown = self.field_text();
        let caret = self.shown_place(self.field().caret);
        (measure(&shown[..caret], f32::MAX, VALUE, false).0 - room).max(0.0)
    }

    /// Before the text of the field that has the focus.
    fn field_pad(&self) -> f32 {
        if self.focus == Node::Search {
            SEARCH_PAD
        } else {
            FIELD_PAD
        }
    }
}

const FIELD_PAD: f32 = 13.0;
/// After the magnifying glass.
const SEARCH_PAD: f32 = 45.0;

/// What the preview draws.
struct Sample {
    look: Look,
    notch: bool,
    size: f32,
    gap: f32,
    side: f32,
    bar: Bar,
    visual: Visual,
    /// The colours of the cover, behind the music and on its bar.
    colored: bool,
    /// Identifier of what shows at rest.
    rest: String,
}

/// Places of pills of these widths inside their outline, on as many lines as it takes.
fn pill_rects(widths: impl Iterator<Item = f32>, most: f32) -> Vec<Rect> {
    let mut rects: Vec<Rect> = vec![];
    let (mut x, mut y) = (4.0, 4.0);
    for w in widths {
        let w = w.min(most - 8.0).max(1.0);
        if x > 4.0 && x + w + 4.0 > most {
            (x, y) = (4.0, y + LINE);
        }
        rects.push(Rect {
            x,
            y,
            w,
            h: LINE - 2.0,
        });
        x += w;
    }
    rects
}

fn dots(count: usize) -> String {
    "•".repeat(count)
}

/// The rail of a slider, beside its value.
fn slider_track(control: Rect) -> Rect {
    let value = 95f32.min(control.w / 2.0);
    Rect {
        x: control.x,
        y: control.y + control.h / 2.0 - 3.0,
        w: (control.w - value).max(1.0),
        h: 6.0,
    }
}

/// The value of a row, as it is shown and read aloud.
fn value_text(kind: &Kind) -> String {
    match kind {
        Kind::Choice { now, options } => {
            let found = options.iter().find(|o| o.0 == *now);
            found.map_or(now, |o| &o.1).clone()
        }
        Kind::Slider { now, unit, .. } => format!("{now}{unit}"),
        Kind::Text(text) | Kind::Color(text) | Kind::Keys(text) | Kind::Info(text) => text.clone(),
        Kind::Secret { set } => dots(if *set { 8 } else { 0 }),
        Kind::Button { label, .. } | Kind::File { label, .. } => label.clone(),
        Kind::Switch(_) => String::new(),
    }
}

#[cfg(windows)]
pub use win::{Window, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::clipboard::{self, Content};
    use crate::fonts::Font;
    use crate::icons;
    use crate::logic::{self, Action, Tab};
    use crate::look::{Fill, Rgb, rgb};
    use crate::music::{self, Ear, Shape};
    use crate::panel::{self, Align, Canvas, Color, Input, Options, Panel, Text, Waker, color};
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicU32, Ordering::Relaxed};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, MutexGuard};
    use std::time::Duration;
    use windows::UI::ViewManagement::UISettings;
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Direct2D::Common::*;
    use windows::Win32::Graphics::Direct2D::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Ole::{
        SafeArrayCreateVector, SafeArrayDestroy, SafeArrayPutElement,
    };
    use windows::Win32::System::Variant::{VARIANT, VT_I4};
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::Shell::Common::COMDLG_FILTERSPEC;
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{
        BOOL, BSTR, Error, IUnknown, IUnknownImpl, Interface, PCWSTR, Result, implement, w,
    };
    use windows_numerics::{Matrix3x2, Vector2};

    enum Msg {
        Update(Vec<Section>),
        Fail(String, String),
        Front,
        Close,
    }

    /// The open window. Dropping it closes it and frees all it used.
    pub struct Window {
        tx: Sender<Msg>,
        waker: Waker,
    }

    impl Window {
        /// `on_event` runs on the thread of the window: it should only pass the event on.
        pub fn open(
            french: bool,
            sections: Vec<Section>,
            on_event: impl Fn(Event) + Send + 'static,
        ) -> Result<Window> {
            let (tx, rx) = channel();
            let (ready, started) = channel();
            std::thread::spawn(move || {
                let com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
                match Host::new(french, sections) {
                    Ok(mut host) => {
                        let _ = ready.send(Ok(host.shared.waker));
                        if let Err(e) = host.run(&rx, &on_event) {
                            crate::log(&format!("settings window: {e}"));
                        }
                        drop(host);
                        on_event(Event::Closed);
                    }
                    Err(e) => {
                        let _ = ready.send(Err(e));
                    }
                }
                if com.is_ok() {
                    unsafe { CoUninitialize() };
                }
            });
            let waker = started.recv().map_err(|_| Error::from(E_FAIL))??;
            Ok(Window { tx, waker })
        }

        /// Shows these rows and values. What the user is doing goes on.
        pub fn update(&self, sections: Vec<Section>) {
            self.send(Msg::Update(sections));
        }

        /// Tells below a row that its last change failed, until its next change. After `update`,
        /// which puts the real value back.
        pub fn fail(&self, id: &str, text: &str) {
            self.send(Msg::Fail(id.into(), text.into()));
        }

        /// Brings the window to the front, when it is asked for again.
        pub fn front(&self) {
            self.send(Msg::Front);
        }

        fn send(&self, msg: Msg) {
            let _ = self.tx.send(msg);
            self.waker.wake();
        }
    }

    impl Drop for Window {
        fn drop(&mut self) {
            self.send(Msg::Close);
        }
    }

    /// Colours: those of the app, or those the user gave Windows for high contrast.
    #[derive(Clone, Copy)]
    struct Colors {
        back: Color,
        /// Behind the open page, and what is under the pointer.
        card: Color,
        /// Behind a text field.
        field: Color,
        /// Around a control, and between two rows.
        line: Color,
        rule: Color,
        text: Color,
        dim: Color,
        /// Small capitals.
        faint: Color,
        /// Rows that are off.
        off: Color,
        accent: Color,
        on_accent: Color,
        error: Color,
        strong: bool,
    }

    impl Colors {
        fn now() -> Colors {
            let mut hc = HIGHCONTRASTW {
                cbSize: size_of::<HIGHCONTRASTW>() as u32,
                ..Default::default()
            };
            let _ = unsafe {
                SystemParametersInfoW(
                    SPI_GETHIGHCONTRAST,
                    hc.cbSize,
                    Some((&raw mut hc).cast()),
                    SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
                )
            };
            if hc.dwFlags.0 & HCF_HIGHCONTRASTON.0 == 0 {
                return Colors {
                    back: color(0x0a0a0b, 1.0),
                    card: color(0x1c1c1e, 1.0),
                    field: color(0x141415, 1.0),
                    line: color(0xffffff, 0.16),
                    rule: color(0xffffff, 0.09),
                    text: color(0xf5f3ee, 1.0),
                    dim: color(0xa8a7a3, 1.0),
                    faint: color(0x8a8985, 1.0),
                    off: color(0x62615e, 1.0),
                    accent: color(0xf0eee8, 1.0),
                    on_accent: color(0x0a0a0b, 1.0),
                    error: color(0xff9b94, 1.0),
                    strong: false,
                };
            }
            let system = |index| {
                // 0x00bbggrr
                let c = unsafe { GetSysColor(index) };
                color(c >> 16 & 0xff | c & 0xff00 | (c & 0xff) << 16, 1.0)
            };
            Colors {
                back: system(COLOR_WINDOW),
                card: system(COLOR_WINDOW),
                field: system(COLOR_WINDOW),
                line: system(COLOR_WINDOWTEXT),
                rule: system(COLOR_WINDOWTEXT),
                text: system(COLOR_WINDOWTEXT),
                dim: system(COLOR_WINDOWTEXT),
                faint: system(COLOR_WINDOWTEXT),
                off: system(COLOR_GRAYTEXT),
                accent: system(COLOR_HIGHLIGHT),
                on_accent: system(COLOR_HIGHLIGHTTEXT),
                error: system(COLOR_WINDOWTEXT),
                strong: true,
            }
        }
    }

    impl Colors {
        /// With the accent the user chose, if any.
        fn tinted(self, accent: Option<Rgb>) -> Colors {
            let Some(c) = accent.filter(|_| !self.strong) else {
                return self;
            };
            // On the near black of the window.
            let c = Look::new(Theme::PureBlack, Some(c)).accent.unwrap_or(c);
            Colors {
                accent: of(c, 1.0),
                on_accent: of(Look::on(c), 1.0),
                ..self
            }
        }

        fn of_row(self, off: bool) -> Colors {
            if !off {
                return self;
            }
            Colors {
                text: self.off,
                dim: self.off,
                accent: self.off,
                ..self
            }
        }
    }

    fn of(c: Rgb, a: f32) -> Color {
        Color {
            r: c[0],
            g: c[1],
            b: c[2],
            a,
        }
    }

    /// What the window shares with the screen reader. It calls on the same thread, maybe while the
    /// window works: it only tries the lock, never waits for it.
    struct Shared {
        ui: Mutex<Ui>,
        /// A handle, as a number to pass between threads.
        window: usize,
        /// Pixels for one unit of `Ui`.
        /// As the bits of a real number.
        zoom: AtomicU32,
        waker: Waker,
        /// The next draw has to say again where the focus is.
        announce: AtomicBool,
        /// The procedure of the panel.
        next: WNDPROC,
    }

    impl Shared {
        fn hwnd(&self) -> HWND {
            HWND(self.window as _)
        }
    }

    thread_local! {
        static SHARED: RefCell<Option<Arc<Shared>>> = const { RefCell::new(None) };
    }

    /// Sees the messages that panels ignore.
    extern "system" fn wndproc(hwnd: HWND, msg: u32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        let Some(shared) = SHARED.with_borrow(Clone::clone) else {
            return unsafe { DefWindowProcW(hwnd, msg, wp, lp) };
        };
        let next = |msg| unsafe { CallWindowProcW(shared.next, hwnd, msg, wp, lp) };
        match msg {
            WM_GETOBJECT if lp.0 as i32 == UiaRootObjectId => {
                let root: IRawElementProviderSimple = Element::new(&shared, None).into();
                return unsafe { UiaReturnRawElementProvider(hwnd, wp, lp, &root) };
            }
            WM_SETFOCUS => {
                shared.announce.store(true, Relaxed);
                shared.waker.wake();
            }
            // With Alt held, Windows sends keys apart, for menus.
            WM_SYSKEYDOWN if shared.ui.try_lock().is_ok_and(|ui| ui.listening()) => {
                return next(WM_KEYDOWN);
            }
            // The colours, the size of the text or the work area.
            WM_SETTINGCHANGE | WM_SYSCOLORCHANGE => {
                next(WM_DISPLAYCHANGE);
            }
            _ => {}
        }
        next(msg)
    }

    struct Host {
        panel: Panel,
        logo: Option<ID2D1Bitmap>,
        shared: Arc<Shared>,
        colors: Colors,
        /// Factor the user gave Windows for the size of texts.
        text_scale: f32,
        at: POINT,
        /// The window follows the pointer, held at this distance from its corner.
        grip: Option<POINT>,
        said: Option<(Node, String)>,
    }

    impl Host {
        fn new(french: bool, sections: Vec<Section>) -> Result<Host> {
            let mut panel = Panel::new(Options {
                keyboard: true,
                ..Default::default()
            })?;
            let window = panel.window;
            let title = if french {
                w!("Réglages")
            } else {
                w!("Settings")
            };
            let next = unsafe {
                // A window like any other: in the taskbar and Alt+Tab, not above the others.
                SetWindowTextW(window, title)?;
                SetWindowLongPtrW(
                    window,
                    GWL_EXSTYLE,
                    (WS_EX_LAYERED | WS_EX_APPWINDOW).0 as isize,
                );
                let flags = SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED;
                SetWindowPos(window, Some(HWND_NOTOPMOST), 0, 0, 0, 0, flags)?;
                GetWindowLongPtrW(window, GWLP_WNDPROC)
            };
            let shared = Arc::new(Shared {
                ui: Mutex::new(Ui::new(french, sections)),
                window: window.0 as usize,
                zoom: AtomicU32::new(1f32.to_bits()),
                waker: Waker::here(),
                announce: AtomicBool::new(false),
                // SAFETY: the procedure Windows holds for this window, never null.
                next: unsafe { std::mem::transmute::<isize, WNDPROC>(next) },
            });
            SHARED.set(Some(shared.clone()));
            unsafe { SetWindowLongPtrW(window, GWLP_WNDPROC, wndproc as *const () as isize) };
            // On the screen the user is looking at.
            let mut pointer = POINT::default();
            let _ = unsafe { GetCursorPos(&mut pointer) };
            let area = work_area(pointer);
            panel.place(area.left, area.top, 1.0, 1.0)?;
            let logo = panel.load(include_bytes!("../assets/logo/logo.png")).ok();
            let mut host = Host {
                panel,
                logo,
                shared,
                colors: Colors::now(),
                text_scale: 1.0,
                at: POINT::default(),
                grip: None,
                said: None,
            };
            let (w, h) = host.measure_screen(area);
            host.at = POINT {
                x: area.left + (area.right - area.left - w) / 2,
                y: area.top + (area.bottom - area.top - h) / 2,
            };
            host.place(area)?;
            Ok(host)
        }

        /// Reads the settings of Windows that change the size. Gives that of the window, in pixels.
        fn measure_screen(&mut self, area: RECT) -> (i32, i32) {
            self.colors = Colors::now();
            let factor = UISettings::new().and_then(|s| s.TextScaleFactor());
            self.text_scale = factor.map_or(1.0, |f| f as f32).clamp(1.0, 2.25);
            let zoom = self.panel.scale() * self.text_scale;
            self.shared.zoom.store(zoom.to_bits(), Relaxed);
            let room = |a, b, most: f32| ((most * zoom) as i32).min(b - a).max(1);
            (
                room(area.left, area.right, 1000.0),
                room(area.top, area.bottom, 925.0),
            )
        }

        /// Fits the window in the screen.
        fn place(&mut self, area: RECT) -> Result<()> {
            let (w, h) = self.measure_screen(area);
            self.at.x = self.at.x.min(area.right - w).max(area.left);
            self.at.y = self.at.y.min(area.bottom - h).max(area.top);
            let scale = self.panel.scale();
            let (w, h) = (w as f32 / scale, h as f32 / scale);
            self.panel.place(self.at.x, self.at.y, w, h)
        }

        fn run(&mut self, rx: &Receiver<Msg>, on_event: &dyn Fn(Event)) -> Result<()> {
            self.draw()?;
            self.front();
            while let Some(events) = panel::wait(None) {
                let mut dirty = false;
                for (window, input) in events {
                    if input != Input::Wake && window != self.panel.window {
                        continue;
                    }
                    dirty |= self.input(input)?;
                    for msg in rx.try_iter() {
                        dirty = true;
                        let ui = &self.shared.ui;
                        match msg {
                            Msg::Update(sections) => ui.lock().unwrap().update(sections),
                            Msg::Fail(id, text) => {
                                say(&self.shared, &text);
                                ui.lock().unwrap().fail(id, text);
                            }
                            Msg::Front => self.front(),
                            Msg::Close => return Ok(()),
                        }
                    }
                    // Taken one by one: a dialog runs a loop, during which the reader may call.
                    loop {
                        let next = {
                            let mut ui = self.shared.ui.lock().unwrap();
                            (!ui.effects.is_empty()).then(|| ui.effects.remove(0))
                        };
                        let Some(effect) = next else {
                            break;
                        };
                        if !self.perform(effect, on_event) {
                            return Ok(());
                        }
                    }
                }
                if dirty {
                    self.draw()?;
                }
            }
            Ok(())
        }

        /// True when the picture has to change.
        fn input(&mut self, input: Input) -> Result<bool> {
            // The letters are bigger than the units of the panel by the text size of Windows.
            let k = self.text_scale;
            let mut ui = self.shared.ui.lock().unwrap();
            match input {
                Input::Move(x, y) => {
                    if let Some(grip) = self.grip {
                        let mut p = POINT::default();
                        unsafe { GetCursorPos(&mut p)? };
                        self.at = POINT {
                            x: p.x - grip.x,
                            y: p.y - grip.y,
                        };
                        let flags = SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE;
                        let window = self.panel.window;
                        // Moving to another scale sends messages that borrow it.
                        drop(ui);
                        unsafe { SetWindowPos(window, None, self.at.x, self.at.y, 0, 0, flags)? };
                        return Ok(false);
                    }
                    return Ok(ui.moved(x / k, y / k));
                }
                Input::Leave => return Ok(ui.hover.take().is_some()),
                Input::Down(x, y) => ui.down(x / k, y / k),
                Input::Up(x, y) => {
                    if self.grip.take().is_some() {
                        return Ok(false);
                    }
                    ui.up(x / k, y / k);
                }
                Input::Wheel(delta) => ui.wheel(delta),
                Input::Key(key) => ui.key(key.0, held()),
                Input::Text(c) => ui.text(c.encode_utf8(&mut [0; 4])),
                Input::Blur => {
                    // What was typed must not wait for the user to come back.
                    ui.commit();
                    ui.sliding = false;
                    self.grip = None;
                }
                Input::Screen => {
                    drop(ui);
                    self.place(work_area(self.at))?;
                }
                Input::Close => {
                    ui.commit();
                    ui.effects.push(Effect::Close);
                }
                Input::RightUp(..) | Input::Hotkey(_) | Input::Clock => return Ok(false),
                Input::Wake | Input::MiddleUp(..) => {}
            }
            Ok(true)
        }

        /// False to close the window.
        fn perform(&mut self, effect: Effect, on_event: &dyn Fn(Event)) -> bool {
            let window = self.panel.window;
            match effect {
                Effect::Change(change) => on_event(Event::Change(change)),
                Effect::Copy(text) => {
                    if let Err(e) = clipboard::write(window, &Content::from_text(text)) {
                        crate::log(&format!("settings, copy: {e}"));
                    }
                }
                Effect::Paste => {
                    if let Some(text) = clipboard::read_text(window) {
                        self.shared.ui.lock().unwrap().text(&text);
                    }
                }
                Effect::File { id, save } => {
                    // An error is most often the user who gave up.
                    if let Ok(path) = ask_file(window, save) {
                        on_event(Event::Change(Change {
                            id,
                            value: Json::String(path),
                            ..Default::default()
                        }));
                    }
                }
                Effect::DragWindow(x, y) => {
                    // Not where the pointer is now: it may be far already.
                    let zoom = f32::from_bits(self.shared.zoom.load(Relaxed));
                    self.grip = Some(POINT {
                        x: (x * zoom) as i32,
                        y: (y * zoom) as i32,
                    });
                }
                Effect::Close => return false,
            }
            true
        }

        fn front(&self) {
            let _ = unsafe { SetForegroundWindow(self.panel.window) };
        }

        fn draw(&mut self) -> Result<()> {
            let k = self.text_scale;
            let colors = self.colors;
            let shared = self.shared.clone();
            let logo = self.logo.as_ref();
            self.panel.draw(|c| {
                let zoom = Matrix3x2 {
                    m11: k,
                    m12: 0.0,
                    m21: 0.0,
                    m22: k,
                    m31: 0.0,
                    m32: 0.0,
                };
                let measure = |text: &str, width: f32, size: f32, bold: bool| {
                    let wrap = width != f32::MAX;
                    // DirectWrite refuses an infinite line.
                    let width = width.min(1e6);
                    let style = Text {
                        size,
                        bold,
                        wrap,
                        ..Default::default()
                    };
                    let (w, h) = c.measure(text, width, &style);
                    (w, h.ceil())
                };
                let mut ui = shared.ui.lock().unwrap();
                ui.layout(c.w / k, c.h / k, &measure);
                unsafe { c.target.SetTransform(&zoom) };
                paint(&ui, c, &colors, &measure, logo);
                unsafe { c.target.SetTransform(&Matrix3x2::identity()) };
            })?;
            self.tell_reader();
            Ok(())
        }

        /// Tells the screen reader where the focus went, or that the value under it changed.
        fn tell_reader(&mut self) {
            if !unsafe { UiaClientsAreListening() }.as_bool() {
                return;
            }
            let (node, state) = {
                let ui = self.shared.ui.lock().unwrap();
                (ui.focus, spoken(&ui, ui.focus))
            };
            let again = self.shared.announce.swap(false, Relaxed);
            let moved = self.said.as_ref().is_none_or(|s| s.0 != node) || again;
            let changed = self.said.as_ref().is_some_and(|s| s.1 != state);
            let element: IRawElementProviderSimple = Element::new(&self.shared, Some(node)).into();
            if moved {
                let _ =
                    unsafe { UiaRaiseAutomationEvent(&element, UIA_AutomationFocusChangedEventId) };
            } else if changed {
                say(&self.shared, &state);
            }
            self.said = Some((node, state));
        }
    }

    impl Drop for Host {
        fn drop(&mut self) {
            let window = self.panel.window;
            // SAFETY: gives back the procedure read in `new`.
            unsafe {
                let next = std::mem::transmute::<WNDPROC, isize>(self.shared.next);
                SetWindowLongPtrW(window, GWLP_WNDPROC, next);
                // The reader lets go of the elements of this window.
                UiaReturnRawElementProvider(
                    window,
                    WPARAM(0),
                    LPARAM(0),
                    None::<&IRawElementProviderSimple>,
                );
            }
            SHARED.set(None);
        }
    }

    /// Reads a line aloud, if a screen reader runs.
    fn say(shared: &Arc<Shared>, text: &str) {
        if text.is_empty() || !unsafe { UiaClientsAreListening() }.as_bool() {
            return;
        }
        let root: IRawElementProviderSimple = Element::new(shared, None).into();
        let _ = unsafe {
            UiaRaiseNotificationEvent(
                &root,
                NotificationKind_Other,
                NotificationProcessing_MostRecent,
                &BSTR::from(text),
                &BSTR::from("settings"),
            )
        };
    }

    /// The value of an element, in words, with what an open choice points at.
    fn spoken(ui: &Ui, node: Node) -> String {
        if node == Node::Preview {
            return ui.states_names()[usize::from(ui.open)].into();
        }
        let Some(row) = ui.row(node) else {
            return String::new();
        };
        let busy = ui.busy && ui.focus == node;
        match &row.kind {
            Kind::Switch(true) => ui.say("activé", "on").into(),
            Kind::Switch(false) => ui.say("désactivé", "off").into(),
            Kind::Choice { options, .. } if busy => {
                options.get(ui.pick).map_or(String::new(), |o| o.1.clone())
            }
            Kind::Keys(_) if busy => listen_text(ui).into(),
            Kind::Button { .. } if busy => ui.say("Confirmer", "Confirm").into(),
            // The reader follows a text by itself, letter by letter.
            Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. } => String::new(),
            kind => value_text(kind),
        }
    }

    fn listen_text(ui: &Ui) -> &'static str {
        ui.say("Appuie sur les touches…", "Press the keys…")
    }

    fn held() -> u32 {
        let down = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } < 0;
        let mut held = 0;
        for (on, bit) in [
            (down(VK_MENU), ALT),
            (down(VK_CONTROL), CTRL),
            (down(VK_SHIFT), SHIFT),
            (down(VK_LWIN) || down(VK_RWIN), WIN),
        ] {
            held |= if on { bit } else { 0 };
        }
        held
    }

    /// The part of the screen at `p` that the taskbar leaves free.
    fn work_area(p: POINT) -> RECT {
        let mut info = MONITORINFO {
            cbSize: size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let monitor = unsafe { MonitorFromPoint(p, MONITOR_DEFAULTTONEAREST) };
        let _ = unsafe { GetMonitorInfoW(monitor, &mut info) };
        info.rcWork
    }

    /// Path of a JSON file, to write or to read. An error when the user gives up.
    fn ask_file(owner: HWND, save: bool) -> Result<String> {
        unsafe {
            let class = if save {
                &FileSaveDialog
            } else {
                &FileOpenDialog
            };
            let dialog: IFileDialog = CoCreateInstance(class, None, CLSCTX_INPROC_SERVER)?;
            let kinds = [COMDLG_FILTERSPEC {
                pszName: w!("JSON"),
                pszSpec: w!("*.json"),
            }];
            dialog.SetFileTypes(&kinds)?;
            dialog.SetDefaultExtension(w!("json"))?;
            dialog.SetOptions(dialog.GetOptions()? | FOS_FORCEFILESYSTEM)?;
            if save {
                dialog.SetFileName(w!("orbit.json"))?;
            }
            dialog.Show(Some(owner))?;
            let name = dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
            let path = name.to_string();
            CoTaskMemFree(Some(name.0.cast()));
            Ok(path?)
        }
    }

    fn grow(r: Rect, by: f32) -> Rect {
        Rect {
            x: r.x - by,
            y: r.y - by,
            w: r.w + by * 2.0,
            h: r.h + by * 2.0,
        }
    }

    fn cut(c: &Canvas, r: Rect, inside: impl FnOnce()) {
        let area = D2D_RECT_F {
            left: r.x,
            top: r.y,
            right: r.x + r.w,
            bottom: r.y + r.h,
        };
        unsafe {
            c.target
                .PushAxisAlignedClip(&area, D2D1_ANTIALIAS_MODE_ALIASED);
            inside();
            c.target.PopAxisAlignedClip();
        }
    }

    /// A brush that goes from one colour to the next between two points.
    fn blend(
        c: &Canvas,
        a: (f32, f32),
        b: (f32, f32),
        colors: &[Color],
    ) -> Option<ID2D1LinearGradientBrush> {
        let last = colors.len().saturating_sub(1).max(1) as f32;
        let stops = colors.iter().enumerate();
        let stops: Vec<_> = stops
            .map(|(i, color)| D2D1_GRADIENT_STOP {
                position: i as f32 / last,
                color: *color,
            })
            .collect();
        let line = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
            startPoint: Vector2 { x: a.0, y: a.1 },
            endPoint: Vector2 { x: b.0, y: b.1 },
        };
        unsafe {
            let stops = c.target.CreateGradientStopCollection(
                &stops,
                D2D1_GAMMA_2_2,
                D2D1_EXTEND_MODE_CLAMP,
            );
            c.target
                .CreateLinearGradientBrush(&line, None, &stops.ok()?)
                .ok()
        }
    }

    /// Fills with a gradient, or with its first colour where there is none.
    fn fill_blend(c: &Canvas, r: Rect, radius: f32, across: bool, colors: &[Color]) {
        let end = if across {
            (r.x + r.w, r.y + r.h)
        } else {
            (r.x, r.y + r.h)
        };
        let Some(brush) = blend(c, (r.x, r.y), end, colors) else {
            return c.fill(r, radius, colors[0]);
        };
        let radius = radius.min(r.w / 2.0).min(r.h / 2.0);
        let shape = D2D1_ROUNDED_RECT {
            rect: D2D_RECT_F {
                left: r.x,
                top: r.y,
                right: r.x + r.w,
                bottom: r.y + r.h,
            },
            radiusX: radius,
            radiusY: radius,
        };
        unsafe { c.target.FillRoundedRectangle(&shape, &brush) };
    }

    fn icon(c: &Canvas, name: &str, center: (f32, f32), size: f32, color: Color) {
        let r = Rect {
            x: center.0 - size,
            y: center.1 - size,
            w: size * 2.0,
            h: size * 2.0,
        };
        let style = Text {
            font: Font::Icon,
            size,
            align: Align::Center,
            color,
            ..Default::default()
        };
        c.text(name, r, &style);
    }

    fn page_icon(page: Page) -> &'static str {
        match page {
            Page::General => icons::SLIDERS_HORIZONTAL,
            Page::Access => icons::ACCESSIBILITY,
            Page::Look => icons::PALETTE,
            Page::Island => icons::APP_WINDOW,
            Page::Taskbar => icons::PANEL_BOTTOM,
            Page::Tabs => icons::LAYOUT_GRID,
            Page::Widgets => icons::GAUGE,
            Page::Wallpaper => icons::IMAGE,
            Page::Streaming => icons::RADIO,
            Page::Games => icons::GAMEPAD_2,
            Page::Agents => icons::TERMINAL,
            Page::Tools => icons::ZAP,
            Page::Shortcuts => icons::KEYBOARD,
            Page::About => icons::INFO,
        }
    }

    /// Options side by side in an outline, the chosen one on a light ground.
    fn pills(
        c: &Canvas,
        colors: &Colors,
        around: Rect,
        options: &[(&str, Rect)],
        now: Option<usize>,
        hover: Option<usize>,
        size: f32,
    ) {
        let radius = 20.0;
        c.outline(grow(around, -0.5), radius, 1.0, colors.line);
        for (i, (name, r)) in options.iter().enumerate() {
            let on = now == Some(i);
            if on {
                c.fill(*r, radius, colors.accent);
            }
            let color = match on {
                true => colors.on_accent,
                false if hover == Some(i) => colors.text,
                false => colors.dim,
            };
            let style = Text {
                size,
                bold: true,
                align: Align::Center,
                color,
                ..Default::default()
            };
            c.text(name, *r, &style);
        }
    }

    fn paint(ui: &Ui, c: &Canvas, colors: &Colors, measure: Measure, logo: Option<&ID2D1Bitmap>) {
        let (w, h) = ui.size;
        let all = Rect {
            x: 0.0,
            y: 0.0,
            w,
            h,
        };
        let sample = ui.sample();
        let colors = &colors.tinted(sample.look.accent);
        c.fill(all, 12.0, colors.back);
        c.outline(grow(all, -0.5), 12.0, 1.0, colors.line);
        let style = |size: f32, color: Color| Text {
            size,
            color,
            ..Default::default()
        };
        let strong = |size: f32, color: Color| Text {
            bold: true,
            ..style(size, color)
        };
        let small = Text {
            font: Font::Mono,
            ..style(12.5, colors.faint)
        };
        let ring = |node: Node, r: Rect, radius: f32| {
            // Windows high contrast has no other mark of the focus.
            if ui.focus == node && (ui.ring || colors.strong) {
                c.outline(grow(r, 3.0), radius + 3.0, 2.0, colors.accent);
            }
        };
        let hovers = |node: Node| ui.hover.is_some_and(|h| h.0 == node);

        let mark = Rect {
            x: 29.0,
            y: 20.0,
            w: 30.0,
            h: 30.0,
        };
        if let Some(logo) = logo {
            c.picture(logo, mark, 1.0);
        }
        let name = Rect {
            x: 72.0,
            y: 20.0,
            w: 200.0,
            h: 30.0,
        };
        let bold = strong(20.0, colors.text);
        c.text("ORBIT", name, &bold);
        let version = Rect {
            x: name.x + c.measure("ORBIT", name.w, &bold).0 + 12.0,
            y: name.y + 1.0,
            ..name
        };
        c.text(env!("CARGO_PKG_VERSION"), version, &small);

        // The text being edited, with its selection and its caret.
        let editing = |r: Rect| {
            let left = ui.field_pad();
            let r = Rect {
                x: r.x + left,
                w: (r.w - left - FIELD_PAD).max(0.0),
                ..r
            };
            let text = ui.field_text();
            let shift = ui.field_shift(measure);
            let place = |p: usize| {
                let end = ui.shown_place(p);
                r.x - shift + measure(&text[..end], f32::MAX, VALUE, false).0
            };
            let range = ui.field().selection();
            let (from, to) = (place(range.start), place(range.end));
            cut(c, grow(r, 2.0), || {
                let line = Rect {
                    x: r.x - shift,
                    w: 1e5,
                    ..r
                };
                c.text(&text, line, &style(VALUE, colors.text));
                let mid = r.y + r.h / 2.0;
                if from < to {
                    let selected = Rect {
                        x: from,
                        y: mid - 11.0,
                        w: to - from,
                        h: 22.0,
                    };
                    c.fill(selected, 2.0, colors.accent);
                    let over = style(VALUE, colors.on_accent);
                    cut(c, selected, || c.text(&text, line, &over));
                }
                let x = place(ui.field().caret);
                c.line((x, mid - 10.0), (x, mid + 10.0), 1.5, colors.text);
            });
        };

        let search = ui.search_rect();
        c.fill(search, 21.0, colors.field);
        c.outline(grow(search, -0.5), 21.0, 1.0, colors.line);
        let lens = (search.x + 25.0, search.y + 21.0);
        icon(c, icons::SEARCH, lens, 18.0, colors.dim);
        if ui.focus == Node::Search {
            editing(search);
        }
        let inner = Rect {
            x: search.x + SEARCH_PAD,
            w: (search.w - SEARCH_PAD - FIELD_PAD).max(0.0),
            ..search
        };
        if ui.query.text.is_empty() {
            let hint = ui.say("Chercher un réglage", "Find a setting");
            c.text(hint, inner, &style(VALUE, colors.faint));
        } else if ui.focus != Node::Search {
            c.text(&ui.query.text, inner, &style(VALUE, colors.text));
        }
        ring(Node::Search, search, 21.0);
        let close = ui.close_rect();
        if hovers(Node::Close) {
            c.fill(close, 18.0, colors.card);
        }
        let middle = (close.x + 18.0, close.y + 18.0);
        icon(c, icons::X, middle, 19.0, colors.text);
        ring(Node::Close, close, 18.0);
        let side = ui.side();
        c.line((side, 65.0), (side, h - 1.0), 1.0, colors.rule);

        let below = Rect {
            x: 0.0,
            y: PAGES - 1.0,
            w: side,
            h: (h - PAGES).max(0.0),
        };
        cut(c, below, || {
            let pages = ui.pages();
            for (i, page) in pages.iter().enumerate() {
                let r = ui.page_rect(i, pages.len());
                let on = *page == ui.page && !ui.searching();
                if on || hovers(Node::Page(*page)) {
                    c.fill(r, 11.0, if on { colors.card } else { colors.field });
                }
                let mid = r.y + r.h / 2.0;
                let color = if on { colors.text } else { colors.dim };
                icon(c, page_icon(*page), (r.x + 25.0, mid), 20.0, color);
                let text = Rect {
                    x: r.x + 50.0,
                    w: (r.w - 76.0).max(0.0),
                    ..r
                };
                let style = Text {
                    bold: on,
                    ..style(17.0, color)
                };
                c.text(page.name(ui.french), text, &style);
                if on {
                    let dot = Rect {
                        x: r.x + r.w - 21.0,
                        y: mid - 3.5,
                        w: 7.0,
                        h: 7.0,
                    };
                    c.fill(dot, 1.0, colors.accent);
                }
                ring(Node::Page(*page), grow(r, -4.0), 8.0);
            }
        });

        let view = ui.view();
        // Room for the outline of the focus.
        let shows = Rect {
            x: view.x - 8.0,
            w: view.w + 16.0,
            ..view
        };
        cut(c, shows, || {
            if let Some(r) = ui.preview {
                preview(ui, c, colors, &sample, r);
                let around = ui.rect(Node::Preview).unwrap_or(NOWHERE);
                ring(Node::Preview, around, 20.0);
            }
            let caption = Rect {
                h: 18.0,
                ..ui.title
            };
            let (over, title) = if ui.searching() {
                (
                    ui.say("RECHERCHE", "SEARCH"),
                    ui.say("Résultats", "Results"),
                )
            } else {
                (ui.say("RÉGLAGES", "SETTINGS"), ui.page.name(ui.french))
            };
            c.text(over, caption, &small);
            let big = Rect {
                x: ui.title.x - 2.0,
                y: ui.title.y + 20.0,
                w: ui.title.w,
                h: 50.0,
            };
            c.text(title, big, &strong(39.0, colors.text));
            if ui.items.is_empty() {
                let none = ui.say(
                    "Rien ne correspond. Essaie un autre mot.",
                    "Nothing matches. Try another word.",
                );
                let r = Rect {
                    y: big.y + 70.0,
                    h: LINE,
                    ..ui.title
                };
                c.text(none, r, &style(SMALL, colors.dim));
            }
            for item in &ui.items {
                let node = Node::Row(item.section, item.row);
                let Some(row) = ui.row(node) else {
                    continue;
                };
                let danger = ui.sections[item.section].danger;
                let end = item.all.y + item.all.h;
                if end < view.y || item.heading.map_or(item.all.y, |h| h.y) > h {
                    continue;
                }
                if let Some(r) = item.heading {
                    let section = &ui.sections[item.section];
                    let mut title = section.title.to_uppercase();
                    if ui.searching() {
                        let page = section.page.name(ui.french).to_uppercase();
                        title = format!("{page} · {title}");
                    }
                    let line = Rect {
                        y: r.y + r.h - 25.0,
                        h: 18.0,
                        ..r
                    };
                    let color = if danger { colors.error } else { small.color };
                    c.text(&title, line, &Text { color, ..small });
                    let y = r.y + r.h - 0.5;
                    c.line((r.x, y), (r.x + r.w, y), 1.0, colors.rule);
                }
                let colors = &colors.of_row(row.off);
                let lines = |text: Text| Text { wrap: true, ..text };
                c.text(&row.label, item.label, &lines(strong(TITLE, colors.text)));
                c.text(&row.help, item.help, &lines(style(SMALL, colors.dim)));
                let error = lines(style(SMALL, colors.error));
                c.text(ui.error(&row.id), item.error, &error);
                if danger && !row.off {
                    let red = Colors {
                        text: colors.error,
                        ..*colors
                    };
                    control(ui, c, &red, item, row, &editing);
                } else {
                    control(ui, c, colors, item, row, &editing);
                }
                match &row.kind {
                    Kind::Info(_) => ring(node, item.control, 6.0),
                    Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. } | Kind::Keys(_) => {
                        ring(node, item.control, 9.0)
                    }
                    kind @ Kind::Choice { .. } if !kind.pills() => ring(node, item.control, 9.0),
                    Kind::Slider { .. } => ring(node, slider_ring(item.control), 14.0),
                    _ => ring(node, item.control, 20.0),
                }
                let y = end - 0.5;
                let x = item.all.x;
                c.line((x, y), (x + item.all.w, y), 1.0, colors.rule);
            }
        });
        // What goes on below fades out.
        if ui.scroll + view.h < ui.total - 1.0 && !colors.strong {
            let clear = color(0, 0.0);
            let last = Rect {
                y: view.y + view.h - FADE,
                h: FADE,
                ..shows
            };
            fill_blend(c, last, 0.0, false, &[clear, colors.back]);
        }
        if ui.total > view.h {
            let bar = Rect {
                x: w - 10.0,
                y: view.y + view.h * ui.scroll / ui.total,
                w: 4.0,
                h: (view.h * view.h / ui.total - 4.0).max(8.0),
            };
            c.fill(bar, 2.0, colors.line);
        }
    }

    fn slider_ring(control: Rect) -> Rect {
        let track = slider_track(control);
        Rect {
            x: track.x - 6.0,
            y: control.y + 3.0,
            w: track.w + 12.0,
            h: control.h - 6.0,
        }
    }

    fn control(
        ui: &Ui,
        c: &Canvas,
        colors: &Colors,
        item: &Item,
        row: &Row,
        editing: &dyn Fn(Rect),
    ) {
        let r = item.control;
        let node = Node::Row(item.section, item.row);
        let focused = ui.focus == node;
        let busy = ui.busy && focused;
        let hover = ui.hover.filter(|h| h.0 == node && !row.off).map(|h| h.1);
        let hovered = match hover {
            Some(Part::Option(i)) => Some(i),
            _ => None,
        };
        let style = Text {
            size: VALUE,
            color: colors.text,
            ..Default::default()
        };
        let bold = Text {
            bold: true,
            ..style
        };
        let centered = Text {
            align: Align::Center,
            ..bold
        };
        let field = || {
            let lit = hover == Some(Part::Control);
            c.fill(r, 9.0, if lit { colors.card } else { colors.field });
            c.outline(grow(r, -0.5), 9.0, 1.0, colors.line);
        };
        let inside = Rect {
            x: r.x + FIELD_PAD,
            w: (r.w - FIELD_PAD * 2.0).max(0.0),
            ..r
        };
        let value = value_text(&row.kind);
        match &row.kind {
            Kind::Switch(on) => {
                let pill = Rect {
                    y: r.y + r.h / 2.0 - 16.0,
                    h: 32.0,
                    ..r
                };
                let mid = pill.y + 16.0;
                if *on {
                    c.fill(pill, 16.0, colors.accent);
                    let knob = (pill.x + pill.w - 17.0, mid);
                    c.circle(knob, 11.0, colors.on_accent);
                } else {
                    c.fill(pill, 16.0, colors.field);
                    c.outline(grow(pill, -0.5), 16.0, 1.0, colors.line);
                    c.circle((pill.x + 17.0, mid), 11.0, colors.off);
                }
            }
            Kind::Choice { now, options } if row.kind.pills() => {
                let place = options.iter().position(|o| o.0 == *now);
                let all = options.iter().map(|o| &*o.1);
                let all: Vec<_> = all.zip(item.options.iter().copied()).collect();
                pills(c, colors, r, &all, place, hovered, VALUE);
            }
            Kind::Choice { now, options } => {
                field();
                let text = Rect {
                    w: (inside.w - 22.0).max(0.0),
                    ..inside
                };
                c.text(&value, text, &style);
                let arrow = if busy {
                    icons::CHEVRON_UP
                } else {
                    icons::CHEVRON_DOWN
                };
                let at = (r.x + r.w - 20.0, r.y + r.h / 2.0);
                icon(c, arrow, at, 16.0, colors.dim);
                if let (Some(first), Some(last)) = (item.options.first(), item.options.last()) {
                    let list = Rect {
                        x: r.x,
                        y: first.y - 4.0,
                        w: r.w,
                        h: last.y + last.h - first.y + 8.0,
                    };
                    c.fill(list, 12.0, colors.card);
                    c.outline(grow(list, -0.5), 12.0, 1.0, colors.line);
                }
                for (i, (option, place)) in options.iter().zip(&item.options).enumerate() {
                    let picked = i == ui.pick;
                    if picked {
                        c.fill(*place, 9.0, colors.accent);
                    } else if hovered == Some(i) {
                        c.outline(grow(*place, -0.5), 9.0, 1.0, colors.line);
                    }
                    let color = if picked {
                        colors.on_accent
                    } else {
                        colors.text
                    };
                    let text = Rect {
                        x: place.x + 11.0,
                        w: (place.w - 40.0).max(0.0),
                        ..*place
                    };
                    c.text(&option.1, text, &Text { color, ..style });
                    if option.0 == *now {
                        let at = (place.x + place.w - 17.0, place.y + place.h / 2.0);
                        icon(c, icons::CHECK, at, 15.0, color);
                    }
                }
            }
            Kind::Slider { now, min, max, .. } => {
                let track = slider_track(r);
                let part = ((now - min) / (max - min)).clamp(0.0, 1.0) as f32;
                // The knob stays over the rail.
                let x = track.x + 10.0 + (track.w - 20.0) * part;
                let mid = track.y + track.h / 2.0;
                let rest = if colors.strong {
                    colors.line
                } else {
                    color(0x2a2a2c, 1.0)
                };
                c.fill(track, 3.0, rest);
                let done = Rect {
                    w: x - track.x,
                    ..track
                };
                c.fill(done, 3.0, colors.accent);
                c.circle((x, mid), 12.5, colors.back);
                c.circle((x, mid), 9.5, colors.accent);
                let right = Text {
                    font: Font::Mono,
                    align: Align::Right,
                    ..style
                };
                let text = Rect {
                    x: track.x + track.w,
                    w: r.x + r.w - track.x - track.w,
                    ..r
                };
                c.text(&value, text, &right);
            }
            Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. } => {
                field();
                let typed = if focused { &ui.edit.text } else { &value };
                if let Kind::Color(now) = &row.kind {
                    for (i, (code, place)) in SWATCHES.iter().zip(&item.options).enumerate() {
                        let at = (place.x + 12.0, place.y + 12.0);
                        match parse_rgb(code) {
                            Some(rgb) => c.circle(at, 10.0, of(rgb, 1.0)),
                            None => {
                                c.outline(grow(*place, -2.5), 10.0, 1.0, colors.dim);
                                let d = 6.5;
                                let (a, b) = ((at.0 - d, at.1 + d), (at.0 + d, at.1 - d));
                                c.line(a, b, 1.0, colors.dim);
                            }
                        }
                        if now.eq_ignore_ascii_case(code) || hovered == Some(i) {
                            c.outline(grow(*place, -0.5), 12.0, 1.5, colors.text);
                        }
                    }
                    if let Some(rgb) = parse_rgb(typed) {
                        c.circle((r.x + r.w - 18.0, r.y + r.h / 2.0), 7.0, of(rgb, 1.0));
                    }
                }
                if focused {
                    editing(r);
                }
                if !focused || ui.edit.text.is_empty() && !value.is_empty() {
                    c.text(&value, inside, &style);
                }
            }
            Kind::Keys(_) => {
                field();
                let keys = Text {
                    font: Font::Mono,
                    size: 13.5,
                    align: Align::Center,
                    color: colors.text,
                    ..Default::default()
                };
                let faint = Text {
                    color: colors.faint,
                    ..centered
                };
                match &*value {
                    _ if busy => c.text(listen_text(ui), inside, &faint),
                    "" => c.text(ui.say("Aucun", "None"), inside, &faint),
                    text => {
                        // One small key each.
                        let names: Vec<&str> = text.split('+').collect();
                        let wide = |t: &str| c.measure(t, 1e4, &keys).0 + 14.0;
                        let all: f32 = names.iter().map(|n| wide(n) + 6.0).sum::<f32>() - 6.0;
                        let mut x = r.x + ((r.w - all) / 2.0).max(4.0);
                        for name in names {
                            let key = Rect {
                                x,
                                y: r.y + 6.0,
                                w: wide(name),
                                h: r.h - 12.0,
                            };
                            c.fill(key, 6.0, colors.card);
                            c.outline(grow(key, -0.5), 6.0, 1.0, colors.line);
                            c.text(name, key, &keys);
                            x += key.w + 6.0;
                        }
                    }
                }
            }
            Kind::Button { .. } | Kind::File { .. } => {
                let mut text = colors.text;
                if busy {
                    c.fill(r, 17.0, colors.accent);
                    text = colors.on_accent;
                } else if hover == Some(Part::Control) {
                    c.fill(r, 17.0, colors.card);
                }
                c.outline(grow(r, -0.5), 17.0, 1.0, colors.line);
                let label = if busy {
                    ui.say("Confirmer", "Confirm")
                } else {
                    &value
                };
                let centered = Text {
                    color: text,
                    ..centered
                };
                c.text(label, r, &centered);
            }
            Kind::Info(_) => {
                let info = Text {
                    wrap: true,
                    color: colors.dim,
                    ..style
                };
                c.text(&value, r, &info);
            }
        }
    }

    /// The island over a made-up desktop, with a made-up song, drawn from the current choices.
    fn preview(ui: &Ui, c: &Canvas, colors: &Colors, s: &Sample, card: Rect) {
        let ground = [0x16324a, 0x3a3560, 0x7a4058].map(|c| color(c, 1.0));
        fill_blend(c, card, 18.0, true, &ground);
        // A window and a file, for the glass to have something behind.
        let window = Rect {
            x: card.x + 34.0,
            y: card.y + 66.0,
            w: 150.0,
            h: 104.0,
        };
        c.fill(window, 10.0, color(0xffffff, 0.13));
        let line = Rect {
            x: window.x + 14.0,
            y: window.y + 18.0,
            w: 70.0,
            h: 7.0,
        };
        c.fill(line, 3.5, color(0xffffff, 0.3));
        c.circle(
            (card.x + card.w - 60.0, card.y + 90.0),
            46.0,
            color(0xffd9a0, 0.4),
        );

        let look = &s.look;
        let ink = |alpha: f32| of(look.ink, look.text(alpha));
        let (w, h) = if ui.open {
            let w = 450.0f32.min(card.w - 30.0);
            (w, w * Tab::Music.height() / logic::CARD_W)
        } else {
            let wide = if s.rest == "event" { 160.0 } else { 118.0 };
            (wide * s.size, 34.0 * s.size)
        };
        let room = (card.w - w) / 2.0 - 16.0;
        let island = Rect {
            x: card.x + (card.w - w) / 2.0 + s.side * room,
            y: card.y + if s.notch { 0.0 } else { s.gap.min(24.0) },
            w,
            h,
        };
        let radius = if ui.open { 34.0 } else { h / 2.0 } * look.corners;
        cut(c, card, || {
            let mut shape = island;
            if s.notch {
                // Its top corners are out of the screen.
                shape.y -= radius + 2.0;
                shape.h += radius + 2.0;
            }
            // A soft shadow.
            for i in 1..5 {
                let by = i as f32 * 2.0;
                c.fill(grow(shape, by), radius + by, color(0, 0.07));
            }
            let alpha = if look.fill == Fill::Glass {
                look.mix
            } else {
                1.0
            };
            let ends = [of(look.top, alpha), of(look.bottom, alpha)];
            fill_blend(c, shape, radius, look.fill == Fill::Metal, &ends);
            if ui.open && s.colored {
                // The cover, soft and dark.
                let sky = [0x1d2750, 0x5f2c37, 0x5e4429].map(|c| color(c, look.tint()));
                fill_blend(c, shape, radius, false, &sky);
            }
            if look.fill == Fill::Christmas {
                for i in 0..14 {
                    let x = island.x + 14.0 + (i * 67 % 97) as f32 / 97.0 * (w - 28.0);
                    let y = island.y + 6.0 + (i * 41 % 89) as f32 / 89.0 * (h - 12.0);
                    c.circle((x, y), 1.6, color(0xffffff, 0.35));
                }
            }
            if look.rim != 0.0 {
                let edge = if look.rim > 0.0 { 0xffffff } else { 0x000000 };
                let edge = color(edge, look.rim.abs());
                c.outline(grow(shape, -0.5), radius, 1.0, edge);
            }
            let lit = match s.colored {
                true => look.visible(rgb(0xe89aab)),
                false => look.accent.unwrap_or(look.ink),
            };
            let lit = of(lit, 1.0);
            if ui.open {
                open_island(ui, c, s, island, &ink, lit);
            } else {
                rest_island(ui, c, s, island, &ink, lit);
            }
        });

        let text = Text {
            size: 14.0,
            color: color(0xffffff, 0.92),
            ..Default::default()
        };
        let states = ui.states();
        let about = Rect {
            x: card.x + 17.0,
            y: states[0].y,
            w: (states[0].x - card.x - 34.0).max(0.0),
            h: states[0].h,
        };
        let words = ui.say(
            "Aperçu en direct, avec une chanson inventée.",
            "Live preview, with a made-up song.",
        );
        c.text(words, about, &text);
        let around = ui.rect(Node::Preview).unwrap_or(NOWHERE);
        c.fill(around, 20.0, color(0x0a0a0b, 0.82));
        let hover = match ui.hover {
            Some((Node::Preview, Part::Option(i))) => Some(i),
            _ => None,
        };
        let names = ui.states_names();
        let options = [(names[0], states[0]), (names[1], states[1])];
        let now = Some(usize::from(ui.open));
        pills(c, colors, around, &options, now, hover, 14.5);
    }

    /// The picture of the made-up song: an island at sunset.
    fn cover(c: &Canvas, r: Rect, radius: f32) {
        let sky = [0x2f3f7f, 0xd4627a, 0xffb870].map(|c| color(c, 1.0));
        fill_blend(c, r, radius, false, &sky);
        let u = r.w / 90.0;
        let mid = r.x + r.w / 2.0;
        c.circle((mid, r.y + 47.0 * u), 17.0 * u, color(0xffe9b8, 1.0));
        let island = Rect {
            x: r.x + 17.0 * u,
            y: r.y + 54.0 * u,
            w: 56.0 * u,
            h: 11.0 * u,
        };
        c.fill(island, 5.5 * u, color(0x1c2347, 1.0));
        for (i, w) in [44.0, 28.0].iter().enumerate() {
            let wave = Rect {
                x: mid - w * u / 2.0,
                y: r.y + (71.0 + i as f32 * 7.0) * u,
                w: w * u,
                h: 2.5 * u,
            };
            c.fill(wave, u, color(0x1c2347, 0.5));
        }
    }

    /// Draws parts of `music`, moved from `from` to `to`.
    fn parts(c: &Canvas, all: &[music::Part], from: Rect, to: Rect, lit: Color, faint: Color) {
        let k = to.w / from.w;
        let x = |v: f32| to.x + (v - from.x) * k;
        let y = |v: f32| v - from.y - from.h / 2.0 + to.y + to.h / 2.0;
        for (shape, light) in all {
            let color = light.map_or(faint, |a| Color { a, ..lit });
            match shape {
                Shape::Pill(r) => {
                    let r = Rect {
                        x: x(r.x),
                        y: y(r.y),
                        // What is as high as wide stays round.
                        w: if r.w > r.h { r.w * k } else { r.w },
                        h: r.h,
                    };
                    c.fill(r, r.h / 2.0, color);
                }
                Shape::Line(points, width) => {
                    for p in points.windows(2) {
                        let (a, b) = ((x(p[0].0), y(p[0].1)), (x(p[1].0), y(p[1].1)));
                        c.line(a, b, *width, color);
                    }
                }
            }
        }
    }

    fn visualiser(c: &Canvas, s: &Sample, r: Rect, lit: Color) {
        let mut ear = Ear::default();
        for peak in [0.5, 0.2, 0.7, 0.35, 0.9, 0.3, 0.6, 0.45, 0.8] {
            ear.hear(peak);
        }
        let all = music::visual(s.visual, &ear.levels, r);
        parts(c, &all, r, r, lit, lit);
    }

    /// The music of the open card, small: at the places of `logic`, as `render/card.rs` does.
    fn open_island(
        ui: &Ui,
        c: &Canvas,
        s: &Sample,
        r: Rect,
        ink: &dyn Fn(f32) -> Color,
        lit: Color,
    ) {
        let mut before = Matrix3x2::identity();
        let k = r.w / logic::CARD_W;
        unsafe {
            c.target.GetTransform(&mut before);
            let own = Matrix3x2::scale(k, k) * Matrix3x2::translation(r.x, r.y);
            c.target.SetTransform(&(own * before));
        }
        let middle = |r: Rect| (r.x + r.w / 2.0, r.y + r.h / 2.0);
        let tabs = [
            icons::MUSIC,
            icons::GLOBE,
            icons::BELL,
            icons::TERMINAL,
            icons::FOLDER,
            icons::HOUSE,
            icons::CLIPBOARD,
            icons::SLIDERS_HORIZONTAL,
            icons::GRIP,
            icons::SMARTPHONE,
            icons::HEADPHONES,
        ];
        for (i, name) in tabs.iter().enumerate() {
            let at = middle(logic::tab_rect(i, tabs.len()));
            icon(c, name, at, 17.0, ink(if i == 0 { 1.0 } else { 0.5 }));
            if i == 0 {
                c.circle((at.0, at.1 + 13.0), 1.75, ink(1.0));
            }
        }
        let gear = logic::settings_rect(tabs.len());
        icon(c, icons::SETTINGS, middle(gear), 17.0, ink(0.5));
        c.line((gear.x - 7.0, 11.0), (gear.x - 7.0, 23.0), 1.0, ink(0.5));
        c.fill(
            logic::STYLE,
            10.0,
            Color {
                a: 0.12,
                ..ink(1.0)
            },
        );
        icon(c, icons::PALETTE, middle(logic::STYLE), 17.0, ink(1.0));

        let picture = logic::COVER;
        cover(c, picture, 16.0 * s.look.corners);
        let name = Rect {
            x: picture.x + picture.w + 20.0,
            y: 62.0,
            w: 172.0,
            h: 27.0,
        };
        let bold = Text {
            size: 20.0,
            bold: true,
            color: ink(1.0),
            ..Default::default()
        };
        c.text(ui.say("Marée de minuit", "Midnight tide"), name, &bold);
        let artist = Rect {
            y: name.y + 27.0,
            h: 20.0,
            ..name
        };
        let light = Text {
            size: 15.0,
            color: ink(0.64),
            ..Default::default()
        };
        c.text("Solène Varek", artist, &light);
        for (x, action) in logic::BUTTONS {
            let name = match action {
                Action::Previous => icons::REWIND,
                Action::PlayPause => icons::PAUSE,
                _ => icons::FAST_FORWARD,
            };
            icon(c, name, (x, logic::BUTTON_Y), 26.0, ink(1.0));
        }
        let faint = Color {
            a: 0.25,
            ..ink(1.0)
        };
        let bar = music::bar(s.bar, 0.38, true);
        parts(c, &bar, logic::BAR, logic::BAR, lit, faint);
        let time = Text {
            font: Font::Mono,
            size: 13.0,
            ..bold
        };
        let line = Rect {
            y: 175.0,
            h: 20.0,
            ..logic::BAR
        };
        c.text("1:24", line, &time);
        let end = Text {
            align: Align::Right,
            ..time
        };
        c.text("\u{2212}2:17", line, &end);
        icon(c, icons::VOLUME_2, middle(logic::MUTE), 18.0, ink(0.64));
        c.fill(logic::VOLUME, 2.0, faint);
        let loud = Rect {
            w: logic::VOLUME.w * 0.6,
            ..logic::VOLUME
        };
        c.fill(loud, 2.0, ink(1.0));
        let sound = Rect {
            x: 336.0,
            y: 174.0,
            w: 70.0,
            h: 22.0,
        };
        visualiser(c, s, sound, lit);
        unsafe { c.target.SetTransform(&before) };
    }

    fn rest_island(
        ui: &Ui,
        c: &Canvas,
        s: &Sample,
        r: Rect,
        ink: &dyn Fn(f32) -> Color,
        lit: Color,
    ) {
        let text = match &*s.rest {
            "date" => ui.say("mar. 12 mai", "Tue 12 May"),
            "weather" => ui.say("18°, clair", "18°, clear"),
            "battery" => "82 %",
            "cpu" => "CPU 12 %",
            "event" => ui.say("16:30 · Café", "16:30 · Coffee"),
            "pet" => {
                // A cat's head.
                let k = s.size;
                let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0 + 2.0 * k);
                for side in [-1.0, 1.0] {
                    let base = (x + side * 5.0 * k, y - 2.0 * k);
                    let tip = (x + side * 6.5 * k, y - 10.0 * k);
                    c.line(base, tip, 4.0 * k, lit);
                }
                c.circle((x, y), 8.0 * k, lit);
                let dark = of(Look::on([lit.r, lit.g, lit.b]), 1.0);
                for side in [-1.0, 1.0] {
                    c.circle((x + side * 3.0 * k, y - 1.0 * k), 1.3 * k, dark);
                }
                return;
            }
            _ => "14:05",
        };
        let style = Text {
            size: 14.5 * s.size,
            bold: true,
            align: Align::Center,
            color: ink(1.0),
            ..Default::default()
        };
        c.text(text, r, &style);
    }

    /// The window (no node) or one of its elements, for a screen reader.
    ///
    /// Windows calls it on the thread of the window, as the thread is a single threaded apartment.
    #[implement(
        IRawElementProviderSimple,
        IRawElementProviderFragment,
        IRawElementProviderFragmentRoot,
        IToggleProvider,
        IInvokeProvider,
        IValueProvider,
        IRangeValueProvider,
        IExpandCollapseProvider,
        Agile = false
    )]
    struct Element {
        shared: Arc<Shared>,
        /// Name of the element: a row keeps it when the others move.
        key: Option<Key>,
    }

    #[derive(Clone, PartialEq)]
    enum Key {
        Node(Node),
        Row(String),
    }

    /// No element there: Windows wants a success with nothing in it.
    fn nothing() -> Error {
        Error::empty()
    }

    /// The element is gone, or the window is busy.
    fn gone() -> Error {
        Error::from_hresult(windows::core::HRESULT(UIA_E_ELEMENTNOTAVAILABLE as i32))
    }

    impl Element {
        fn new(shared: &Arc<Shared>, node: Option<Node>) -> Element {
            let key = node.map(|node| {
                let ui = shared.ui.try_lock();
                match ui.as_ref().ok().and_then(|ui| ui.row(node)) {
                    Some(row) => Key::Row(row.id.clone()),
                    None => Key::Node(node),
                }
            });
            Element {
                shared: shared.clone(),
                key,
            }
        }

        fn ui(&self) -> Result<MutexGuard<'_, Ui>> {
            self.shared.ui.try_lock().map_err(|_| gone())
        }

        /// `None` for the window.
        fn node(&self, ui: &Ui) -> Result<Option<Node>> {
            match &self.key {
                None => Ok(None),
                Some(Key::Node(node)) => Ok(Some(*node)),
                Some(Key::Row(id)) => {
                    let all = children(ui);
                    let mut found = all
                        .into_iter()
                        .filter(|n| ui.row(*n).is_some_and(|r| r.id == *id));
                    found.next().map(Some).ok_or_else(gone)
                }
            }
        }

        fn kind(&self) -> Result<Kind> {
            let ui = self.ui()?;
            let node = self.node(&ui)?.ok_or_else(gone)?;
            Ok(ui.row(node).ok_or_else(gone)?.kind.clone())
        }

        fn other(&self, node: Option<Node>) -> Element {
            Element::new(&self.shared, node)
        }

        /// Does what the reader asks, then lets the loop draw and tell the island.
        fn change(&self, act: impl FnOnce(&mut Ui, Node)) -> Result<()> {
            let node = self.node(&*self.ui()?)?.ok_or_else(gone)?;
            let mut ui = self.shared.ui.try_lock().map_err(|_| gone())?;
            if ui.row(node).is_some_and(|r| r.off) {
                let off = windows::core::HRESULT(UIA_E_ELEMENTNOTENABLED as i32);
                return Err(Error::from_hresult(off));
            }
            ui.ring = true;
            act(&mut ui, node);
            self.shared.waker.wake();
            Ok(())
        }
    }

    /// The elements inside the window: all the pages, and the rows that are off too.
    fn children(ui: &Ui) -> Vec<Node> {
        let mut all = vec![Node::Search];
        all.extend(ui.pages().into_iter().map(Node::Page));
        if ui.previews() {
            all.push(Node::Preview);
        }
        all.extend(ui.shown().into_iter().map(|(s, r)| Node::Row(s, r)));
        all.push(Node::Close);
        all
    }

    // The names are those of Windows.
    #[allow(non_upper_case_globals)]
    impl IRawElementProviderSimple_Impl for Element_Impl {
        fn ProviderOptions(&self) -> Result<ProviderOptions> {
            Ok(ProviderOptions_ServerSideProvider | ProviderOptions_UseComThreading)
        }

        fn GetPatternProvider(&self, pattern: UIA_PATTERN_ID) -> Result<IUnknown> {
            let node = self.node(&*self.ui()?)?;
            let kind = self.kind().ok();
            let has = match kind {
                Some(Kind::Switch(_)) => pattern == UIA_TogglePatternId,
                Some(Kind::Button { .. } | Kind::File { .. }) => pattern == UIA_InvokePatternId,
                Some(Kind::Keys(_)) => {
                    pattern == UIA_InvokePatternId || pattern == UIA_ValuePatternId
                }
                Some(kind @ Kind::Choice { .. }) => {
                    pattern == UIA_ValuePatternId
                        || pattern == UIA_ExpandCollapsePatternId && !kind.pills()
                }
                Some(Kind::Slider { .. }) => pattern == UIA_RangeValuePatternId,
                Some(Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. } | Kind::Info(_)) => {
                    pattern == UIA_ValuePatternId
                }
                None if node == Some(Node::Search) => pattern == UIA_ValuePatternId,
                None => node.is_some() && pattern == UIA_InvokePatternId,
            };
            if !has {
                return Err(nothing());
            }
            match pattern {
                UIA_TogglePatternId => self.to_interface::<IToggleProvider>().cast(),
                UIA_InvokePatternId => self.to_interface::<IInvokeProvider>().cast(),
                UIA_ExpandCollapsePatternId => {
                    self.to_interface::<IExpandCollapseProvider>().cast()
                }
                UIA_RangeValuePatternId => self.to_interface::<IRangeValueProvider>().cast(),
                _ => self.to_interface::<IValueProvider>().cast(),
            }
        }

        fn GetPropertyValue(&self, property: UIA_PROPERTY_ID) -> Result<VARIANT> {
            let ui = self.ui()?;
            let node = self.node(&ui)?;
            let row = node.and_then(|n| ui.row(n));
            let text = |s: &str| Ok(VARIANT::from(s));
            match property {
                UIA_NamePropertyId => match (node, row) {
                    (_, Some(row)) => text(&row.label),
                    (None, _) => text(ui.say("Réglages", "Settings")),
                    (Some(Node::Search), _) => {
                        text(ui.say("Rechercher un réglage", "Search the settings"))
                    }
                    (Some(Node::Page(page)), _) => text(page.name(ui.french)),
                    (Some(node @ Node::Preview), _) => {
                        let name = ui.say("Aperçu de l'îlot", "Preview of the island");
                        text(&format!("{name}, {}", spoken(&ui, node)))
                    }
                    _ => text(ui.say("Fermer", "Close")),
                },
                UIA_HelpTextPropertyId => {
                    let lines = row.map_or(vec![], |r| vec![ui.error(&r.id), &r.help]);
                    text(lines.join(" ").trim())
                }
                UIA_ControlTypePropertyId => {
                    let kind = match (node, row.map(|r| &r.kind)) {
                        (None, _) => UIA_WindowControlTypeId,
                        (Some(Node::Search), _) => UIA_EditControlTypeId,
                        (Some(Node::Page(_)), _) => UIA_TabItemControlTypeId,
                        (_, Some(Kind::Switch(_))) => UIA_CheckBoxControlTypeId,
                        (_, Some(Kind::Choice { .. })) => UIA_ComboBoxControlTypeId,
                        (_, Some(Kind::Slider { .. })) => UIA_SliderControlTypeId,
                        (_, Some(Kind::Text(_) | Kind::Color(_) | Kind::Secret { .. })) => {
                            UIA_EditControlTypeId
                        }
                        (_, Some(Kind::Info(_))) => UIA_TextControlTypeId,
                        _ => UIA_ButtonControlTypeId,
                    };
                    Ok(VARIANT::from(kind.0))
                }
                UIA_IsKeyboardFocusablePropertyId => {
                    Ok(VARIANT::from(node.is_some() && row.is_none_or(|r| !r.off)))
                }
                UIA_IsEnabledPropertyId => Ok(VARIANT::from(row.is_none_or(|r| !r.off))),
                UIA_HasKeyboardFocusPropertyId => {
                    let front = unsafe { GetForegroundWindow() } == self.shared.hwnd();
                    Ok(VARIANT::from(front && node == Some(ui.focus)))
                }
                UIA_IsPasswordPropertyId => {
                    let secret = matches!(row.map(|r| &r.kind), Some(Kind::Secret { .. }));
                    Ok(VARIANT::from(secret))
                }
                UIA_IsOffscreenPropertyId => {
                    let view = ui.view();
                    let out = matches!(node, Some(Node::Row(..) | Node::Preview))
                        && node
                            .and_then(|n| ui.rect(n))
                            .is_none_or(|r| r.y + r.h <= view.y || r.y >= view.y + view.h);
                    Ok(VARIANT::from(out))
                }
                UIA_IsControlElementPropertyId | UIA_IsContentElementPropertyId => {
                    Ok(VARIANT::from(true))
                }
                _ => Ok(VARIANT::default()),
            }
        }

        fn HostRawElementProvider(&self) -> Result<IRawElementProviderSimple> {
            match self.key {
                None => unsafe { UiaHostProviderFromHwnd(self.shared.hwnd()) },
                Some(_) => Err(nothing()),
            }
        }
    }

    // The names are those of Windows.
    #[allow(non_upper_case_globals)]
    impl IRawElementProviderFragment_Impl for Element_Impl {
        fn Navigate(&self, direction: NavigateDirection) -> Result<IRawElementProviderFragment> {
            let ui = self.ui()?;
            let all = children(&ui);
            let node = self.node(&ui)?;
            let place = all.iter().position(|n| Some(*n) == node);
            let to = match direction {
                NavigateDirection_Parent if node.is_some() => {
                    return Ok(self.other(None).into());
                }
                NavigateDirection_FirstChild if node.is_none() => all.first(),
                NavigateDirection_LastChild if node.is_none() => all.last(),
                NavigateDirection_NextSibling => place.and_then(|i| all.get(i + 1)),
                NavigateDirection_PreviousSibling => place
                    .and_then(|i| i.checked_sub(1))
                    .and_then(|i| all.get(i)),
                _ => None,
            };
            to.map(|n| self.other(Some(*n)).into()).ok_or_else(nothing)
        }

        fn GetRuntimeId(&self) -> Result<*mut SAFEARRAY> {
            let id = match &self.key {
                // The one of the window itself serves.
                None => return Err(nothing()),
                Some(Key::Node(Node::Search)) => [0, 0],
                Some(Key::Node(Node::Page(page))) => [1, *page as i32],
                Some(Key::Node(Node::Preview)) => [4, 0],
                Some(Key::Row(id)) => {
                    // FNV-1a: the same number for the same row as long as the window lives.
                    let hash = id.bytes().fold(0x811c9dc5u32, |h, b| {
                        (h ^ b as u32).wrapping_mul(0x01000193)
                    });
                    [2, hash as i32]
                }
                Some(Key::Node(_)) => [3, 0],
            };
            unsafe {
                let array = SafeArrayCreateVector(VT_I4, 0, 3);
                if array.is_null() {
                    return Err(E_OUTOFMEMORY.into());
                }
                for (i, v) in [UiaAppendRuntimeId as i32, id[0], id[1]].iter().enumerate() {
                    if let Err(e) = SafeArrayPutElement(array, &(i as i32), (&raw const *v).cast())
                    {
                        let _ = SafeArrayDestroy(array);
                        return Err(e);
                    }
                }
                Ok(array)
            }
        }

        fn BoundingRectangle(&self) -> Result<UiaRect> {
            let mut window = RECT::default();
            unsafe { GetWindowRect(self.shared.hwnd(), &mut window)? };
            let ui = self.ui()?;
            let zoom = f32::from_bits(self.shared.zoom.load(Relaxed));
            let r = match self.node(&ui)? {
                Some(node) => ui.rect(node).ok_or_else(gone)?,
                None => Rect {
                    x: 0.0,
                    y: 0.0,
                    w: ui.size.0,
                    h: ui.size.1,
                },
            };
            Ok(UiaRect {
                left: window.left as f64 + (r.x * zoom) as f64,
                top: window.top as f64 + (r.y * zoom) as f64,
                width: (r.w * zoom) as f64,
                height: (r.h * zoom) as f64,
            })
        }

        fn GetEmbeddedFragmentRoots(&self) -> Result<*mut SAFEARRAY> {
            Err(nothing())
        }

        fn SetFocus(&self) -> Result<()> {
            self.change(|ui, node| ui.set_focus(node))
        }

        fn FragmentRoot(&self) -> Result<IRawElementProviderFragmentRoot> {
            Ok(self.other(None).into())
        }
    }

    impl IRawElementProviderFragmentRoot_Impl for Element_Impl {
        fn ElementProviderFromPoint(&self, x: f64, y: f64) -> Result<IRawElementProviderFragment> {
            let mut window = RECT::default();
            unsafe { GetWindowRect(self.shared.hwnd(), &mut window)? };
            let zoom = f32::from_bits(self.shared.zoom.load(Relaxed));
            let x = (x as f32 - window.left as f32) / zoom;
            let y = (y as f32 - window.top as f32) / zoom;
            let node = self.ui()?.hit(x, y).map(|h| h.0);
            Ok(self.other(node).into())
        }

        fn GetFocus(&self) -> Result<IRawElementProviderFragment> {
            let focus = self.ui()?.focus;
            Ok(self.other(Some(focus)).into())
        }
    }

    impl IToggleProvider_Impl for Element_Impl {
        fn Toggle(&self) -> Result<()> {
            self.change(Ui::act)
        }

        fn ToggleState(&self) -> Result<ToggleState> {
            Ok(match self.kind()? {
                Kind::Switch(true) => ToggleState_On,
                _ => ToggleState_Off,
            })
        }
    }

    impl IInvokeProvider_Impl for Element_Impl {
        fn Invoke(&self) -> Result<()> {
            self.change(Ui::act)
        }
    }

    impl IExpandCollapseProvider_Impl for Element_Impl {
        fn Expand(&self) -> Result<()> {
            self.change(|ui, node| {
                if !(ui.busy && ui.focus == node) {
                    ui.act(node);
                }
            })
        }

        fn Collapse(&self) -> Result<()> {
            self.change(|ui, node| ui.busy &= ui.focus != node)
        }

        fn ExpandCollapseState(&self) -> Result<ExpandCollapseState> {
            let ui = self.ui()?;
            let open = ui.busy && self.node(&ui)? == Some(ui.focus);
            Ok(if open {
                ExpandCollapseState_Expanded
            } else {
                ExpandCollapseState_Collapsed
            })
        }
    }

    impl IValueProvider_Impl for Element_Impl {
        fn SetValue(&self, value: &PCWSTR) -> Result<()> {
            // SAFETY: Windows gives a text that ends.
            let value = unsafe { value.to_string() }.map_err(|_| Error::from(E_INVALIDARG))?;
            if IValueProvider_Impl::IsReadOnly(self)?.as_bool() {
                return Err(E_ACCESSDENIED.into());
            }
            self.change(|ui, node| {
                ui.set_focus(node);
                let option = match ui.row(node).map(|r| &r.kind) {
                    Some(Kind::Choice { options, .. }) => options.iter().position(|o| o.1 == value),
                    _ => None,
                };
                if let Some(i) = option {
                    ui.choose(node, i);
                } else if node == Node::Search {
                    ui.query = Field::new("");
                    ui.text(&value);
                } else if ui.is_text(node) {
                    ui.edit = Field::new("");
                    ui.text(&value);
                    ui.commit();
                }
            })
        }

        fn Value(&self) -> Result<BSTR> {
            let ui = self.ui()?;
            let node = self.node(&ui)?.ok_or_else(gone)?;
            let text = match ui.row(node).map(|r| &r.kind) {
                None => ui.query.text.clone(),
                // Never read aloud.
                Some(Kind::Secret { .. }) => String::new(),
                Some(Kind::Text(_) | Kind::Color(_)) if ui.focus == node => ui.edit.text.clone(),
                Some(kind) => value_text(kind),
            };
            Ok(BSTR::from(text))
        }

        fn IsReadOnly(&self) -> Result<BOOL> {
            Ok(matches!(self.kind(), Ok(Kind::Info(_) | Kind::Keys(_))).into())
        }
    }

    impl IRangeValueProvider_Impl for Element_Impl {
        fn SetValue(&self, value: f64) -> Result<()> {
            self.change(|ui, node| {
                ui.set_focus(node);
                ui.slide(node, value, false, false);
            })
        }

        fn Value(&self) -> Result<f64> {
            self.range(|now, _, _, _| now)
        }

        fn IsReadOnly(&self) -> Result<BOOL> {
            Ok(false.into())
        }

        fn Maximum(&self) -> Result<f64> {
            self.range(|_, _, max, _| max)
        }

        fn Minimum(&self) -> Result<f64> {
            self.range(|_, min, _, _| min)
        }

        fn LargeChange(&self) -> Result<f64> {
            self.range(|_, _, _, step| step * 10.0)
        }

        fn SmallChange(&self) -> Result<f64> {
            self.range(|_, _, _, step| step)
        }
    }

    impl Element {
        fn range(&self, get: impl Fn(f64, f64, f64, f64) -> f64) -> Result<f64> {
            match self.kind()? {
                Kind::Slider {
                    now,
                    min,
                    max,
                    step,
                    ..
                } => Ok(get(now, min, max, step)),
                _ => Err(gone()),
            }
        }
    }

    /// What a screen reader finds in the window: their names and their kinds.
    fn read_as_reader() -> Result<String> {
        unsafe {
            CoInitializeEx(None, COINIT_MULTITHREADED).ok()?;
            let reader: IUIAutomation =
                CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER)?;
            let window = FindWindowW(w!("orbit-panel"), None)?;
            let root = reader.ElementFromHandle(window)?;
            let found = root.FindAll(TreeScope_Children, &reader.CreateTrueCondition()?)?;
            let mut names = vec![String::from_utf16_lossy(&root.CurrentName()?)];
            for i in 0..found.Length()? {
                let element = found.GetElement(i)?;
                let name = String::from_utf16_lossy(&element.CurrentName()?);
                names.push(format!("{name} ({})", element.CurrentControlType()?.0));
            }
            Ok(format!("{} elements: {}", names.len(), names.join(", ")))
        }
    }

    /// `--probe-settings`: the real window and all its pages, on default settings that are never
    /// saved. Closes with Escape. The log gets the identifiers of what changed, not the values.
    pub fn probe() -> Result<()> {
        use crate::config::Config;
        let french =
            unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() } & 0x3ff == 0x0c;
        let mut config = Config::load(None);
        let describe = |config: &Config| {
            let mut all = config.sections(french, &[("other".into(), "Test".into())]);
            all.extend(crate::extras::describe(french, &Default::default()));
            all.extend(crate::hub::describe(french, &crate::hotkeys::defaults()));
            all.insert(0, crate::startup::section(french));
            all.push(crate::install::section(french));
            all
        };
        let own = |config: &Config, id: &str| {
            let all = config.sections(french, &[]);
            all.iter().flat_map(|s| &s.rows).any(|r| r.id == id)
        };
        let (tx, rx) = channel();
        let window = Window::open(french, describe(&config), move |event| {
            let _ = tx.send(event);
        })?;
        match read_as_reader() {
            Ok(found) => crate::log(&format!("settings probe, screen reader: {found}")),
            Err(e) => crate::log(&format!("settings probe, screen reader: {e}")),
        }
        // Never left open by accident.
        while let Ok(Event::Change(change)) = rx.recv_timeout(Duration::from_secs(300)) {
            crate::log(&format!("settings probe: {} changed", change.id));
            // Those of the modules only change on the screen.
            if !own(&config, &change.id) {
                continue;
            }
            let done = config.apply(&change);
            if !change.live {
                window.update(describe(&config));
            }
            if let Err(problem) = done {
                window.fail(&change.id, problem.text(french));
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: f32 = 1000.0;
    const H: f32 = 925.0;

    /// Letters as wide as they are high, a hair more than a real font.
    fn measure(text: &str, width: f32, size: f32, _: bool) -> (f32, f32) {
        let w = text.chars().count() as f32 * size * 0.6;
        let lines = (w / width).ceil().max(1.0);
        (w.min(width), lines * size * 1.4)
    }

    fn choice(now: &str) -> Kind {
        let options = [
            ("a", "Première"),
            // Too long for pills.
            (
                "b",
                "Deuxième, qui explique longuement tout ce qu'elle change dans l'app",
            ),
            ("c", "Troisième"),
        ];
        Kind::Choice {
            now: now.into(),
            options: options.map(|o| (o.0.into(), o.1.into())).into(),
        }
    }

    fn slider(now: f64) -> Kind {
        Kind::Slider {
            now,
            min: 0.0,
            max: 1.0,
            step: 0.1,
            unit: String::new(),
        }
    }

    fn sample() -> Vec<Section> {
        vec![
            Section::new(
                Page::General,
                "Base",
                vec![
                    Row::new("on", "Activé à l'ouverture", Kind::Switch(false)),
                    Row::new("pick", "Thème", choice("a")).help("Une aide assez longue"),
                    Row::new("level", "Niveau", slider(0.2)),
                    Row::new("name", "Nom", Kind::Text("Zoé".into())),
                ],
            ),
            Section::new(
                Page::Access,
                "Clés",
                vec![
                    Row::new("key", "Mot de passe", Kind::Secret { set: true }),
                    Row::new("keys", "Raccourci", Kind::Keys("Ctrl+Alt+M".into())),
                    Row::new(
                        "erase",
                        "Effacer",
                        Kind::Button {
                            label: "Effacer".into(),
                            confirm: true,
                        },
                    ),
                    Row::new("about", "Version", Kind::Info("1".into())),
                ],
            ),
        ]
    }

    fn ui() -> Ui {
        let mut ui = Ui::new(true, sample());
        ui.layout(W, H, &measure);
        ui
    }

    /// What changed since the last call: identifiers and values.
    fn changes(ui: &mut Ui) -> Vec<(String, Json)> {
        ui.effects
            .drain(..)
            .filter_map(|e| match e {
                Effect::Change(c) => Some((c.id, c.value)),
                _ => None,
            })
            .collect()
    }

    fn one(id: &str, value: Json) -> Vec<(String, Json)> {
        vec![(id.into(), value)]
    }

    fn click(ui: &mut Ui, r: Rect) {
        let (x, y) = (r.x + r.w / 2.0, r.y + r.h / 2.0);
        ui.down(x, y);
        ui.layout(W, H, &measure);
        ui.up(x, y);
        ui.layout(W, H, &measure);
    }

    #[test]
    fn the_keyboard_reaches_and_changes_everything() {
        let mut ui = ui();
        let count = ui.nodes().len();
        let mut seen = vec![ui.focus];
        for _ in 1..count {
            ui.key(TAB, 0);
            assert!(!seen.contains(&ui.focus));
            seen.push(ui.focus);
        }
        ui.key(TAB, 0);
        assert_eq!(ui.focus, Node::Search);
        ui.key(TAB, SHIFT);
        assert_eq!(ui.focus, Node::Close);

        ui.set_focus(Node::Row(0, 0));
        ui.key(SPACE, 0);
        assert_eq!(changes(&mut ui), one("on", Json::Bool(true)));
        // A closed choice goes round; an open one shows its options first.
        ui.key(DOWN, 0);
        ui.key(LEFT, 0);
        assert_eq!(changes(&mut ui), one("pick", "c".into()));
        ui.key(ENTER, 0);
        ui.key(UP, 0);
        ui.key(ESCAPE, 0);
        assert!(!ui.busy && changes(&mut ui).is_empty());
        ui.key(ENTER, 0);
        ui.key(UP, 0);
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), one("pick", "b".into()));
        ui.key(DOWN, 0);
        ui.key(RIGHT, 0);
        assert_eq!(changes(&mut ui), one("level", Json::Number(0.3)));
        ui.key(PAGE_UP, 0);
        ui.key(END, 0);
        assert_eq!(changes(&mut ui), one("level", Json::Number(1.0)));
        // Pages, then out.
        ui.set_focus(Node::Page(Page::General));
        ui.key(DOWN, 0);
        assert_eq!(
            (ui.focus, ui.page),
            (Node::Page(Page::Access), Page::Access)
        );
        ui.key(ESCAPE, 0);
        assert_eq!(ui.effects, [Effect::Close]);
    }

    #[test]
    fn a_text_is_kept_on_leaving_and_given_up_with_escape() {
        let mut ui = ui();
        ui.set_focus(Node::Row(0, 3));
        ui.text("Léa");
        ui.key(ESCAPE, 0);
        assert_eq!(ui.edit.text, "Zoé");
        ui.text("Léa 🎵");
        ui.key(BACK, 0);
        ui.key(TAB, 0);
        assert_eq!(changes(&mut ui), one("name", "Léa ".into()));
        // Nothing new: nothing said.
        ui.key(TAB, SHIFT);
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), []);
        ui.key(0x41, CTRL);
        ui.key(0x43, CTRL);
        ui.key(0x56, CTRL);
        assert_eq!(ui.effects, [Effect::Copy("Léa ".into()), Effect::Paste]);
        // AltGr is Ctrl and Alt together: it types.
        ui.effects.clear();
        ui.key(0x56, CTRL | ALT);
        assert_eq!(ui.effects, []);
    }

    #[test]
    fn a_secret_is_never_shown_nor_copied() {
        let mut ui = ui();
        ui.set_focus(Node::Page(Page::Access));
        ui.set_focus(Node::Row(1, 0));
        ui.text("hunter2é");
        assert_eq!(ui.field_text(), dots(8));
        ui.key(0x41, CTRL);
        ui.key(0x43, CTRL);
        assert_eq!(ui.effects, []);
        ui.key(ENTER, 0);
        let said = ui.effects.pop();
        assert!(
            matches!(said, Some(Effect::Change(c)) if c.secret && c.value == "hunter2é".into())
        );
        assert_eq!(ui.edit.text, "");
        assert!(!format!("{:?}", ui.sections).contains("hunter"));
        // Erasing an empty field forgets the secret, once.
        ui.key(BACK, 0);
        ui.key(BACK, 0);
        assert_eq!(changes(&mut ui), one("key", "".into()));
    }

    #[test]
    fn a_shortcut_is_read_from_the_keys() {
        let mut ui = ui();
        ui.set_focus(Node::Page(Page::Access));
        ui.set_focus(Node::Row(1, 1));
        ui.key(ENTER, 0);
        assert!(ui.listening());
        // The modifiers come first, alone.
        ui.key(0x11, CTRL);
        ui.key(0x41, 0);
        ui.key(0x41, SHIFT);
        assert!(ui.listening());
        ui.key(0x4b, CTRL | SHIFT);
        assert_eq!(changes(&mut ui), one("keys", "Ctrl+Shift+K".into()));
        ui.key(ENTER, 0);
        ui.key(ESCAPE, 0);
        assert_eq!(changes(&mut ui), []);
        ui.key(ENTER, 0);
        ui.key(DELETE, 0);
        assert_eq!(changes(&mut ui), one("keys", "".into()));
    }

    #[test]
    fn the_search_ignores_accents_and_looks_everywhere() {
        let mut ui = ui();
        let mut found = |text: &str| {
            ui.query = Field::new("");
            ui.focus = Node::Search;
            ui.text(text);
            ui.shown()
        };
        assert_eq!(found("ACTIVE"), [(0, 0)]);
        assert_eq!(found("theme"), [(0, 1)]);
        assert_eq!(found("e\u{301}s passe"), [(1, 0)]);
        assert_eq!(found("deuxieme"), [(0, 1)]);
        assert_eq!(found("cles"), (0..4).map(|r| (1, r)).collect::<Vec<_>>());
        assert_eq!(found("introuvable"), []);
        ui.layout(W, H, &measure);
        ui.key(ENTER, 0);
        assert_eq!(ui.focus, Node::Search);
        // Tab goes to what was found.
        ui.query = Field::new("theme");
        ui.key(TAB, 0);
        assert_eq!((ui.focus, &*ui.query.text), (Node::Row(0, 1), "theme"));
        ui.key(TAB, SHIFT);
        ui.key(ESCAPE, 0);
        assert_eq!((ui.shown().len(), ui.effects.len()), (4, 0));
    }

    #[test]
    fn the_mouse_does_as_the_keyboard() {
        let mut ui = ui();
        let r = ui.items[0].label;
        click(&mut ui, r);
        assert_eq!(changes(&mut ui), one("on", Json::Bool(true)));
        // Beside the control of a choice, a click only takes the focus.
        let r = ui.items[1].label;
        click(&mut ui, r);
        assert!(!ui.busy);
        let r = ui.items[1].control;
        click(&mut ui, r);
        let r = ui.items[1].options[2];
        click(&mut ui, r);
        assert_eq!(changes(&mut ui), one("pick", "c".into()));
        // A slider tells each step, then the last one for good.
        let track = slider_track(ui.items[2].control);
        ui.down(track.x + track.w / 2.0, track.y);
        ui.moved(track.x + 1e4, 0.0);
        ui.update(sample());
        ui.up(track.x + 1e4, 0.0);
        let told: Vec<_> = ui
            .effects
            .drain(..)
            .map(|e| match e {
                Effect::Change(c) => (c.value, c.live),
                e => panic!("{e:?}"),
            })
            .collect();
        let number = Json::Number;
        assert_eq!(
            told,
            [
                (number(0.5), true),
                (number(1.0), true),
                (number(1.0), false)
            ]
        );
        // The header moves the window, and a press that slides away does nothing.
        ui.down(20.0, 20.0);
        assert_eq!(ui.effects, [Effect::DragWindow(20.0, 20.0)]);
        ui.effects.clear();
        let close = ui.close_rect();
        ui.down(close.x + 5.0, close.y + 5.0);
        ui.up(300.0, 300.0);
        assert_eq!(ui.effects, []);
        click(&mut ui, close);
        assert_eq!(ui.effects, [Effect::Close]);
    }

    #[test]
    fn what_cannot_be_undone_asks_twice() {
        let mut ui = ui();
        ui.set_focus(Node::Page(Page::Access));
        ui.set_focus(Node::Row(1, 2));
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), []);
        // Leaving takes the question back.
        ui.key(DOWN, 0);
        ui.key(UP, 0);
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), []);
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), one("erase", Json::Null));
    }

    #[test]
    fn an_update_leaves_the_user_where_they_are() {
        let mut ui = ui();
        ui.set_focus(Node::Row(0, 3));
        ui.text("Lé");
        let mut new = sample();
        new[0].rows.remove(0);
        new.insert(0, Section::new(Page::Look, "Nouveau", vec![]));
        ui.update(new);
        assert_eq!((ui.focus, ui.page), (Node::Row(1, 2), Page::General));
        assert_eq!(ui.edit.text, "Lé");
        // The row goes away, then every section.
        ui.update(vec![Section::new(Page::General, "Base", vec![])]);
        assert_eq!(ui.focus, Node::Page(Page::General));
        ui.update(vec![]);
        ui.layout(W, H, &measure);
        for key in [UP, DOWN, ENTER, TAB, TAB, TAB, LEFT, HOME] {
            ui.key(key, 0);
        }
        ui.fail("gone".into(), "x".into());
        ui.layout(0.0, 0.0, &measure);
    }

    #[test]
    fn an_error_stays_until_the_next_change() {
        let mut ui = ui();
        let before = ui.items[0].all.h;
        ui.fail(
            "on".into(),
            "Impossible pour une raison assez longue".into(),
        );
        ui.layout(W, H, &measure);
        assert!(ui.items[0].all.h > before && ui.items[0].error.h > 0.0);
        ui.act(Node::Row(0, 0));
        assert_eq!(ui.error("on"), "");
    }

    #[test]
    fn the_focus_stays_in_view_and_rows_never_overlap() {
        for (w, h) in [(700.0, 200.0), (340.0, 260.0), (700.0, 2000.0)] {
            let mut ui = ui();
            for open in [false, true] {
                for r in 0..4 {
                    ui.set_focus(Node::Row(0, r));
                    ui.busy = open;
                    ui.layout(w, h, &measure);
                    let view = ui.view();
                    let all = &ui.items[r].all;
                    assert!(all.y >= view.y - 0.1 || all.h > view.h || ui.busy);
                    assert!(all.y < view.y + view.h);
                    for pair in ui.items.windows(2) {
                        assert!(pair[0].all.y + pair[0].all.h <= pair[1].all.y);
                    }
                    for i in &ui.items {
                        let inside = |r: &Rect| r.y >= i.all.y && r.y + r.h <= i.all.y + i.all.h;
                        assert!(inside(&i.control) && i.options.iter().all(inside));
                        assert!(i.label.x + i.label.w <= i.control.x);
                    }
                }
            }
            ui.wheel(1_000_000);
            ui.layout(w, h, &measure);
            assert!(ui.scroll <= (ui.total - ui.view().h).max(0.0));
            ui.wheel(i32::MIN);
            ui.layout(w, h, &measure);
            assert_eq!(ui.scroll, 0.0);
        }
    }

    #[test]
    fn the_caret_goes_where_the_text_is_clicked() {
        let mut ui = ui();
        ui.set_focus(Node::Row(0, 3));
        ui.layout(W, H, &measure);
        let r = ui.items[3].control;
        let letter = VALUE * 0.6;
        for (x, place) in [(0.0, 0), (letter * 1.9, 2), (letter * 2.9, 4), (150.0, 4)] {
            ui.down(r.x + FIELD_PAD + x, r.y + 5.0);
            ui.layout(W, H, &measure);
            assert_eq!(ui.edit.caret, place);
        }
        // A long text slides under its field.
        ui.text(&"é".repeat(300));
        assert!(ui.field_shift(&measure) > 0.0);
        ui.text(&"x".repeat(Field::MAX));
        assert!(ui.edit.text.len() < Field::MAX);
    }

    fn chosen(ui: &Ui) -> String {
        value_text(&ui.sections[0].rows[1].kind)
    }

    #[test]
    fn a_few_short_options_show_at_once() {
        let mut all = sample();
        let options = [("a", "Bas"), ("b", "Gauche"), ("c", "Droite")];
        let kind = Kind::Choice {
            now: "a".into(),
            options: options.map(|o| (o.0.into(), o.1.into())).into(),
        };
        all[0].rows[1].kind = kind.clone();
        let mut ui = Ui::new(true, all);
        ui.layout(W, H, &measure);
        assert_eq!(ui.items[1].options.len(), 3);
        let r = ui.items[1].options[2];
        click(&mut ui, r);
        assert_eq!((chosen(&ui), ui.busy), ("Droite".into(), false));
        ui.key(ENTER, 0);
        ui.key(RIGHT, 0);
        assert_eq!(chosen(&ui), "Gauche");
        // Narrow, they go below the text, on several lines inside the row.
        ui.layout(330.0, H, &measure);
        let item = &ui.items[1];
        assert!(item.control.y >= item.help.y + item.help.h);
        let view = ui.view();
        for o in &item.options {
            assert!(o.x + o.w <= view.x + view.w && o.y + o.h <= item.all.y + item.all.h);
        }
    }

    #[test]
    fn a_row_that_is_off_cannot_change() {
        let mut all = sample();
        for row in &mut all[0].rows {
            row.off = true;
        }
        let mut ui = Ui::new(true, all.clone());
        ui.layout(W, H, &measure);
        assert_eq!(ui.nodes().len(), 3);
        for i in 0..ui.items.len() {
            let r = ui.items[i].control;
            click(&mut ui, r);
            ui.set_focus(Node::Row(0, i));
            ui.text("x");
            for key in [ENTER, RIGHT, END, ENTER, TAB] {
                ui.key(key, 0);
            }
        }
        assert_eq!(changes(&mut ui), []);
        assert_eq!(ui.sections, all);
    }

    #[test]
    fn a_colour_is_picked_or_written_and_the_preview_follows() {
        let rows = vec![
            Row::new(config::ACCENT, "Couleur", Kind::Color(String::new())),
            Row::new(config::SHAPE, "Forme", choice("notch")),
        ];
        let mut ui = Ui::new(true, vec![Section::new(Page::Look, "Couleurs", rows)]);
        // The only page there is.
        ui.update(ui.sections.clone());
        ui.layout(W, H, &measure);
        assert_eq!(ui.page, Page::Look);
        assert!(ui.sample().look.accent.is_none() && ui.sample().notch);
        let r = ui.items[0].options[3];
        click(&mut ui, r);
        assert_eq!(changes(&mut ui), one(config::ACCENT, SWATCHES[3].into()));
        assert!(ui.sample().look.accent.is_some());
        ui.key(0x41, CTRL);
        ui.text("#3b82f6");
        ui.key(ENTER, 0);
        assert_eq!(changes(&mut ui), one(config::ACCENT, "#3b82f6".into()));
        // Closed, then open again.
        ui.set_focus(Node::Preview);
        ui.key(SPACE, 0);
        assert!(!ui.open);
        let [_, open] = ui.states();
        click(&mut ui, open);
        assert!(ui.open);
        assert!(SWATCHES[1..].iter().all(|c| parse_rgb(c).is_some()));
    }

    #[test]
    fn every_page_is_at_its_place() {
        for (i, (page, ..)) in Page::ALL.iter().enumerate() {
            assert_eq!(*page as usize, i);
        }
    }
}
