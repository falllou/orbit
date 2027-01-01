//! What the hub shows of the reminders, the agenda, the widgets, the game band, OBS and exports.

use crate::agenda::{self, Agenda};
use crate::ambience::{self, Ambience};
use crate::band::{self, Access, Band, Corner};
use crate::config::Problem;
use crate::drawer::{Drawer, Site, State};
use crate::explorer::{self, Explorer};
use crate::export::{self, Exports};
use crate::hub::{Act, Item, News, line, note, switch};
use crate::icons;
use crate::install;
use crate::json::Json;
use crate::launcher::{self, Pick};
use crate::logic;
use crate::look::parse_rgb;
use crate::media::Track;
use crate::obs::{self, Link, Obs};
use crate::phone::{self, Phone};
use crate::phone_link::PhoneLink;
use crate::prompt;
use crate::reminders::Reminders;
use crate::settings::{Change, Kind, Page, Row, Section};
use crate::switcher::{Style, Switcher};
use crate::taskbar::layout::Edge;
use crate::taskbar::{self, Taskbar};
use crate::update::{self, Updates};
use crate::wallpaper::{self, Fit, Scene, Wallpaper};
use crate::widgets::{self, Widgets};
use crate::{perf, store};
use crate::{windows_search, windows_start};
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;
use windows::Win32::Foundation::POINT;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, w};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Part {
    Sources,
    Widgets,
    Live,
}

/// What a click on one of these lines does.
#[derive(Clone, Debug, PartialEq)]
pub enum Do {
    Unfold(Part),
    NewReminder,
    Done(u64),
    Snooze(u64, i64),
    Drop(u64),
    AddSource,
    DropSource(u64),
    Refresh,
    Widget(widgets::Kind),
    Band,
    BandGames,
    BandItem(band::Item),
    BandCorner(Corner),
    AllowFrames,
    Obs,
    ObsPassword,
    ObsRetry,
    Send(obs::Action),
    /// Asks which folder.
    Export,
    ExportFolder(Option<PathBuf>),
    /// Asks which video the first time.
    Wallpaper,
    WallpaperPick(Option<String>),
    /// The video of a screen, or of all.
    WallpaperVideo(Option<String>, PathBuf),
    /// None for the video.
    WallpaperScene(Option<Scene>),
    /// Asks for the program.
    ExplorerPick,
    Explorer(Explorer),
    /// Turns the search of Windows off, or back on.
    WindowsSearch(bool),
    WindowsSearchDone(bool),
    WindowsStart(bool),
    /// The administrator agreed, or not.
    WindowsStartDone(bool),
    PhoneLink,
    WallpaperFit,
    WallpaperBattery,
    /// From 0 to 2.
    Brightness(f32),
    Saturation(f32),
    /// Of the drawing: from 0 to 2, and empty for its own colour.
    Speed(f32),
    Colour(String),
    Switcher(Option<Style>),
    Drawer(bool),
    Taskbar(bool),
    ShowDrawer,
    NewSite,
    AddSite(Site),
    Site(usize),
    DropSite(usize),
    Phone(bool),
    OpenPhone,
}

struct Texts {
    remind: &'static str,
    done: &'static str,
    later: &'static str,
    much_later: &'static str,
    drop: &'static str,
    going: &'static str,
    calendars: &'static str,
    add: &'static str,
    refresh: &'static str,
    confirm: &'static str,
    not_started: &'static str,
    not_saved: &'static str,
    search_kept: &'static str,
    start_kept: &'static str,
    refused: &'static str,
    drawer: &'static str,
    show_drawer: &'static str,
    bad_site: &'static str,
    too_many: &'static str,
    phone: &'static str,
    taskbar: &'static str,
    no_taskbar: &'static str,
    phone_off: &'static str,
    copy_text: &'static str,
    received: &'static str,
    sent: &'static str,
}

fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            remind: "Nouveau rappel…",
            done: "Fait",
            later: "Reporter de 10 min",
            much_later: "Reporter d'une heure",
            drop: "Supprimer",
            going: "En cours",
            calendars: "Agendas suivis",
            add: "Ajouter un agenda…",
            refresh: "Actualiser les agendas",
            confirm: "Confirmer : passer en direct maintenant",
            not_started: "Impossible à démarrer",
            not_saved: "Non enregistré",
            search_kept: "La recherche de Windows n'a pas changé.",
            start_kept: "Le menu Démarrer de Windows n'a pas changé.",
            refused: "OBS a refusé",
            drawer: "Tiroir web",
            show_drawer: "Rouvrir la page web",
            bad_site: "Il faut une adresse https",
            too_many: "Trop de sites",
            phone: "Téléphone",
            taskbar: "Barre des tâches et menu Démarrer d'ORBIT",
            no_taskbar: "La barre n'a pas pu démarrer",
            phone_off: "Éteindre la liaison avec le téléphone",
            copy_text: "Copier le texte reçu",
            received: "Reçu de",
            sent: "Envoyé",
        }
    } else {
        &Texts {
            remind: "New reminder…",
            done: "Done",
            later: "Again in 10 min",
            much_later: "Again in an hour",
            drop: "Remove",
            going: "Now",
            calendars: "Calendars",
            add: "Add a calendar…",
            refresh: "Refresh the calendars",
            confirm: "Confirm: go live now",
            not_started: "Could not start",
            not_saved: "Not saved",
            search_kept: "The search of Windows did not change.",
            start_kept: "The Start menu of Windows did not change.",
            refused: "OBS refused",
            drawer: "Web drawer",
            show_drawer: "Reopen the web page",
            bad_site: "It takes an https address",
            too_many: "Too many sites",
            phone: "Phone",
            taskbar: "Taskbar and Start menu of ORBIT",
            no_taskbar: "The bar could not start",
            phone_off: "Turn the phone link off",
            copy_text: "Copy the text received",
            received: "Received from",
            sent: "Sent",
        }
    }
}

/// There when the link with the phone is on.
pub const PHONE: &str = "phone-on.txt";
/// The file is there while the phone apps of Windows are kept closed.
const NO_PHONE_LINK: &str = "phone-link-off.txt";
const NO_START: &str = "taskbar.no-start";

/// Starts of the names of some settings.
const BAND_ITEM: &str = "band.item.";
const WALLPAPER_SCREEN: &str = "wallpaper.screen.";
const WIDGET: &str = "widget.";

type Worn = [Option<&'static Ambience>; 2];
type Tell = Arc<dyn Fn(News) + Send + Sync>;

pub struct Extras {
    french: bool,
    t: &'static Texts,
    tell: Tell,
    unfolded: Option<Part>,
    reminders: Option<Reminders>,
    agenda: Agenda,
    widgets: Option<Widgets>,
    /// The song the widgets show, to tell them only of changes.
    track: Option<Track>,
    /// The last one told to the widgets and the bar.
    still: Option<bool>,
    /// What they wear, and the one that brings the wallpaper.
    worn: Worn,
    band_settings: band::Settings,
    band: Option<Band>,
    obs_settings: obs::Settings,
    obs: Option<Obs>,
    folder: Option<PathBuf>,
    exports: Option<Exports>,
    wallpaper_settings: wallpaper::Settings,
    wallpaper: Option<Wallpaper>,
    style: Option<Style>,
    switcher: Option<Switcher>,
    drawer: Drawer,
    /// While on, the phones the user accepted can reach this PC on a private network.
    phone: Option<Phone>,
    /// While on, the phone apps of Windows are kept closed.
    phone_link: Option<PhoneLink>,
    /// `None` when the app is not installed: there would be nothing to replace.
    updates: Option<Updates>,
    taskbar: Option<Taskbar>,
    /// The last ones it got.
    badges: Vec<(String, u32)>,
    /// The last text a phone sent.
    text: Option<String>,
}

impl Extras {
    pub fn start(french: bool, tell: Tell) -> Extras {
        perf::clean();
        let changed = || {
            let tell = tell.clone();
            move || tell(News::Changed)
        };
        let reminders = Reminders::start(changed())
            .inspect_err(|e| crate::log(&format!("reminders: {e}")))
            .ok();
        let changed_everywhere = {
            let tell = tell.clone();
            move || tell(News::Changed)
        };
        let (announce, tell_changed) = (reminders.as_ref().map(Reminders::events), changed());
        let agenda = Agenda::start(move |events| {
            if let Some(announce) = &announce {
                announce(events);
            }
            tell_changed();
        });
        let mut extras = Extras {
            french,
            t: texts(french),
            unfolded: None,
            reminders,
            agenda,
            widgets: Widgets::any_saved().then(start_widgets).flatten(),
            track: None,
            still: None,
            band_settings: band::Settings::load(),
            band: None,
            obs_settings: obs::Settings::load(),
            obs: None,
            folder: export::folder(),
            exports: None,
            wallpaper_settings: wallpaper::Settings::load(),
            wallpaper: None,
            worn: [ambience::current(), ambience::scenery()],
            style: load_style(),
            switcher: None,
            drawer: Drawer::load(french, changed_everywhere),
            phone: None,
            phone_link: None,
            updates: None,
            taskbar: None,
            badges: vec![],
            text: None,
            tell,
        };
        extras.start_band();
        extras.start_obs();
        extras.start_exports();
        extras.start_wallpaper();
        if taskbar::Settings::load().on {
            extras.start_taskbar();
        } else {
            // In case an island that was killed left the one of Windows hidden.
            taskbar::guard::recover();
        }
        extras.switcher = extras.style.map(Switcher::start);
        if store::path(PHONE).is_some_and(|p| p.exists()) {
            extras.start_phone();
        }
        if store::path(NO_PHONE_LINK).is_some_and(|p| p.exists()) {
            extras.phone_link = Some(PhoneLink::close());
        }
        if install::installed() {
            let tell = extras.tell.clone();
            extras.updates = Updates::start(french, move || tell(News::Changed))
                .inspect_err(|e| crate::log(&format!("updates: {e}")))
                .ok();
        }
        extras
    }

    fn changed(&self) -> impl Fn() + Send + use<> {
        let tell = self.tell.clone();
        move || tell(News::Changed)
    }

    /// `false` when it is wanted and did not start.
    fn start_band(&mut self) -> bool {
        // The old one ends first: both would use the same Windows session.
        self.band = None;
        if self.band_settings.on {
            let settings = self.band_settings.clone();
            self.band = Band::start(settings, self.french, self.changed())
                .inspect_err(|e| crate::log(&format!("band: {e}")))
                .ok();
        }
        self.band.is_some() == self.band_settings.on
    }

    fn start_obs(&mut self) -> bool {
        self.obs = None;
        if self.obs_settings.on {
            self.obs = Obs::start(self.obs_settings.clone(), self.changed())
                .inspect_err(|e| crate::log(&format!("obs: {e}")))
                .ok();
        }
        self.obs.is_some() == self.obs_settings.on
    }

    fn start_exports(&mut self) -> bool {
        self.exports = None;
        if let Some(folder) = self.folder.clone() {
            let (tell, french) = (self.tell.clone(), self.french);
            let notify = move |done: Option<export::Progress>| {
                tell(done.map_or(News::Changed, |p| {
                    let size = export::size_text(p.size, french);
                    let done = export::texts(french).done;
                    News::Say(format!("{done} : {} ({size})", p.name))
                }))
            };
            // The folder may be on a drive that is not there.
            self.exports = Exports::start(folder, notify)
                .inspect_err(|e| crate::log(&format!("exports: {e}")))
                .ok();
        }
        self.exports.is_some() == self.folder.is_some()
    }

    /// `false` when it did not start.
    fn start_taskbar(&mut self) -> bool {
        self.badges.clear();
        // So that the bar hears about it too.
        self.track = None;
        self.still = None;
        self.taskbar = Taskbar::start()
            .inspect_err(|e| crate::log(&format!("taskbar: {e}")))
            .ok();
        self.taskbar.is_some()
    }

    /// How many notifications wait for each app. Also lets go of a bar turned off from its menu.
    pub fn set_badges(&mut self, badges: impl FnOnce() -> Vec<(String, u32)>) {
        let Some(bar) = self.taskbar.take_if(|b| b.is_on()) else {
            self.taskbar = None;
            return;
        };
        let badges = badges();
        if badges != self.badges {
            bar.set_badges(badges.clone());
            self.badges = badges;
        }
        self.taskbar = Some(bar);
    }

    fn start_phone(&mut self) {
        let tell = self.tell.clone();
        self.phone = Some(Phone::start(move |event| tell(News::Phone(event))));
    }

    pub fn phone_on(&self) -> bool {
        self.phone.is_some()
    }

    pub fn send_to_phone(&self, path: PathBuf) {
        if let Some(p) = &self.phone {
            p.send_file(path);
        }
    }

    pub fn phoned(&mut self, event: phone::Event) -> String {
        let t = self.t;
        match event {
            phone::Event::File { from, .. } => format!("{} {from}", t.received),
            phone::Event::Text { from, text } => {
                self.text = Some(text);
                format!("{} {from}", t.received)
            }
            phone::Event::Sent { name, .. } => format!("{} : {name}", t.sent),
        }
    }

    fn start_wallpaper(&mut self) -> bool {
        let own = &self.wallpaper_settings;
        let settings = ambience::scenery().map_or_else(|| own.clone(), |a| own.scenery(a));
        match &self.wallpaper {
            Some(w) if settings.on => w.set(settings),
            _ if settings.on => {
                self.wallpaper = Some(Wallpaper::start(settings, self.changed()));
            }
            _ => self.wallpaper = None,
        }
        true
    }

    pub fn fold(&mut self) {
        self.unfolded = None;
    }

    /// The calendars may have changed.
    pub fn agenda_changed(&self) {
        if let Some(w) = &self.widgets {
            w.agenda_changed();
        }
        if let Some(bar) = &self.taskbar {
            bar.agenda_changed();
        }
    }

    pub fn volume_changed(&self) {
        if let Some(w) = &self.widgets {
            w.volume_changed();
        }
    }

    pub fn set_track(&mut self, track: Option<&Track>) {
        // A move in the song counts, not the small gaps between two reports of the player.
        let same = |a: &Track, b: &Track| {
            (a.cover_id, a.playing, a.duration) == (b.cover_id, b.playing, b.duration)
                && (&a.title, &a.artist) == (&b.title, &b.artist)
                && (a.position() - b.position()).abs() < 2.0
        };
        let told = match (track, &self.track) {
            (Some(a), Some(b)) => same(a, b),
            (a, b) => a.is_none() && b.is_none(),
        };
        if !told {
            self.track = track.cloned();
            if let Some(w) = &self.widgets {
                w.set_track(track.cloned());
            }
            if let Some(bar) = &self.taskbar {
                bar.set_track(track.cloned());
            }
        }
    }

    /// No animation is wanted.
    pub fn set_still(&mut self, still: bool) {
        if self.still != Some(still) {
            self.still = Some(still);
            if let Some(w) = &self.widgets {
                w.set_still(still);
            }
            if let Some(bar) = &self.taskbar {
                bar.set_still(still);
            }
        }
    }

    /// Another ambience, or none any more.
    pub fn ambience_changed(&mut self) {
        let worn = [ambience::current(), ambience::scenery()];
        let before = std::mem::replace(&mut self.worn, worn);
        if before[0] != worn[0] {
            if let Some(w) = &self.widgets {
                w.ambience_changed();
            }
            if let Some(bar) = &self.taskbar {
                bar.ambience_changed();
            }
        }
        if before[1] != worn[1] {
            self.start_wallpaper();
        }
    }

    /// For the closed island: OBS on air or recording.
    pub fn status(&self) -> Option<String> {
        let state = self.obs.as_ref()?.state();
        let badge = state.badge()?;
        let output = if state.stream.active {
            state.stream
        } else {
            state.recording
        };
        let time = obs::clock(output.duration(Instant::now()));
        Some(format!("{badge} {time}"))
    }

    /// A clock of OBS runs.
    pub fn counts(&self) -> bool {
        let state = self.obs.as_ref().map(Obs::state);
        state.is_some_and(|s| s.badge().is_some())
    }

    /// The event going on, or the next one, on one line.
    pub fn next_event(&self) -> Option<String> {
        let row = self.agenda.glance()?.first()?;
        Some(format!("{} · {}", row.time, row.event.title))
    }

    pub fn day_items(&self) -> Vec<Item> {
        let t = self.t;
        let mut items = vec![];
        if let Some(day) = agenda::today(self.french) {
            let (nothing, going) = (day.nothing(self.french), t.going);
            let current = day.current.map(|r| {
                let dot = if r.event.all_day { " ·" } else { "" };
                (format!("{going}{dot} {} · {}", r.time, r.event.title), r)
            });
            let next = day.next;
            let next = next.map(|r| (format!("{} · {}", r.time, r.event.title), r));
            items.extend(current.into_iter().chain(next).map(|(text, r)| {
                let link = r.event.link;
                Item {
                    marked: link.is_some(),
                    icon: icons::CALENDAR,
                    ..line(
                        logic::one_line(&text),
                        link.map_or(Act::Nothing, |l| Act::Show(l.into())),
                    )
                }
            }));
            if items.is_empty() {
                items.push(Item {
                    icon: icons::CALENDAR,
                    ..note(nothing)
                });
            }
        }
        items.push(line(t.remind, Act::Extra(Do::NewReminder)));
        let reminders = self.reminders.as_ref().map(Reminders::list);
        items.extend(reminders.into_iter().flatten().map(|r| {
            let text = logic::one_line(&format!("{} · {}", r.when, r.text));
            switch(&text, r.ringing, Act::Extra(Do::Done(r.id)))
        }));
        let sources = self.agenda.sources();
        if !sources.is_empty() {
            items.push(line(t.calendars, Act::Extra(Do::Unfold(Part::Sources))));
            if self.unfolded == Some(Part::Sources) {
                items.extend(sources.into_iter().map(|s| {
                    let mut text = format!("    {}", s.name);
                    if s.status != agenda::Status::Ready {
                        text = format!("{text} : {}", s.status.text(self.french));
                    }
                    // Its menu removes it.
                    line(keep_indent(&text), Act::Extra(Do::DropSource(s.id)))
                }));
            }
        }
        items.push(line(t.add, Act::Extra(Do::AddSource)));
        items
    }

    /// `None` while the web drawer is off.
    pub fn sites(&self) -> Option<Vec<Site>> {
        self.drawer.is_on().then(|| self.drawer.sites())
    }

    /// The phones the user accepted, `None` while the link is off.
    pub fn devices(&self) -> Option<Vec<String>> {
        self.phone.as_ref().map(Phone::devices)
    }

    /// The button that unfolds the widgets among `tool_items`.
    pub fn widgets_button(&self) -> Item {
        let open = self.unfolded == Some(Part::Widgets);
        switch("Widgets", open, Act::Extra(Do::Unfold(Part::Widgets)))
    }

    pub fn tool_items(&self) -> Vec<Item> {
        let t = self.t;
        let act = Act::Extra;
        let mut items = vec![];
        if self.unfolded == Some(Part::Widgets) {
            items.extend(widgets::KINDS.iter().map(|k| {
                let name = format!("    {}", k.name(self.french));
                line(name, act(Do::Widget(k.kind)))
            }));
        }
        if self.drawer.is_on() && self.drawer.state() == State::Hidden {
            items.push(line(t.show_drawer, act(Do::ShowDrawer)));
        }
        if let Some(text) = &self.text {
            items.push(line(t.copy_text, Act::CopyText(text.clone())));
        }
        if self.band.as_ref().map(Band::access) == Some(Access::Denied) {
            items.push(line(band::texts(self.french).allow, act(Do::AllowFrames)));
        }
        if let Some(obs) = &self.obs {
            items.push(note("OBS Studio"));
            self.obs_items(&obs.state(), &mut items);
        }
        let running = self.exports.as_ref().map(Exports::running);
        items.extend(running.into_iter().flatten().map(|p| {
            let size = export::size_text(p.size, self.french);
            let speed = band::speed(p.speed, self.french);
            note(keep_indent(&format!("    {} : {size}, {speed}", p.name)))
        }));
        items
    }

    fn obs_items(&self, state: &obs::State, items: &mut Vec<Item>) {
        use obs::Action::*;
        let act = |d| Act::Extra(d);
        let text = format!("    {}", state.link.text(self.french));
        match state.link {
            Link::Connecting => return items.push(note(text)),
            Link::NoPassword | Link::WrongPassword => {
                return items.push(line(text, act(Do::ObsPassword)));
            }
            Link::Refused => return items.push(line(text, act(Do::ObsRetry))),
            Link::Connected => items.push(note(keep_indent(&format!("    {}", state.scene)))),
        }
        let word = |a: obs::Action| format!("    {}", a.text(self.french));
        if let Some(refused) = state.refused {
            let what = refused.text(self.french);
            items.push(note(format!("    {} : {what}", self.t.refused)));
        }
        items.push(match state.recording.active {
            true => switch(&word(StopRecording), true, act(Do::Send(StopRecording))),
            false => line(word(StartRecording), act(Do::Send(StartRecording))),
        });
        if state.stream.active {
            items.push(switch(
                &word(StopStreaming),
                true,
                act(Do::Send(StopStreaming)),
            ));
            return;
        }
        items.push(line(word(StartStreaming), act(Do::Unfold(Part::Live))));
        // Going live by mistake cannot be undone.
        if self.unfolded == Some(Part::Live) {
            let text = format!("        {}", self.t.confirm);
            items.push(line(text, act(Do::Send(StartStreaming))));
        }
    }

    pub fn menu(&self, act: &Do) -> Vec<(String, Act)> {
        let t = self.t;
        let own = |text: &str, act| (text.to_string(), Act::Extra(act));
        match act {
            Do::Done(id) => vec![
                own(t.done, Do::Done(*id)),
                own(t.later, Do::Snooze(*id, 10)),
                own(t.much_later, Do::Snooze(*id, 60)),
                own(t.drop, Do::Drop(*id)),
            ],
            Do::DropSource(id) => vec![
                own(t.refresh, Do::Refresh),
                own(t.drop, Do::DropSource(*id)),
            ],
            Do::OpenPhone => vec![own(t.phone_off, Do::Phone(false))],
            Do::Site(i) => vec![own(t.drop, Do::DropSite(*i))],
            _ => vec![],
        }
    }

    pub fn sections(&self) -> Vec<Section> {
        let status = self.wallpaper.as_ref().map(Wallpaper::status);
        let problem = status.iter().flatten().find_map(|s| s.problem);
        let bar = self.taskbar.as_ref().is_some_and(Taskbar::is_on);
        let mut all = describe(
            self.french,
            &Shown {
                band: self.band_settings.clone(),
                denied: self.band.as_ref().map(Band::access) == Some(Access::Denied),
                obs: self.obs_settings.on,
                folder: self.folder.clone(),
                wallpaper: self.wallpaper_settings.clone(),
                problem: problem.map(|p| p.text(self.french)),
                style: self.style,
                taskbar: taskbar::Settings {
                    on: bar,
                    ..taskbar::Settings::load()
                },
                drawer: self.drawer.is_on(),
                phone: self.phone.is_some(),
                explorer: Explorer::load(),
                no_search: windows_search::is_off(),
                has_start: windows_start::START.blocked().is_some(),
                no_phone_link: self.phone_link.is_some(),
            },
        );
        all.extend(self.updates.as_ref().map(Updates::section));
        all
    }

    /// The bar reads its settings when it starts: it ends first, as it saves them too.
    fn set_taskbar(&mut self, id: &str, yes: bool, text: &str) -> Option<String> {
        self.taskbar.take()?;
        let mut s = taskbar::Settings::load();
        match id {
            "taskbar.edge" => {
                let found = Edge::ALL.iter().find(|e| e.1 == text);
                s.edge = found.map_or(s.edge, |e| e.0);
            }
            "taskbar.style" => {
                let found = taskbar::Style::ALL.iter().find(|e| e.1 == text);
                s.style = found.map_or(s.style, |e| e.0);
            }
            "taskbar.minimal" => s.minimal = yes,
            "taskbar.hide" => s.hide = yes,
            "taskbar.grow" => s.still = !yes,
            "taskbar.progress" => s.progress = yes,
            "taskbar.shrink" => s.shrink = yes,
            NO_START => s.no_start = yes,
            _ => s.win_key = yes,
        }
        s.save();
        (!self.start_taskbar()).then(|| self.t.no_taskbar.into())
    }

    /// See `Hub::change`.
    pub fn change(&mut self, change: &Change) -> Option<Option<String>> {
        let yes = change.value == Json::Bool(true);
        let text = match &change.value {
            Json::String(s) => s.as_str(),
            _ => "",
        };
        let factor = match change.value {
            Json::Number(n) => (n / 100.0).clamp(0.0, 2.0) as f32,
            _ => 1.0,
        };
        let whole = |s: &wallpaper::Settings| s.screens.iter().any(|s| s.fit == Fit::Whole);
        if let (update::ON | update::GO, Some(updates)) = (&*change.id, &self.updates) {
            if change.id == update::ON {
                updates.set(yes);
            } else {
                updates.go();
            }
            return Some(None);
        }
        // These change to the other state: not when they already are in the one asked for.
        let flip = |now: bool, act| (now != yes).then_some(act);
        let act = match &*change.id {
            "band.on" => flip(self.band_settings.on, Do::Band),
            "band.games" => flip(self.band_settings.games_only, Do::BandGames),
            "band.corner" => {
                let corner = Corner::ALL.iter().find(|c| c.1 == text);
                corner.map(|c| Do::BandCorner(c.0))
            }
            "band.allow" => Some(Do::AllowFrames),
            "obs.on" => flip(self.obs_settings.on, Do::Obs),
            "obs.password" => Some(Do::ObsPassword),
            "export.choose" => Some(Do::Export),
            "export.stop" => Some(Do::ExportFolder(None)),
            "wallpaper.on" => flip(self.wallpaper_settings.on, Do::Wallpaper),
            "wallpaper.pick" => Some(Do::WallpaperPick(None)),
            "wallpaper.scene" => Some(Do::WallpaperScene(Scene::from_word(text))),
            "wallpaper.colour" if !text.is_empty() && parse_rgb(text).is_none() => {
                let french = self.french;
                return Some(Some(Problem::BadColor.text(french).into()));
            }
            "wallpaper.colour" => Some(Do::Colour(text.into())),
            "wallpaper.whole" => flip(whole(&self.wallpaper_settings), Do::WallpaperFit),
            "wallpaper.battery" => {
                let now = self.wallpaper_settings.plays_on_battery;
                flip(now, Do::WallpaperBattery)
            }
            // A slider in motion would write the file many times a second.
            "wallpaper.brightness" | "wallpaper.saturation" | "wallpaper.speed" if change.live => {
                None
            }
            "wallpaper.speed" => Some(Do::Speed(factor)),
            "wallpaper.brightness" => Some(Do::Brightness(factor)),
            "wallpaper.saturation" => Some(Do::Saturation(factor)),
            "switcher.style" => {
                let style = Style::ALL.into_iter().find(|s| s.word() == text);
                Some(Do::Switcher(style))
            }
            "taskbar.on" => flip(
                self.taskbar.as_ref().is_some_and(Taskbar::is_on),
                Do::Taskbar(yes),
            ),
            "taskbar.edge" | "taskbar.style" | "taskbar.minimal" | "taskbar.hide"
            | "taskbar.grow" | "taskbar.key" | "taskbar.progress" | "taskbar.shrink" => {
                return Some(self.set_taskbar(&change.id, yes, text));
            }
            "explorer.app" => match text {
                "" => Some(Do::Explorer(Explorer::Windows)),
                "arke" => Some(Do::Explorer(Explorer::Arke)),
                "pick" => Some(Do::ExplorerPick),
                _ => None,
            },
            "search.off" => flip(
                windows_search::is_off().unwrap_or(yes),
                Do::WindowsSearch(yes),
            ),
            NO_START => flip(taskbar::Settings::load().no_start, Do::WindowsStart(yes)),
            "phonelink.off" => flip(self.phone_link.is_some(), Do::PhoneLink),
            "drawer.on" => flip(self.drawer.is_on(), Do::Drawer(yes)),
            "phone.on" => flip(self.phone.is_some(), Do::Phone(yes)),
            id => {
                if let Some(name) = id.strip_prefix(BAND_ITEM) {
                    let (item, _) = band::Item::ALL.into_iter().find(|i| i.1 == name)?;
                    flip(self.band_settings.items.contains(&item), Do::BandItem(item))
                } else if let Some(name) = id.strip_prefix(WIDGET) {
                    let info = widgets::KINDS.iter().find(|k| k.id == name)?;
                    Some(Do::Widget(info.kind))
                } else {
                    let screen = id.strip_prefix(WALLPAPER_SCREEN)?;
                    Some(Do::WallpaperPick(Some(screen.into())))
                }
            }
        };
        Some(act.and_then(|act| self.act(act)))
    }

    /// Returns what to tell the user.
    pub fn act(&mut self, act: Do) -> Option<String> {
        let t = self.t;
        let (tell, french) = (self.tell.clone(), self.french);
        let mut band_changed = false;
        let mut wallpaper_changed = false;
        let wall = &mut self.wallpaper_settings;
        match act {
            Do::Unfold(p) => self.unfolded = (self.unfolded != Some(p)).then_some(p),
            Do::NewReminder => self.reminders.as_ref()?.prompt(),
            Do::Done(id) => self.reminders.as_ref()?.done(id),
            Do::Snooze(id, minutes) => self.reminders.as_ref()?.snooze(id, minutes),
            Do::Drop(id) => self.reminders.as_ref()?.remove(id),
            Do::AddSource => self.agenda.prompt(),
            Do::DropSource(id) => self.agenda.remove(id),
            Do::Refresh => self.agenda.refresh(),
            Do::Widget(kind) => {
                if self.widgets.is_none() {
                    self.widgets = start_widgets();
                    self.track = None;
                    self.still = None;
                }
                match &self.widgets {
                    Some(w) => w.add(kind),
                    None => return Some(t.not_started.into()),
                }
            }
            Do::Band => {
                self.band_settings.on ^= true;
                band_changed = true;
            }
            Do::BandGames => {
                self.band_settings.games_only ^= true;
                band_changed = true;
            }
            Do::BandItem(item) => {
                let items = &mut self.band_settings.items;
                match items.iter().position(|i| *i == item) {
                    Some(i) => drop(items.remove(i)),
                    None => items.push(item),
                }
                band_changed = true;
            }
            Do::BandCorner(corner) => {
                self.band_settings.corner = corner;
                band_changed = true;
            }
            Do::AllowFrames => drop(std::thread::spawn(move || {
                let b = band::texts(french);
                if ask(b.allow_why, MB_OKCANCEL | MB_ICONINFORMATION) != IDOK {
                    return;
                }
                let done = perf::allow_frames().unwrap_or_else(|e| {
                    crate::log(&format!("frames not allowed: {e}"));
                    false
                });
                ask(if done { b.allowed } else { b.not_allowed }, MB_OK);
            })),
            Do::Obs => {
                self.obs_settings.on ^= true;
                let saved = self.obs_settings.save();
                return self.outcome(saved, Self::start_obs);
            }
            Do::ObsPassword => drop(std::thread::spawn(move || {
                let saved = match obs::ask_password(None, french) {
                    Ok(Some(password)) => obs::save_password(Some(&password)),
                    Ok(None) => return,
                    Err(e) => Err(e),
                };
                tell(match saved {
                    Ok(()) => News::Extra(Do::ObsRetry),
                    Err(e) => {
                        crate::log(&format!("obs password: {e}"));
                        News::Say(t.not_saved.into())
                    }
                });
            })),
            Do::ObsRetry => self.obs.as_ref()?.retry(),
            Do::Send(action) => {
                self.unfolded = None;
                self.obs.as_ref()?.send(action);
            }
            Do::Export => launcher::pick(Pick::Folder, french, move |path| {
                if let Some(path) = path {
                    tell(News::Extra(Do::ExportFolder(Some(path))));
                }
            }),
            Do::ExportFolder(folder) => {
                let saved = export::set_folder(folder.as_deref());
                self.folder = folder;
                return self.outcome(saved, Self::start_exports);
            }
            Do::Wallpaper if wall.screens.is_empty() => {
                return self.act(Do::WallpaperPick(None));
            }
            Do::Wallpaper => {
                wall.on ^= true;
                wallpaper_changed = true;
            }
            Do::WallpaperPick(screen) => launcher::pick(Pick::Video, french, move |path| {
                if let Some(path) = path.filter(|p| wallpaper::is_video(p)) {
                    tell(News::Extra(Do::WallpaperVideo(screen, path)));
                }
            }),
            Do::ExplorerPick => launcher::pick(Pick::App, french, move |path| {
                // Without a program, the window goes back to the choice there was.
                let chosen = path.and_then(Explorer::other);
                tell(News::Extra(Do::Explorer(
                    chosen.unwrap_or_else(Explorer::load),
                )));
            }),
            Do::Explorer(chosen) => return self.kept(chosen.save()),
            Do::WindowsSearch(off) => drop(std::thread::spawn(move || {
                let done = windows_search::set(off);
                tell(News::Extra(Do::WindowsSearchDone(done)));
            })),
            // The window of settings reads it again.
            Do::WindowsSearchDone(done) => return (!done).then(|| t.search_kept.into()),
            Do::WindowsStart(true) => drop(std::thread::spawn(move || {
                tell(News::Extra(Do::WindowsStartDone(windows_start::allow())));
            })),
            // The guard of the bar turns it off, or brings it back: both start again.
            Do::WindowsStart(false) => return self.set_taskbar(NO_START, false, ""),
            Do::WindowsStartDone(true) => return self.set_taskbar(NO_START, true, ""),
            Do::WindowsStartDone(false) => return Some(t.start_kept.into()),
            Do::PhoneLink => {
                let path = store::path(NO_PHONE_LINK).ok_or(std::io::ErrorKind::NotFound.into());
                let saved = if self.phone_link.take().is_some() {
                    path.and_then(std::fs::remove_file)
                } else {
                    self.phone_link = Some(PhoneLink::close());
                    path.and_then(|p| store::replace_file(&p, b""))
                };
                return self.kept(saved);
            }
            Do::WallpaperVideo(screen, video) => {
                wall.edit(screen.as_deref(), |s| {
                    (s.scene, s.video) = (None, video.clone());
                });
                wallpaper_changed = true;
            }
            Do::WallpaperScene(None)
                if wall.screens.iter().all(|s| s.video.as_os_str().is_empty()) =>
            {
                return self.act(Do::WallpaperPick(None));
            }
            Do::WallpaperScene(None) => {
                // A screen that never had a video takes the one of another.
                let known = |s: &&wallpaper::Screen| !s.video.as_os_str().is_empty();
                let video = wall.screens.iter().find(known).map(|s| s.video.clone());
                wall.edit(None, |s| {
                    s.scene = None;
                    if let Some(v) = video.as_ref().filter(|_| s.video.as_os_str().is_empty()) {
                        s.video = v.clone();
                    }
                });
                wallpaper_changed = true;
            }
            Do::WallpaperScene(scene) => {
                wall.edit(None, |s| s.scene = scene);
                wallpaper_changed = true;
            }
            Do::WallpaperFit => {
                let whole = wall.screens.iter().any(|s| s.fit == Fit::Whole);
                let fit = if whole { Fit::Fill } else { Fit::Whole };
                wall.screens.iter_mut().for_each(|s| s.fit = fit);
                wallpaper_changed = true;
            }
            Do::WallpaperBattery => {
                wall.plays_on_battery ^= true;
                wallpaper_changed = true;
            }
            // shortcut: the same for all screens, one group of rows a screen if users ask
            Do::Brightness(v) => {
                wall.screens.iter_mut().for_each(|s| s.brightness = v);
                wallpaper_changed = true;
            }
            Do::Saturation(v) => {
                wall.screens.iter_mut().for_each(|s| s.saturation = v);
                wallpaper_changed = true;
            }
            Do::Speed(v) => {
                wall.screens.iter_mut().for_each(|s| s.speed = v);
                wallpaper_changed = true;
            }
            Do::Colour(c) => {
                wall.screens.iter_mut().for_each(|s| s.colour = c.clone());
                wallpaper_changed = true;
            }
            Do::Taskbar(on) => {
                self.taskbar = None;
                if on && !self.start_taskbar() {
                    return Some(self.t.no_taskbar.into());
                }
                if !on {
                    taskbar::Settings::turn_off();
                }
            }
            Do::Drawer(on) => {
                return self.kept(self.drawer.set_on(on));
            }
            Do::ShowDrawer => self.drawer.show(),
            Do::NewSite => prompt::open(prompt::Kind::Site, french, move |form| {
                let site = Site::new(&form.text, None).ok_or(t.bad_site)?;
                tell(News::Extra(Do::AddSite(site)));
                Ok(())
            }),
            Do::AddSite(site) => match self.drawer.add(site) {
                Ok(false) => return Some(t.too_many.into()),
                added => return self.kept(added.map(drop)),
            },
            Do::Site(i) => {
                // Near the click. The drawer keeps itself inside the screen.
                let mut p = POINT::default();
                let _ = unsafe { GetCursorPos(&mut p) };
                self.drawer.open(i, p.x, p.y);
            }
            Do::DropSite(i) => return self.kept(self.drawer.remove(i)),
            Do::Phone(on) => {
                let path = store::path(PHONE)?;
                self.phone = None;
                if !on {
                    self.text = None;
                    return self.kept(std::fs::remove_file(path));
                }
                self.start_phone();
                self.phone.as_ref()?.open();
                return self.kept(store::replace_file(&path, b""));
            }
            Do::OpenPhone => self.phone.as_ref()?.open(),
            Do::Switcher(style) => {
                self.style = style;
                match (&self.switcher, style) {
                    (Some(s), Some(style)) => s.set(style),
                    _ => self.switcher = style.map(Switcher::start),
                }
                return self.kept(save_style(style));
            }
        }
        if wallpaper_changed {
            let saved = self.wallpaper_settings.save();
            return self.outcome(saved, Self::start_wallpaper);
        }
        if band_changed {
            let saved = self.band_settings.save();
            return self.outcome(saved, Self::start_band);
        }
        None
    }

    /// Starts again what a setting changed, and says what went wrong.
    fn outcome(
        &mut self,
        saved: std::io::Result<()>,
        start: impl Fn(&mut Self) -> bool,
    ) -> Option<String> {
        if !start(self) {
            return Some(self.t.not_started.into());
        }
        self.kept(saved)
    }

    fn kept(&self, saved: std::io::Result<()>) -> Option<String> {
        let e = saved.err()?;
        crate::log(&format!("setting not saved: {e}"));
        Some(self.t.not_saved.into())
    }
}

/// What the settings window has to know of the modules.
#[derive(Default)]
pub struct Shown {
    band: band::Settings,
    /// Windows does not let the band count frames.
    denied: bool,
    obs: bool,
    folder: Option<PathBuf>,
    wallpaper: wallpaper::Settings,
    problem: Option<&'static str>,
    style: Option<Style>,
    taskbar: taskbar::Settings,
    drawer: bool,
    phone: bool,
    explorer: Explorer,
    /// `None` when this Windows has nothing to turn off.
    no_search: Option<bool>,
    /// This Windows has a Start menu that can be turned off.
    has_start: bool,
    no_phone_link: bool,
}

/// What a widget is for.
fn widget_help(kind: &widgets::Info, french: bool) -> &'static str {
    let (fr, en) = match kind.id {
        "clock" => ("L'heure en grand.", "The time, in large."),
        "dial" => ("L'heure sur un cadran.", "The time on a dial."),
        "progress" => (
            "Ce qui est passé de la journée et de l'année.",
            "How much of the day and of the year is gone.",
        ),
        "calculator" => (
            "Pour un calcul sans ouvrir d'app.",
            "For a sum without opening an app.",
        ),
        "tasks" => (
            "Ta liste de choses à faire, à cocher.",
            "Your list of things to do, to tick.",
        ),
        "cover" => (
            "L'image de la chanson en cours.",
            "The picture of the song that plays.",
        ),
        "batteries" => (
            "Celle du PC et de tes appareils Bluetooth.",
            "Those of the PC and of your Bluetooth devices.",
        ),
        "pc" => (
            "Processeur et mémoire en direct.",
            "Processor and memory, live.",
        ),
        "disk" => (
            "La place qui reste sur chaque disque.",
            "The room left on each disk.",
        ),
        "screen-time" => (
            "Les apps où tu passes le plus de temps.",
            "The apps you spend the most time in.",
        ),
        "game-time" => (
            "Le temps passé dans tes jeux.",
            "The time spent in your games.",
        ),
        "world" => (
            "L'heure dans les villes que tu écris dessus.",
            "The time in the cities you write on it.",
        ),
        "timer" => (
            "Écris une durée, il te prévient à la fin.",
            "Write a duration, it tells you when it ends.",
        ),
        "countdown" => (
            "Les jours qui restent avant une date à toi.",
            "The days left before a date of yours.",
        ),
        "note" => (
            "Un petit papier où écrire ce que tu veux.",
            "A small paper to write what you want on.",
        ),
        "text" => (
            "Des mots posés sur ton bureau.",
            "Words laid on your desktop.",
        ),
        "photos" => (
            "Les photos d'un dossier, l'une après l'autre.",
            "The photos of a folder, one after the other.",
        ),
        "weather" => (
            "Le temps qu'il fait dans ta ville.",
            "The weather in your city.",
        ),
        "air" => (
            "Si l'air de ta ville est bon aujourd'hui.",
            "Whether the air of your city is good today.",
        ),
        "sky" => (
            "Lever et coucher du soleil, et la lune du soir.",
            "Sunrise, sunset, and the moon tonight.",
        ),
        "currency" => (
            "Convertit un montant d'une monnaie à l'autre.",
            "Turns an amount of one currency into another.",
        ),
        "ping" => (
            "Le temps de réponse d'une adresse.",
            "How fast an address answers.",
        ),
        "site" => (
            "Te dit si un site répond.",
            "Tells you whether a website answers.",
        ),
        "github" => (
            "Ce qu'un compte public a fait en 30 jours, jour par jour.",
            "What a public account did in 30 days, day by day.",
        ),
        "followers" => (
            "Combien de gens suivent un compte GitHub, Bluesky ou Mastodon.",
            "How many people follow a GitHub, Bluesky or Mastodon account.",
        ),
        "stocks" => (
            "Le prix d'actions à la fin de la dernière séance. Il faut une clé gratuite d'alphavantage.co, gardée chiffrée sur ce PC.",
            "The price of stocks at the end of the last trading day. It needs a free key from alphavantage.co, kept encrypted on this PC.",
        ),
        "gif" => (
            "Une image de ton PC qui bouge.",
            "A moving picture from your PC.",
        ),
        "month" => (
            "Les jours du mois, avec celui d'aujourd'hui.",
            "The days of the month, with today.",
        ),
        "network" => (
            "Ce que le PC reçoit et envoie, et la force du Wi-Fi. Un clic propose un test de débit.",
            "What the PC receives and sends, and the strength of the Wi-Fi. A click offers a speed test.",
        ),
        "volume" => (
            "Le son du PC : tourne le bouton ou la molette, un clic le coupe.",
            "The sound of the PC: turn the knob or the wheel, a click mutes it.",
        ),
        "spectrum" => (
            "Le son qui bouge pendant que la musique joue.",
            "The sound, moving while music plays.",
        ),
        "bin" => (
            "Ce qu'elle contient. Un clic la vide, après confirmation.",
            "What it holds. A click empties it, after a confirmation.",
        ),
        "performance" => (
            "Rend de la mémoire et efface tes vieux fichiers temporaires, seulement quand tu cliques.",
            "Gives memory back and erases your old temporary files, only when you click.",
        ),
        "temperatures" => (
            "La chaleur du processeur, de la carte graphique et des disques, quand Windows la donne.",
            "How hot the processor, the graphics card and the disks are, when Windows tells it.",
        ),
        "processor" => (
            "Chaque cœur du processeur est une lumière.",
            "Each core of the processor is a light.",
        ),
        "graphics" => (
            "Le travail de la carte graphique, sa chaleur et ses ventilateurs.",
            "The load of the graphics card, its heat and its fans.",
        ),
        "memory" => (
            "La mémoire utilisée et celle qui reste.",
            "The memory in use and what is left.",
        ),
        "crypto" => (
            "Le prix de trois cryptomonnaies au plus, relu toutes les 30 minutes.",
            "The price of up to three cryptocurrencies, read again every 30 minutes.",
        ),
        "weather-day" => (
            "Fais glisser la ligne pour voir la météo des 24 prochaines heures.",
            "Drag along the line to see the weather of the next 24 hours.",
        ),
        "moon" => (
            "La lune de ce soir, et les prochaines pleine et nouvelle lunes.",
            "The moon tonight, and the next full and new moons.",
        ),
        "sun-path" => (
            "Le chemin du soleil dans ta ville, et la durée du jour.",
            "The path of the sun over your city, and how long the day is.",
        ),
        "wind" => (
            "Une éolienne qui tourne aussi vite que le vent souffle.",
            "A turbine that turns as fast as the wind blows.",
        ),
        "flip" => (
            "L'heure en chiffres qui basculent à chaque minute.",
            "The time in digits that fall over every minute.",
        ),
        "stopwatch" => (
            "Un clic le lance ou l'arrête, le clic droit le remet à zéro.",
            "A click starts or stops it, a right click offers to reset it.",
        ),
        "cube" => (
            "Jusqu'à six photos d'un dossier sur un cube qui tourne.",
            "Up to six photos of a folder on a cube that turns.",
        ),
        _ => ("", ""),
    };
    if french { fr } else { en }
}

/// The options of the modules, by page.
pub fn describe(f: bool, shown: &Shown) -> Vec<Section> {
    let t = texts(f);
    let say = |fr: &'static str, en: &'static str| if f { fr } else { en };
    let on = |id: &str, label: &str, on| Row::new(id, label, Kind::Switch(on));
    let button = |id: &str, label: &str, text: &str| {
        let label_of_button = text.into();
        let kind = Kind::Button {
            label: label_of_button,
            confirm: false,
        };
        Row::new(id, label, kind)
    };
    let choice = |id: &str, label: &str, now: &str, options: Vec<(&str, &str)>| {
        let options = options.iter().map(|o| (o.0.into(), o.1.into())).collect();
        let now = now.into();
        Row::new(id, label, Kind::Choice { now, options })
    };

    let bar = &shown.taskbar;
    let edge = Edge::ALL.iter().find(|e| e.0 == bar.edge);
    let style = taskbar::Style::ALL.iter().find(|e| e.0 == bar.style);
    let mut taskbar = vec![
        on("taskbar.on", t.taskbar, bar.on).help(say(
            "Une barre dans le style de l'îlot remplace celle de Windows : menu Démarrer, tes apps, les réglages rapides et l'heure. Celle de Windows revient dès que tu éteins ceci. Encore à l'essai.",
            "A bar in the style of the island takes the place of the one of Windows: Start menu, your apps, quick settings and the time. The one of Windows is back as soon as you turn this off. Still on trial.",
        )),
        choice(
            "taskbar.style",
            say("Style", "Style"),
            style.map_or("", |e| e.1),
            vec![
                ("notch", say("Encoche", "Notch")),
                ("island", say("Îlot", "Island")),
            ],
        )
        .help(say(
            "L'encoche est accrochée au bord. L'îlot flotte juste au-dessus.",
            "The notch hangs on the edge. The island floats a little away from it.",
        ))
        .when(bar.on),
        choice(
            "taskbar.edge",
            say("Position", "Position"),
            edge.map_or("", |e| e.1),
            vec![
                ("bottom", say("Bas", "Bottom")),
                ("left", say("Gauche", "Left")),
                ("right", say("Droite", "Right")),
            ],
        )
        .help(say(
            "Le bord de l'écran où elle se pose.",
            "The edge of the screen it sits on.",
        ))
        .when(bar.on),
        on("taskbar.minimal", say("Barre minimale", "Minimal bar"), bar.minimal)
            .help(say(
                "Seulement tes apps et l'heure.",
                "Only your apps and the time.",
            ))
            .when(bar.on),
        on(
            "taskbar.hide",
            say("Masquer automatiquement", "Hide automatically"),
            bar.hide,
        )
        .help(say(
            "Elle quitte l'écran et laisse toute la place à tes fenêtres. Elle revient quand la souris touche le bord de l'écran, là où la barre se trouve.",
            "It leaves the screen, with all the room for your windows. It comes back when the pointer touches the edge where it is.",
        ))
        .when(bar.on),
        on(
            "taskbar.grow",
            say("Effet liquide", "Liquid effect"),
            !bar.still,
        )
        .help(say(
            "Les icônes grandissent sous la souris, et la barre ondule avec elles.",
            "Icons grow under the pointer, and the bar ripples with them.",
        ))
        .when(bar.on),
        on(
            "taskbar.key",
            say("Touche Windows", "Windows key"),
            bar.win_key,
        )
        .help(say(
            "Elle ouvre le menu Démarrer d'ORBIT au lieu de celui de Windows. Tes raccourcis avec cette touche ne changent pas.",
            "It opens the Start menu of ORBIT instead of the one of Windows. Your shortcuts with this key do not change.",
        ))
        .when(bar.on),
        on(
            "taskbar.progress",
            say("Travaux en cours", "Work in progress"),
            bar.progress,
        )
        .help(say(
            "Une ligne sous l'icône d'une app qui copie, extrait ou télécharge. Elle se remplit quand l'app donne un pourcentage dans le titre de sa fenêtre. Trois tirets : quelque chose est en cours, sans savoir où il en est. Seuls les téléchargements du dossier Téléchargements sont vus.",
            "A line under the icon of an app that copies, extracts or downloads. It fills up when the app gives a percentage in the title of its window. Three dashes: something goes on, and nobody says how far it is. Only downloads to the Downloads folder are seen.",
        ))
        .when(bar.on),
        on(
            "taskbar.shrink",
            say("Réduire vers l'icône", "Minimize to the icon"),
            bar.shrink,
        )
        .help(say(
            "Une fenêtre réduite part vers son icône dans la barre, et en revient. Rien ne bouge si Windows a ses animations éteintes.",
            "A minimized window goes to its icon in the bar, and comes back from it. Nothing moves when Windows has its animations off.",
        ))
        .when(bar.on && !bar.still),
    ];
    if shown.has_start {
        let after = |r: &Row| r.id == "taskbar.key";
        let place = taskbar
            .iter()
            .position(after)
            .map_or(taskbar.len(), |i| i + 1);
        taskbar.insert(
            place,
            on(
                NO_START,
                say(
                    "Couper le menu Démarrer de Windows",
                    "Turn off the Start menu of Windows",
                ),
                bar.no_start,
            )
            .help(say(
                "Libère environ 40 Mo de mémoire : celui d'ORBIT le remplace. Windows demande l'accord d'un administrateur la première fois. Si ORBIT s'arrête ou plante, le menu de Windows revient tout seul.",
                "Frees about 40 MB of memory: the one of ORBIT takes its place. Windows asks for an administrator the first time. If ORBIT stops or crashes, the menu of Windows comes back by itself.",
            ))
            .when(bar.on && bar.win_key),
        );
    }

    let mut explorers = vec![("", "Windows")];
    if shown.explorer == Explorer::Arke || explorer::arke().is_some() {
        explorers.push(("arke", "Arke"));
    }
    let own = match &shown.explorer {
        Explorer::Other(p) => p.file_stem().map(|n| n.to_string_lossy()),
        _ => None,
    };
    if let Some(name) = &own {
        explorers.push(("own", name));
    }
    explorers.push(("pick", say("Autre…", "Other…")));
    let now = match shown.explorer {
        Explorer::Windows => "",
        Explorer::Arke => "arke",
        Explorer::Other(_) => "own",
    };
    let mut files = vec![
        choice(
            "explorer.app",
            say("Explorateur de fichiers", "File explorer"),
            now,
            explorers,
        )
        .help(say(
            "Avec Arke, le menu Démarrer cherche les fichiers sans la recherche de Windows, et démarre Arke s'il est fermé. Un autre explorateur ouvre seulement l'emplacement d'un fichier : la recherche reste celle de Windows.",
            "With Arke, the Start menu finds files without the search of Windows, and starts Arke when it is closed. Another explorer only opens the location of a file: the search stays the one of Windows.",
        )),
    ];
    if let Some(off) = shown.no_search {
        files.push(on("search.off", say("Couper la recherche de Windows", "Turn off the search of Windows"), off).help(say(
            "Libère environ 130 Mo de mémoire : le menu Démarrer d'ORBIT cherche à sa place. La recherche de Windows et Win+S ne s'ouvrent plus. Windows demande l'accord d'un administrateur la première fois. Avec la barre d'ORBIT, si ORBIT s'arrête ou plante, elle revient toute seule. ORBIT la coupe de nouveau à son démarrage.",
            "Frees about 130 MB of memory: the Start menu of ORBIT searches in its place. The search of Windows and Win+S no longer open. Windows asks for an administrator the first time. With the taskbar of ORBIT, it comes back by itself if ORBIT stops or crashes. ORBIT turns it off again when it starts.",
        )));
    }

    files.push(on("phonelink.off", say("Garder Mobile connecté fermé", "Keep Phone Link closed"), shown.no_phone_link).help(say(
        "Libère environ 40 Mo de mémoire : ORBIT ferme Mobile connecté et ses programmes, même si tu les ouvres toi-même. Le PC n'est plus relié à ton téléphone. Rien n'est désinstallé : ils marchent de nouveau dès que tu éteins ce réglage ou qu'ORBIT s'arrête.",
        "Frees about 40 MB of memory: ORBIT closes Phone Link and its programs, even when you open them yourself. The PC is no longer linked to your phone. Nothing is uninstalled: they work again as soon as you turn this off or ORBIT stops.",
    )));

    let add = say("Ajouter", "Add");
    let kinds = widgets::KINDS
        .iter()
        .map(|k| button(&format!("{WIDGET}{}", k.id), k.name(f), add).help(widget_help(k, f)));

    let (w, s) = (wallpaper::texts(f), &shown.wallpaper);
    let choose = say("Choisir…", "Choose…");
    let slider = |id: &str, label: &str, now: f32| {
        let kind = Kind::Slider {
            now: (now * 100.0).round().into(),
            min: 0.0,
            max: 200.0,
            step: 5.0,
            unit: " %".into(),
        };
        Row::new(id, label, kind)
    };
    let video = |v: &std::path::Path| v.file_name().map(|n| n.to_string_lossy().into_owned());
    let name = s.screens.first().and_then(|s| video(&s.video));
    let scene = s.screens.first().and_then(|s| s.scene);
    let mut wall = vec![
        on("wallpaper.on", w.title, s.on).help(shown.problem.unwrap_or(say(
            "Une vidéo muette ou un dessin derrière tes icônes. Il s'arrête quand rien ne le montre. Ton image de Windows n'est pas touchée.",
            "A silent video or a drawing behind your icons. It stops when nothing shows it. Your Windows picture is left alone.",
        ))),
        Row::new(
            "wallpaper.scene",
            say("Fond", "Shows"),
            Kind::Choice {
                now: scene.map_or("video", Scene::word).into(),
                options: std::iter::once(("video".into(), say("Vidéo", "Video").into()))
                    .chain(Scene::ALL.map(|s| (s.word().into(), s.name(f).into())))
                    .collect(),
            },
        )
        .help(say(
            "Les dessins suivent ta souris et le son du PC. Rien n'est enregistré.",
            "The drawings follow your mouse and the sound of the PC. Nothing is recorded.",
        )),
        button("wallpaper.pick", say("Vidéo", "Video"), choose).help(name.as_deref().unwrap_or(
            say(
                "Un fichier mp4, mov, mkv ou webm de ce PC.",
                "An mp4, mov, mkv or webm file of this PC.",
            ),
        )),
    ];
    if ambience::scenery().is_some() {
        for row in &mut wall {
            row.off = true;
        }
        wall[0].help = say(
            "L'ambiance a déjà son fond. Éteins « Fond animé de l'ambiance », dans Apparence, pour choisir le tien.",
            "The ambience already has its own. Turn off \"Wallpaper of the ambience\", in Appearance, to choose yours.",
        )
        .into();
    }
    let screens = wallpaper::displays();
    if screens.len() > 1 {
        wall.extend(screens.iter().map(|d| {
            let own = s.screens.iter().find(|s| s.id == d.id);
            let name = own.and_then(|s| video(&s.video));
            let help = name.as_deref().unwrap_or(say(
                "Une autre vidéo sur cet écran.",
                "Another video on this screen.",
            ));
            let label = format!("{} {}", w.screen, d.number);
            button(&format!("{WALLPAPER_SCREEN}{}", d.id), &label, choose).help(help)
        }));
    }
    let mut picture = vec![];
    if let Some(first) = s.screens.first() {
        if s.screens.iter().any(|s| s.scene.is_some()) {
            picture.extend([
                slider("wallpaper.speed", say("Vitesse", "Speed"), first.speed),
                Row::new(
                    "wallpaper.colour",
                    say("Couleur", "Colour"),
                    Kind::Color(first.colour.clone()),
                )
                .help(say(
                    "Laisse vide pour celle du dessin.",
                    "Leave it empty for that of the drawing.",
                )),
            ]);
        }
        if s.screens.iter().any(|s| s.scene.is_none()) {
            picture.push(
                on("wallpaper.whole", w.whole, first.fit == Fit::Whole).help(say(
                    "Rien n'est coupé, quitte à laisser des bandes noires.",
                    "Nothing is cut, even if it leaves black bands.",
                )),
            );
        }
        picture.extend([
            slider("wallpaper.brightness", w.brightness, first.brightness).help(say(
                "Baisse-la pour mieux lire le nom de tes icônes.",
                "Lower it to read the names of your icons better.",
            )),
            slider("wallpaper.saturation", w.saturation, first.saturation).help(say(
                "À 0 %, le fond passe en noir et blanc.",
                "At 0%, the wallpaper turns black and white.",
            )),
            on("wallpaper.battery", w.battery, s.plays_on_battery).help(say(
                "Sinon, le fond s'arrête dès que le PC est débranché.",
                "Otherwise, the wallpaper stops as soon as the PC is unplugged.",
            )),
        ]);
    }

    let e = export::texts(f);
    let obs = vec![
        on("obs.on", "OBS Studio", shown.obs).help(say(
            "Lance ou arrête l'enregistrement et le direct depuis l'onglet Outils, avec la durée dans l'îlot.",
            "Start or stop the recording and the stream from the Tools tab, with the time in the island.",
        )),
        button(
            "obs.password",
            say("Mot de passe d'OBS", "OBS password"),
            say("Écrire…", "Enter…"),
        )
        .help(say(
            "Dans OBS : Outils, puis Paramètres du serveur WebSocket. Il reste chiffré sur ce PC.",
            "In OBS: Tools, then WebSocket Server Settings. It stays encrypted on this PC.",
        )),
    ];
    let folder = shown.folder.as_ref().map(|p| p.display().to_string());
    let mut exports = vec![button("export.choose", e.title, choose).help(
        folder.as_deref().unwrap_or(say(
            "Choisis le dossier où ton logiciel de montage écrit ses vidéos : l'îlot te dit quand l'une d'elles est prête.",
            "Choose the folder your video editor writes to: the island tells you when a video is ready.",
        )),
    )];
    if shown.folder.is_some() {
        exports.push(
            button("export.stop", e.stop, say("Arrêter", "Stop")).help(say(
                "Tes vidéos restent où elles sont.",
                "Your videos stay where they are.",
            )),
        );
    }

    let (b, s) = (band::texts(f), &shown.band);
    let corner = Corner::ALL.iter().find(|c| c.0 == s.corner);
    let corners = Corner::ALL.iter().zip(b.corners);
    let mut band = vec![
        on("band.on", b.title, s.on).help(say(
            "Une ligne de mesures par-dessus ton jeu. Elle laisse passer les clics.",
            "A line of measures over your game. It lets clicks through.",
        )),
        on("band.games", b.games_only, s.games_only)
            .help(say(
                "Sinon, elle se montre sur tout ce qui est en plein écran, même un film.",
                "Otherwise, it shows over anything in full screen, even a film.",
            ))
            .when(s.on),
        choice(
            "band.corner",
            say("Coin", "Corner"),
            corner.map_or("", |c| c.1),
            corners.map(|(c, name)| (c.1, name)).collect(),
        )
        .help(say(
            "Prends celui où ton jeu n'affiche rien.",
            "Take the one where your game shows nothing.",
        ))
        .when(s.on),
    ];
    if shown.denied {
        band.push(
            button("band.allow", b.allow, say("Autoriser", "Allow")).help(say(
                "Windows demande ton accord une fois pour compter les images par seconde.",
                "Windows asks you to agree once to count the frames per second.",
            )),
        );
    }
    let items = band::Item::ALL.iter().map(|(i, name)| {
        let help = match i {
            band::Item::Fps => say(
                "Maintenant, en moyenne, et dans les moments les plus lents.",
                "Now, on average, and in the slowest moments.",
            ),
            band::Item::Cpu => say(
                "À quel point le processeur est occupé.",
                "How busy the processor is.",
            ),
            band::Item::Gpu => say(
                "À quel point la carte graphique est occupée.",
                "How busy the graphics card is.",
            ),
            band::Item::Ram => say(
                "La part de la mémoire du PC qui est prise.",
                "How much of the memory of the PC is taken.",
            ),
            band::Item::Heat => say(
                "Celles que ton PC veut bien donner.",
                "Those your PC agrees to give.",
            ),
            band::Item::Network => say(
                "Ce qui arrive et ce qui part.",
                "What comes in and what goes out.",
            ),
            band::Item::Graph => say(
                "Une courbe régulière veut dire un jeu fluide.",
                "An even curve means a smooth game.",
            ),
        };
        on(
            &format!("{BAND_ITEM}{name}"),
            i.label(f),
            s.items.contains(i),
        )
        .help(help)
        .when(s.on)
    });

    let links = vec![
        on("drawer.on", t.drawer, shown.drawer).help(say(
            "Tes sites dans une petite fenêtre, depuis l'onglet Outils. Tu y restes connecté.",
            "Your sites in a small window, from the Tools tab. You stay signed in.",
        )),
        on("phone.on", t.phone, shown.phone).help(say(
            "Échange des fichiers et du texte, et porbite le PC depuis ton téléphone. Un téléphone accepté peut tout contrôler ici : allume ceci seulement chez toi.",
            "Exchange files and text, and drive the PC from your phone. A phone you accept can control everything here: turn this on only at home.",
        )),
    ];
    let mut styles = vec![("", "Windows")];
    styles.extend(Style::ALL.iter().map(|s| (s.word(), s.name(f))));
    let switcher = vec![
        choice(
            "switcher.style",
            "Alt+Tab",
            shown.style.map_or("", Style::word),
            styles,
        )
        .help(say(
            "Comment tes fenêtres se présentent quand tu passes de l'une à l'autre.",
            "How your windows line up when you go from one to the other.",
        )),
    ];

    let section = |page, fr, en, rows| Section::new(page, say(fr, en), rows);
    vec![
        section(Page::Taskbar, "Barre d'ORBIT", "Bar of ORBIT", taskbar),
        section(Page::Taskbar, "Fichiers", "Files", files),
        section(
            Page::Widgets,
            "À poser sur le bureau",
            "To put on the desktop",
            kinds.collect(),
        ),
        section(Page::Wallpaper, "Fond", "Wallpaper", wall),
        section(Page::Wallpaper, "Image", "Picture", picture),
        section(Page::Streaming, "OBS", "OBS", obs),
        section(Page::Streaming, "Montage", "Editing", exports),
        section(Page::Games, "Bande de mesures", "Band of measures", band),
        section(
            Page::Games,
            "Ce qu'elle montre",
            "What it shows",
            items.collect(),
        ),
        section(Page::Tools, "Web et téléphone", "Web and phone", links),
        section(Page::Tools, "Fenêtres", "Windows", switcher),
    ]
}

pub fn load_style() -> Option<Style> {
    let text = std::fs::read_to_string(store::path("switcher.txt")?).ok()?;
    Style::ALL.into_iter().find(|s| s.word() == text)
}

fn save_style(style: Option<Style>) -> std::io::Result<()> {
    let path = store::path("switcher.txt").ok_or(std::io::ErrorKind::NotFound)?;
    store::replace_file(&path, style.map_or("", Style::word).as_bytes())
}

fn start_widgets() -> Option<Widgets> {
    Widgets::start()
        .inspect_err(|e| crate::log(&format!("widgets: {e}")))
        .ok()
}

fn ask(text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = HSTRING::from(text);
    unsafe { MessageBoxW(None, &text, w!("ORBIT"), style | MB_SETFOREGROUND) }
}

/// `one_line` drops the spaces that show what a line belongs to.
fn keep_indent(text: &str) -> String {
    let start = text.len() - text.trim_start().len();
    format!("{}{}", &text[..start], logic::one_line(text))
}
