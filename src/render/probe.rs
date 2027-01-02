//! `--probe-looks`: draws every tab, theme, bar and visualiser with made up content, and saves
//! each picture as `%TEMP%\orbit-<name>.bmp`.

use super::card::{Labels, Note};
use super::*;
use crate::controls::Audio;
use crate::drawer::Site;
use crate::levels::Volume;
use crate::look::{THEMES, Theme};
use crate::music::{BARS, Bar, Ear, VISUALS};
use crate::panes::{
    CallsView, Pane, PhoneView, Side, SitesView, agent_samples, call_samples, home_samples,
};
use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};
use windows::Win32::UI::WindowsAndMessaging::*;

const SCALE: f32 = 1.5;
const LABELS: Labels = Labels {
    settings: "Réglages",
    chips: ["Tout", "Textes", "Liens", "Images", "Fichiers", "Gardés"],
    clear: "Vider",
    clear_all: "Tout effacer",
    notices: "alertes",
    to_phone: "Envoyer au téléphone",
    quick: ["Capturer", "Découper", "Filmer"],
    stop: "Arrêter",
    add: "Ajouter",
};
const NAMES: [&str; logic::TABS.len()] = [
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
];

/// A gradient, as an app would give its icon.
fn picture(key: u64, w: u32, h: u32, from: [u8; 3], to: [u8; 3]) -> Picture {
    let pixels = (0..w * h).flat_map(|i| {
        let k = (i % w + i / w) as f32 / (w + h) as f32;
        let mix = |c: usize| (from[c] as f32 * (1.0 - k) + to[c] as f32 * k) as u8;
        [mix(0), mix(1), mix(2), 255]
    });
    let pixels = pixels.collect();
    Some((key, Arc::new(Thumb { w, h, pixels })))
}

fn row(icon: &'static str, text: &str, sub: &str) -> Row {
    Row {
        icon,
        text: text.into(),
        sub: sub.into(),
        bright: true,
        ..Default::default()
    }
}

fn blank(grid: Grid) -> Card<'static> {
    Card {
        grid,
        rows: vec![],
        message: None,
        note: Note {
            title: "Rien ici",
            hint: "Reviens plus tard",
            ask: false,
        },
        hover: None,
        labels: &LABELS,
        count: 0,
        more: [false; 2],
        chip: 0,
        volume: Some((0.6, false)),
        app: None,
        phone: true,
        film: None,
        slots: vec![],
        tools: vec![],
        pages: None,
        gauges: vec![],
        power: None,
        calling: false,
        pane: None,
    }
}

fn copies(dense: bool) -> Card<'static> {
    let copy = |icon, badge: &str, text: &str, sub: &str, aside: &str| Row {
        badge: badge.into(),
        aside: aside.into(),
        ..row(icon, text, sub)
    };
    let long = "Penser à arroser les plantes du balcon, puis à rappeler le garage pour la voiture. \
                Le reste peut attendre lundi.";
    let mut rows = vec![
        copy(icons::TYPE, "Texte", long, "112 caractères", "14:05"),
        copy(icons::IMAGE, "Image", "", "1280 × 720", "13:48"),
        copy(
            icons::LINK,
            "Lien",
            "https://exemple.fr/une/page",
            "27 caractères",
            "13:20",
        ),
        copy(
            icons::FILES,
            "Fichiers",
            "devis.pdf\nplan.png",
            "2 fichiers",
            "11:02",
        ),
        copy(icons::PIN, "Gardé", "12 rue des Lilas", "16 caractères", ""),
    ];
    rows[0].marked = true;
    rows[2].pinned = true;
    rows[1].picture = picture(20, 240, 135, [200, 120, 40], [80, 60, 220]);
    Card {
        rows,
        count: 9,
        more: [false, true],
        hover: Some(Hit::Row(2)),
        ..blank(Grid::new(Tab::Clipboard, dense, false))
    }
}

/// `count` piles of alerts, seen from the `first`.
fn notices(first: usize, count: usize) -> Card<'static> {
    let notice = |key, text, sub, aside: &str, badge: &str, to| Row {
        aside: aside.into(),
        badge: badge.into(),
        picture: picture(key, 64, 64, [240, 200, 180], to),
        ..row(icons::BELL, text, sub)
    };
    let grid = Grid::new(Tab::Notices, false, false).fit(count);
    let mut card = Card {
        rows: vec![
            notice(
                10,
                "Messages · Camille",
                "On se retrouve à 18 h ?",
                "14:05",
                "3",
                [90, 40, 200],
            ),
            notice(
                11,
                "Agenda · Réunion",
                "Dans dix minutes, salle bleue",
                "13:50",
                "",
                [40, 160, 60],
            ),
            Row {
                picture: None,
                ..notice(
                    12,
                    "Courrier · Nouvelle facture",
                    "Elle est prête",
                    "11:32",
                    "2",
                    [0; 3],
                )
            },
        ],
        count,
        more: [first > 0, first + grid.shown() < count],
        pages: logic::pages(&grid, first, count),
        hover: Some(Hit::Row(0)),
        ..blank(grid)
    };
    card.rows.truncate(count);
    card
}

fn controls() -> Card<'static> {
    let tile = |icon, text, sub, marked, holds| Row {
        marked,
        holds,
        ..row(icon, text, sub)
    };
    Card {
        rows: vec![
            tile(icons::WIFI, "Wi-Fi", "Maison", true, true),
            tile(icons::BLUETOOTH, "Bluetooth", "Casque", true, true),
            tile(icons::MOON, "Mode nuit", "Allumé", true, true),
            tile(icons::BELL, "Au calme", "Éteint", false, false),
            tile(icons::VOLUME_2, "Son", "Actif", false, false),
            tile(
                icons::BATTERY_CHARGING,
                "Batterie",
                "82 %, charge",
                false,
                false,
            ),
        ],
        gauges: vec![(icons::SUN, 0.72), (icons::VOLUME_2, 0.35)],
        power: Some([
            ("Économie", false),
            ("Équilibré", true),
            ("Performances", false),
        ]),
        hover: Some(Hit::Row(3)),
        ..blank(Grid::controls(2, false))
    }
}

/// A name for the picture, a tab, and what it shows.
fn cards() -> Vec<(&'static str, Tab, Card<'static>)> {
    let shelf = |text: &str, sub: &str, icon| row(icon, text, sub);
    let agents = Card {
        rows: vec![Row {
            level: Some(0.4),
            ..row(icons::TERMINAL, "Sauvegarde 40 %", "")
        }],
        note: Note::default(),
        count: 1,
        ..blank(Grid::new(Tab::Agents, false, true))
    };
    let no_agents = Card {
        rows: vec![
            row(icons::LINK, "Connecter Claude Code", ""),
            row(icons::LINK, "Connecter Codex", ""),
        ],
        note: Note {
            title: "Tes agents de code, d'un coup d'œil",
            hint: "Relie-les une fois : ils te préviennent ici",
            ask: false,
        },
        ..blank(Grid::new(Tab::Agents, false, true))
    };
    let no_files = Card {
        note: Note {
            title: "Pose tes fichiers ici",
            hint: "Tu les reprendras quand tu veux",
            ask: false,
        },
        ..blank(Grid::new(Tab::Shelf, false, false))
    };
    let files = Card {
        rows: vec![
            shelf("Tout prendre", "3 fichiers", icons::FILES),
            Row {
                picture: picture(30, 240, 150, [60, 160, 230], [140, 60, 90]),
                ..shelf("vacances.png", "PNG", icons::FILE)
            },
            shelf("devis.pdf", "PDF", icons::FILE),
            shelf("notes de réunion.txt", "TXT", icons::FILE),
        ],
        count: 4,
        hover: Some(Hit::Row(1)),
        ..blank(Grid::new(Tab::Shelf, false, false))
    };
    let mut slots = vec![
        Some((
            "Dessin".into(),
            picture(40, 64, 64, [90, 90, 240], [240, 120, 60]),
        )),
        Some((
            "Courrier".into(),
            picture(41, 64, 64, [240, 160, 60], [200, 60, 40]),
        )),
    ];
    slots.resize_with(logic::SLOTS, || None);
    let tools = |unfolded: bool| {
        let mut rows = vec![row(icons::GLOBE, "Rouvrir la page web", "")];
        if unfolded {
            let names = ["capture 3.png", "capture 2.png", "capture 1.png"];
            rows.splice(0..0, names.map(|n| row(icons::IMAGE, n, "")));
        }
        let count = rows.len();
        Card {
            slots: slots.clone(),
            tools: vec![
                row(icons::PIPETTE, "Pipette", ""),
                Row {
                    holds: true,
                    marked: unfolded,
                    ..row(icons::IMAGE, "Captures", "")
                },
                Row {
                    marked: true,
                    ..row(icons::LAYOUT_DASHBOARD, "Widgets", "")
                },
            ],
            rows,
            count,
            hover: Some(if unfolded { Hit::Tool(0) } else { Hit::Slot(2) }),
            ..blank(Grid::new(Tab::Tools, false, false).fit(count))
        }
    };
    let bare_tools = Card {
        rows: vec![],
        count: 0,
        ..tools(false)
    };
    let day = Card {
        rows: vec![
            Row {
                aside: "15:00".into(),
                ..row(icons::CALENDAR, "Point avec l'équipe", "")
            },
            row(icons::ALARM_CLOCK, "Nouveau rappel…", ""),
        ],
        count: 2,
        ..blank(Grid::new(Tab::Day, false, false).fit(2))
    };
    let lyrics = Card {
        rows: (0..5)
            .map(|i| Row {
                bright: i == 1,
                ..row(
                    "",
                    [
                        "La nuit descend",
                        "Et la ville s'allume",
                        "On marche encore",
                        "Le long du canal",
                        "Sans se presser",
                    ][i],
                    "",
                )
            })
            .collect(),
        ..blank(Grid::new(Tab::Lyrics, false, false))
    };
    let unfolded = Card {
        rows: vec![Row {
            badge: "1/3".into(),
            aside: "14:05".into(),
            ..row(icons::BELL, "‹ Messages", "Messages · Camille")
        }],
        message: Some(Message {
            text: "Camille\nOn se retrouve à 18 h devant la gare ? ".repeat(12),
            title: 7,
            line: 0,
        }),
        count: 3,
        ..blank(Grid::new(Tab::Notices, false, false))
    };
    let network = |text, marked| Row {
        marked,
        ..row(icons::WIFI, text, "")
    };
    let networks = Card {
        rows: vec![
            row(icons::CHEVRON_LEFT, "Réseaux", ""),
            network("Maison (90 %)", true),
            network("Voisin (40 %)", false),
        ],
        gauges: vec![(icons::VOLUME_2, 0.35)],
        ..blank(Grid::controls(1, true))
    };
    let music = |hover| Card {
        hover,
        ..blank(Grid::new(Tab::Music, false, false))
    };
    let empty = |tab| blank(Grid::new(tab, false, false));
    let ask = Card {
        note: Note {
            title: "Tes alertes au même endroit",
            hint: "Montrer les notifications",
            ask: true,
        },
        ..empty(Tab::Notices)
    };
    vec![
        ("music", Tab::Music, music(None)),
        ("music-hover", Tab::Music, music(Some(Hit::Tab(4)))),
        ("lyrics", Tab::Lyrics, lyrics),
        ("notices-0", Tab::Notices, empty(Tab::Notices)),
        ("notices-1", Tab::Notices, notices(0, 1)),
        ("notices-3", Tab::Notices, notices(0, 3)),
        ("notices-7", Tab::Notices, notices(3, 7)),
        ("message", Tab::Notices, unfolded),
        ("ask", Tab::Notices, ask),
        ("scripts", Tab::Agents, agents),
        ("no-agents", Tab::Agents, no_agents),
        ("shelf", Tab::Shelf, files),
        ("no-files", Tab::Shelf, no_files),
        ("copies", Tab::Clipboard, copies(false)),
        ("copies-dense", Tab::Clipboard, copies(true)),
        ("no-copies", Tab::Clipboard, empty(Tab::Clipboard)),
        ("day", Tab::Day, day),
        ("controls", Tab::Controls, controls()),
        ("networks", Tab::Controls, networks),
        ("tools", Tab::Tools, tools(false)),
        ("tools-list", Tab::Tools, tools(true)),
        ("tools-bare", Tab::Tools, bare_tools),
    ]
}

fn panes() -> Vec<(&'static str, Tab, Pane)> {
    let french = true;
    let audio = |id: &str, name: &str, default| Audio {
        id: id.into(),
        name: name.into(),
        default,
    };
    let sites = ["exemple.fr", "journal.example", "photos.example.org"];
    let sites = sites.iter().chain(&["recettes.example", "cartes.example"]);
    let sites = sites.filter_map(|s| Site::new(s, None)).collect();
    let calls = |open| {
        Pane::Calls(CallsView {
            french,
            muted: Some(false),
            call: None,
            outputs: vec![
                audio("1", "Casque d'essai", true),
                audio("2", "Haut-parleurs", false),
            ],
            inputs: vec![audio("3", "Micro du casque", true)],
            open,
            volume: Some(Volume {
                percent: 35,
                muted: false,
            }),
            level: None,
            test_failed: false,
            camera: false,
        })
    };
    let phone = |on, devices: &[&str]| {
        Pane::Phone(PhoneView {
            french,
            on,
            devices: devices.iter().map(|d| d.to_string()).collect(),
        })
    };
    let no_sites = SitesView {
        french,
        on: false,
        sites: vec![],
        first: 0,
    };
    let sites = SitesView {
        french,
        on: true,
        sites,
        first: 0,
    };
    let agents = agent_samples(french).into_iter();
    let agents = agents.map(|(name, pane)| (name, Tab::Agents, pane));
    let live = call_samples(french).into_iter();
    let live = live.map(|(name, pane)| (name, Tab::Music, pane));
    let homes = home_samples(french).into_iter();
    let homes = homes.map(|(name, pane)| (name, Tab::Board, pane));
    let others = vec![
        ("sites", Tab::Sites, Pane::Sites(sites)),
        ("no-sites", Tab::Sites, Pane::Sites(no_sites)),
        ("phone", Tab::Phone, phone(true, &["Téléphone d'essai"])),
        ("no-phone", Tab::Phone, phone(false, &[])),
        ("calls", Tab::Calls, calls(None)),
        ("devices", Tab::Calls, calls(Some(Side::Output))),
    ];
    agents.chain(live).chain(homes).chain(others).collect()
}

fn scene<'a>(track: &'a Track, look: Look, tab: Tab, card: Card<'a>, progress: f32) -> Scene<'a> {
    let closed = logic::closed_size(true, None);
    let height = match &card.message {
        Some(_) => tab.height(),
        None => logic::card_height(tab, &card.grid, card.count),
    };
    let (rect, radius) = logic::island(progress, closed, height, true, 0, 8.0);
    Scene {
        rect,
        radius,
        card_x: logic::card_x(0),
        closed_scale: 1.0,
        progress,
        look,
        notch: true,
        track: Some(track),
        music: Style {
            cover_color: true,
            ..Default::default()
        },
        levels: None,
        tab,
        tabs: logic::centred(logic::TABS.to_vec())
            .into_iter()
            .map(|t| (t, NAMES[t as usize]))
            .collect(),
        handle: false,
        card,
        flash: None,
        sensor: None,
        status: None,
        call: None,
        rest: &Shown::Pet(0),
    }
}

pub fn probe() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("static"),
            w!("ORBIT"),
            WS_POPUP | WS_VISIBLE,
            0,
            0,
            (VIEW_W * SCALE) as i32,
            (VIEW_H * SCALE) as i32,
            None,
            None,
            None,
            None,
        )?
    };
    // Glass must not read itself, as in the island.
    if let Err(e) = unsafe { SetWindowDisplayAffinity(window, WDA_EXCLUDEFROMCAPTURE) } {
        crate::log(&format!("looks probe, capture exclusion: {e}"));
    }
    let mut renderer = Renderer::new(window, POINT::default(), SCALE, true)?;
    let mut save = |scene: &Scene, name: String| {
        // Twice: `dump` reads the older of the two buffers.
        renderer.draw(scene)?;
        renderer.draw(scene)?;
        renderer.dump(&std::env::temp_dir().join(format!("orbit-{name}.bmp")))
    };
    let cover: Vec<u8> = (0..64 * 64)
        .flat_map(|i| {
            let (x, y) = (i % 64, i / 64);
            [
                (60 + x * 2) as u8,
                (150 - y * 2) as u8,
                (90 + y * 2) as u8,
                255,
            ]
        })
        .collect();
    let mut track = Track::default();
    (track.title, track.artist) = ("Chanson d'essai".into(), "Personne".into());
    (track.duration, track.reported, track.playing) = (200.0, 83.0, true);
    track.cover = Arc::new(crate::picture::screen_png(64, 64, &cover)?);
    track.cover_id = 1;
    for (name, text) in [
        (
            "question",
            "Question de Claude : Quelle couleur préfères-tu ?",
        ),
        (
            "cloud",
            "Claude : Attend une réponse · Préparer les vacances d'été",
        ),
    ] {
        let (tab, look) = (Tab::Music, Look::new(Theme::Black, None));
        let text = text.to_string();
        let flash = Flash { text, level: None };
        let mut scene = scene(&track, look, tab, blank(Grid::new(tab, false, false)), 0.0);
        let closed = logic::closed_size(false, Some(&flash.text));
        (scene.rect, scene.radius) = logic::island(0.0, closed, 0.0, true, 0, 8.0);
        scene.flash = Some(&flash);
        save(&scene, format!("flash-{name}"))?;
    }
    // Also on a pale theme: the colours are made for the black one.
    for (theme, end) in [(Theme::Black, ""), (Theme::Sand, "-sand")] {
        for (name, tab, card) in cards() {
            let scene = scene(&track, Look::new(theme, None), tab, card, 1.0);
            save(&scene, format!("tab-{name}{end}"))?;
        }
        for (name, tab, pane) in panes() {
            let draw = |c: &Canvas| pane.draw(c, None);
            let card = Card {
                calling: name.starts_with("call-") || name == "call",
                pane: Some(&draw),
                ..blank(Grid::new(tab, false, false))
            };
            let mut scene = scene(&track, Look::new(theme, None), tab, card, 1.0);
            scene.rect.h = pane.height(logic::CARD_W);
            save(&scene, format!("tab-{name}{end}"))?;
        }
    }
    let card = blank(Grid::new(Tab::Music, false, false));
    let mut closed = scene(&track, Look::new(Theme::Black, None), Tab::Music, card, 0.0);
    closed.call = Some((crate::call_apps::FIRST, "Camille", "12:05"));
    save(&closed, "closed-call".into())?;
    let blue = Some([0.23, 0.51, 0.96]);
    for (theme, id, ..) in THEMES {
        let of = |tab, card, accent, progress| {
            scene(&track, Look::new(theme, accent), tab, card, progress)
        };
        let music = || blank(Grid::new(Tab::Music, false, false));
        save(&of(Tab::Music, music(), None, 0.0), format!("look-{id}-0"))?;
        save(&of(Tab::Music, music(), None, 1.0), format!("look-{id}-1"))?;
        save(
            &of(Tab::Clipboard, copies(false), None, 1.0),
            format!("look-{id}-2"),
        )?;
        save(
            &of(Tab::Controls, controls(), blue, 1.0),
            format!("look-{id}-3"),
        )?;
    }
    // Every bar and visualiser, then a track of unknown length.
    let mut ear = Ear::default();
    for i in 0..40 {
        ear.hear([0.9, 0.5, 0.7, 0.4][i % 4]);
    }
    let bars = BARS.map(|b| (b.0, 200.0));
    for (n, (bar, duration)) in bars.into_iter().chain([(Bar::Line, 0.0)]).enumerate() {
        track.duration = duration;
        for progress in [0.0, 1.0] {
            let card = blank(Grid::new(Tab::Music, false, false));
            let look = Look::new(Theme::Graphite, None);
            let scene = Scene {
                music: Style {
                    bar,
                    visual: VISUALS[1 + n % 2].0,
                    cover_color: true,
                },
                levels: Some(ear.levels),
                ..scene(&track, look, Tab::Music, card, progress)
            };
            save(&scene, format!("music-{n}-{progress}"))?;
        }
    }
    unsafe { DestroyWindow(window) }
}

/// `--probe-drawing [--software] [panels]`: what the graphics cost, in a process of their own.
pub fn probe_drawing() -> Result<()> {
    use windows::Win32::Foundation::FILETIME;
    use windows::Win32::System::ProcessStatus::*;
    use windows::Win32::System::Threading::{GetCurrentProcess, GetProcessTimes};
    let args: Vec<_> = std::env::args().skip(2).collect();
    let log = |name: &str| {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        let mut m = PROCESS_MEMORY_COUNTERS_EX2::default();
        let size = size_of_val(&m) as u32;
        let _ = unsafe { GetProcessMemoryInfo(GetCurrentProcess(), (&raw mut m).cast(), size) };
        let mb = |n: usize| n as f32 / 1048576.0;
        crate::log(&format!(
            "drawing {args:?} {name}: private {:.1}, private in memory {:.1}",
            mb(m.PrivateUsage),
            mb(m.PrivateWorkingSetSize)
        ));
    };
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    log("at first");
    if args.iter().any(|a| a == "panels") {
        let _one = crate::panel::Panel::new(Default::default())?;
        log("one panel");
        let _two = crate::panel::Panel::new(Default::default())?;
        log("two panels");
        return Ok(());
    }
    let window = unsafe {
        CreateWindowExW(
            WS_EX_NOREDIRECTIONBITMAP | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE,
            w!("static"),
            w!("ORBIT"),
            WS_POPUP,
            0,
            0,
            (VIEW_W * SCALE) as i32,
            (VIEW_H * SCALE) as i32,
            None,
            None,
            None,
            None,
        )?
    };
    let mut renderer = Renderer::new(window, POINT::default(), SCALE, true)?;
    log("made");
    let track = Track::default();
    for (_, tab, card) in cards() {
        renderer.draw(&scene(
            &track,
            Look::new(Theme::Black, None),
            tab,
            card,
            1.0,
        ))?;
    }
    log("drawn");
    // One opening after the other, as the island does it.
    let cpu = || {
        let mut t = [FILETIME::default(); 4];
        let [made, end, kernel, user] = &mut t;
        let _ = unsafe { GetProcessTimes(GetCurrentProcess(), made, end, kernel, user) };
        (t[2].dwLowDateTime as u64 + t[3].dwLowDateTime as u64) as f32 / 10_000.0
    };
    const FRAMES: usize = 120;
    for (theme, id, ..) in THEMES {
        let (from, start) = (cpu(), std::time::Instant::now());
        let mut worst = 0.0f32;
        for i in 0..FRAMES {
            let at = std::time::Instant::now();
            let open = i as f32 / FRAMES as f32;
            let look = Look::new(theme, None);
            let card = blank(Grid::new(Tab::Music, false, false));
            renderer.draw(&scene(&track, look, Tab::Music, card, open))?;
            worst = worst.max(at.elapsed().as_secs_f32() * 1000.0);
        }
        crate::log(&format!(
            "drawing {args:?} {id}: per picture, {:.1} ms of processor, {:.1} ms in all, {worst:.1} at worst",
            (cpu() - from) / FRAMES as f32,
            start.elapsed().as_secs_f32() * 1000.0 / FRAMES as f32,
        ));
    }
    // Closed, with music: what may last for hours.
    let mut ear = Ear::default();
    let from = cpu();
    for i in 0..FRAMES {
        let mut closed = scene(
            &track,
            Look::new(Theme::Black, None),
            Tab::Music,
            blank(Grid::new(Tab::Music, false, false)),
            0.0,
        );
        ear.hear([0.9, 0.5, 0.7, 0.4][i % 4]);
        closed.levels = Some(ear.levels);
        renderer.draw(&closed)?;
    }
    crate::log(&format!(
        "drawing {args:?} closed: {:.1} ms of processor per picture",
        (cpu() - from) / FRAMES as f32
    ));
    log("opened");
    renderer.trim();
    log("trimmed");
    drop(renderer);
    log("dropped");
    Ok(())
}
