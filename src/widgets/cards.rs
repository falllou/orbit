//! What the newer kinds say: the parts of the PC, the sky, the coins, the clocks that move. The
//! drawing is in `scenes.rs`, and a bar only needs the value and the detail of each card.

use super::live::{Click, Env, NEVER, Widget, hour_name, volume_now, whole};
use super::moves::{fall, knob_turn};
use super::worker::{Answer, Ask, TEST};
use super::*;
use crate::export::size_text;
use crate::perf::{Load, Sampler, Wanted};
use std::time::{Duration, Instant};

/// Of what moves by itself: slow for a film, enough for a turbine.
const FRAME: Duration = Duration::from_millis(80);
/// Of the digits that fall, which take half a second in a minute.
const FALLING: Duration = Duration::from_millis(33);
/// Windows does not tell when a load changes: it is read only while seen.
const LOAD: Duration = Duration::from_secs(3);
/// How long another hour of the weather is shown before now comes back.
const GLANCE: Duration = Duration::from_secs(20);

/// What a click on a button of the performance widget did, in bytes.
#[derive(Clone, Copy, Default)]
pub struct Done {
    pub freed: Option<u64>,
    pub cleaned: Option<u64>,
    /// Old files found, to erase once the user agrees.
    pub found: Option<u64>,
    /// Millions of bits per second. `Some(None)` when the test failed.
    pub speed: Option<Option<f64>>,
    /// Which one is at work.
    pub busy: Option<usize>,
}

/// What Windows and the drivers tell. Empty where they tell nothing.
#[derive(Clone, Default)]
pub struct Measures {
    pub load: Load,
    pub cores: Vec<f32>,
    pub cpu_heat: Option<f32>,
    pub fan: Option<u32>,
}

fn percent(part: f32) -> String {
    format!("{} %", (part * 100.0).round())
}

fn row(label: &str, value: String) -> Row {
    Row {
        label: label.into(),
        value,
        gauge: None,
    }
}

impl Widget {
    /// Pictures that move by themselves stop on battery too, and in a bar, where they are small.
    pub(super) fn moves(&self, env: &Env) -> bool {
        !env.still && !self.bar && !pc::on_battery()
    }

    /// Moves without anything to tell it.
    pub fn is_alive(&self) -> bool {
        matches!(
            self.saved.kind,
            Kind::Dial | Kind::Flip | Kind::Wind | Kind::Cube
        )
    }

    fn measures(&mut self, wanted: Wanted) -> Measures {
        if let Some(made_up) = &self.made_up {
            return made_up.clone();
        }
        if self.sampler.is_none() {
            self.sampler = Sampler::new(wanted).ok();
        }
        let read = self.sampler.as_mut().map(|s| Measures {
            load: s.read(),
            cores: s.cores(),
            cpu_heat: s.cpu_heat(),
            fan: s.gpu_fan(),
        });
        read.unwrap_or_default()
    }

    pub(super) fn newer(&mut self, env: &Env) -> (View, Duration) {
        let fr = env.fr;
        let title = self.saved.kind.info().name(fr).to_string();
        let card = match self.saved.kind {
            Kind::Performance => {
                let (free, all) = care::memory();
                let used = (1.0 - free as f64 / all.max(1) as f64) as f32;
                let card = Card {
                    title,
                    value: percent(used),
                    detail: format!("{} {}", size_text(free, fr), t(fr, "libres", "free")),
                    ring: (!self.bar).then_some((used, 0)),
                    art: Art::Care(self.care(fr)),
                    ..Default::default()
                };
                return (View::Card(card), LOAD);
            }
            Kind::Memory => {
                let (free, all) = care::memory();
                let used = (1.0 - free as f64 / all.max(1) as f64) as f32;
                let taken = size_text(all.saturating_sub(free), fr);
                let card = Card {
                    title,
                    value: percent(used),
                    detail: format!("{taken} / {}", size_text(all, fr)),
                    rows: vec![
                        row(t(fr, "Utilisée", "Used"), taken),
                        row(t(fr, "Libre", "Free"), size_text(free, fr)),
                    ],
                    ring: (!self.bar).then_some((used, 0)),
                    ..Default::default()
                };
                return (View::Card(card), LOAD);
            }
            Kind::Cores => return (View::Card(self.cores(fr, title)), LOAD),
            Kind::Gpu => return (View::Card(self.gpu(fr, title)), LOAD),
            Kind::Heat => return (View::Card(self.heat(fr, title)), Duration::from_secs(5)),
            Kind::Moon => {
                let phase = sky::moon(env.now);
                let day = |phase| {
                    let local = sky::next_moon(env.now, phase) + env.offset;
                    env.date(local, t(fr, "d MMM", "MMM d"))
                };
                let card = Card {
                    title: sky::phase_name(phase, fr).into(),
                    value: percent(sky::lit(phase) as f32),
                    detail: sky::phase_name(phase, fr).into(),
                    rows: vec![
                        row(t(fr, "Éclairée", "Lit"), percent(sky::lit(phase) as f32)),
                        row(t(fr, "Pleine lune", "Full moon"), day(0.5)),
                        row(t(fr, "Nouvelle lune", "New moon"), day(0.0)),
                    ],
                    art: Art::Moon(sky::moon_seen(phase, south())),
                    ..Default::default()
                };
                return (View::Card(card), Duration::from_secs(1800));
            }
            Kind::SunPath => self.sun_path(env),
            Kind::Scene => {
                let card = self.scene(env);
                let next = match self.hour {
                    0 => Duration::from_secs(600),
                    _ => GLANCE,
                };
                return (View::Card(card), next);
            }
            Kind::Wind => return self.wind(env),
            Kind::Flip => return self.flip(env),
            Kind::Stopwatch => {
                let seconds = self.elapsed(env);
                let runs = self.begun.is_some();
                let shown = typed::show_duration(seconds.floor());
                let card = Card {
                    title,
                    value: match runs || seconds == 0.0 {
                        true => shown,
                        // At rest, the hundredths can be read.
                        false => {
                            let sign = t(fr, ",", ".");
                            format!("{shown}{sign}{:02}", (seconds.fract() * 100.0) as u32)
                        }
                    },
                    detail: match (runs, seconds == 0.0) {
                        (true, _) => t(fr, "Clique : pause", "Click to pause"),
                        (_, true) => t(fr, "Clique pour lancer", "Click to start"),
                        _ => t(fr, "En pause", "Paused"),
                    }
                    .into(),
                    // The hand of a real one: a turn in a minute.
                    ring: (!self.bar).then_some(((seconds.floor() % 60.0 / 60.0) as f32, 0)),
                    ..Default::default()
                };
                let next = match runs {
                    true => Duration::from_secs_f64(1.01 - seconds.fract()),
                    false => NEVER,
                };
                return (View::Card(card), next);
            }
            Kind::Cube => return self.cube(env),
            // The prices come as those of the stocks.
            _ => self.online(env),
        };
        // The sun moves by a hair in ten minutes; the rest changes with an answer or a click.
        (View::Card(card), Duration::from_secs(600))
    }

    fn care(&self, fr: bool) -> [(&'static str, String); 2] {
        let done = |amount: Option<u64>, idle: &str, none: &str, words: &str| match amount {
            None => idle.to_string(),
            Some(0) => none.to_string(),
            Some(n) => format!("{} {words}", size_text(n, fr)),
        };
        let mut said = [
            done(
                self.done.freed,
                t(fr, "Clique pour en rendre", "Click to give some back"),
                t(fr, "Rien à rendre", "Nothing to give back"),
                t(fr, "rendus", "given back"),
            ),
            done(
                self.done.cleaned,
                t(fr, "De plus d'un jour", "Older than a day"),
                t(fr, "Rien à effacer", "Nothing to erase"),
                t(fr, "effacés", "erased"),
            ),
        ];
        if let Some(busy) = self.done.busy.and_then(|i| said.get_mut(i)) {
            *busy = "…".into();
        }
        let [memory, files] = said;
        [
            (t(fr, "Mémoire", "Memory"), memory),
            (t(fr, "Fichiers temporaires", "Temporary files"), files),
        ]
    }

    fn cores(&mut self, fr: bool, title: String) -> Card {
        let wanted = Wanted {
            cores: true,
            ..Default::default()
        };
        let Measures { load, cores, .. } = self.measures(wanted);
        let cpu = load.cpu;
        // By steps, so that a quiet PC is not drawn again for nothing.
        let part = |load: &f32| (load / 5.0).round() / 20.0;
        let count = cores.len().max(1);
        Card {
            title,
            value: cpu.map_or("…".into(), |c| format!("{} %", c.round())),
            detail: match (cores.len(), fr) {
                (0, _) => String::new(),
                (_, true) => format!("{count} cœurs logiques"),
                (_, false) => format!("{count} logical cores"),
            },
            art: Art::Cores(cores.iter().map(part).collect()),
            ..Default::default()
        }
    }

    fn gpu(&mut self, fr: bool, title: String) -> Card {
        let wanted = Wanted {
            gpu: true,
            heat: true,
            ..Default::default()
        };
        let large = self.saved.size == Size::Large;
        let none = || match large {
            true => t(fr, "indisponible", "unavailable").to_string(),
            // No room for the word.
            false => "—".to_string(),
        };
        let Measures { load, fan, .. } = self.measures(wanted);
        // The driver of NVIDIA only tells its own library.
        if fan.is_none() && self.nvidia.is_none() {
            self.nvidia = Some(care::Nvidia::open());
        }
        let own = self.nvidia.as_ref().and_then(|n| n.as_ref()?.fan());
        let fans_name = match large {
            true => t(fr, "Ventilateurs", "Fans"),
            false => t(fr, "Ventilo", "Fans"),
        };
        let (fans, speed) = match (fan, own) {
            (Some(turns), _) => (fans_name, format!("{turns} {}", t(fr, "tr/min", "rpm"))),
            (_, Some(percent)) => (
                t(fr, "Ventilo NVIDIA", "NVIDIA fans"),
                format!("{percent} %"),
            ),
            _ => (fans_name, none()),
        };
        let heat = load.gpu_heat.map(|h| format!("{h:.0} °C"));
        let part = load.gpu.map(|g| (g / 100.0).clamp(0.0, 1.0));
        Card {
            title,
            value: part.map_or("…".into(), percent),
            detail: heat.clone().unwrap_or_default(),
            rows: vec![
                row(t(fr, "Chaleur", "Heat"), heat.unwrap_or_else(none)),
                row(fans, speed),
            ],
            ring: (!self.bar).then_some((part.unwrap_or(0.0), 0)),
            ..Default::default()
        }
    }

    fn heat(&mut self, fr: bool, title: String) -> Card {
        let wanted = Wanted {
            gpu: true,
            heat: true,
            ..Default::default()
        };
        let Measures { load, cpu_heat, .. } = self.measures(wanted);
        let (cpu, gpu, zone) = (cpu_heat, load.gpu_heat, load.zone_heat);
        let disks = match &self.answer {
            Some(Answer::Heat(disks)) => &disks[..],
            _ => &[],
        };
        let size = self.saved.size;
        let known = |label: &str, heat: f32| Row {
            label: label.into(),
            value: format!("{heat:.0} °C"),
            // Without it, a medium one has two columns.
            gauge: (size != Size::Medium).then_some((heat / 100.0).clamp(0.0, 1.0)),
        };
        let one = |label: &str, heat: Option<f32>| match heat {
            Some(heat) => known(label, heat),
            None => row(label, t(fr, "indisponible", "unavailable").into()),
        };
        let short = |long, short| if size == Size::Small { short } else { long };
        let mut all = vec![(short(t(fr, "Processeur", "Processor"), "CPU"), cpu)];
        // The firmware measures somewhere in the PC, which is not the processor itself.
        if cpu.is_none() && zone.is_some() {
            all.push((short(t(fr, "Zone du PC", "PC zone"), "Zone"), zone));
        }
        all.push((short(t(fr, "Graphique", "Graphics"), "GPU"), gpu));
        let mut rows: Vec<Row> = all.iter().map(|(label, heat)| one(label, *heat)).collect();
        for (number, heat) in disks {
            let label = format!("{} {number}", t(fr, "Disque", "Disk"));
            rows.push(known(&label, f32::from(*heat)));
        }
        if disks.is_empty() {
            rows.push(one(t(fr, "Disques", "Disks"), None));
        }
        // Only a large one has room for what is missing, unless all of it is.
        let measured = |r: &Row| r.value.ends_with("°C");
        if size != Size::Large && rows.iter().any(measured) {
            rows.retain(measured);
        }
        Card {
            title,
            rows,
            ..Default::default()
        }
    }

    pub(super) fn path(&self, env: &Env, place: &online::Place) -> SunPath {
        const STEPS: i32 = 48;
        let there = self.there(env);
        let offset = there - env.now;
        let midnight = (there / time::DAY).floor() * time::DAY - offset;
        let height = |i| {
            let t = midnight + f64::from(i) / f64::from(STEPS) * time::DAY;
            sky::sun_height(t, place.latitude, place.longitude) as f32
        };
        let ends = match sky::sun(midnight + time::DAY / 2.0, place.latitude, place.longitude) {
            sky::Sun::Day { rise, set } => [rise, set].map(|t| time::clock(t + offset)),
            sky::Sun::AlwaysUp => [
                t(env.fr, "Toujours levé", "Always up").into(),
                String::new(),
            ],
            sky::Sun::AlwaysDown => [t(env.fr, "Jamais levé", "Never up").into(), String::new()],
        };
        SunPath {
            heights: (0..=STEPS).map(height).collect(),
            now: ((env.now - midnight) / time::DAY) as f32,
            ends,
            moon: None,
        }
    }

    fn sun_path(&self, env: &Env) -> Card {
        let fr = env.fr;
        let Some(place) = self.place() else {
            return self.online(env);
        };
        let path = self.path(env, &place);
        let there = self.there(env);
        let noon = ((there / time::DAY).floor() + 0.5) * time::DAY - (there - env.now);
        let length = match sky::sun(noon, place.latitude, place.longitude) {
            sky::Sun::Day { rise, set } => set - rise,
            sky::Sun::AlwaysUp => time::DAY,
            sky::Sun::AlwaysDown => 0.0,
        };
        let minutes = (length / 60.0).round() as u32;
        let length = format!("{} h {:02}", minutes / 60, minutes % 60);
        let highest = path.heights.iter().copied().fold(-90.0, f32::max);
        Card {
            title: place.name,
            value: length.clone(),
            detail: t(fr, "de jour", "of daylight").into(),
            rows: vec![
                row(t(fr, "Durée du jour", "Day length"), length),
                row(
                    t(fr, "Plus haut du soleil", "Highest sun"),
                    format!("{highest:.0}°"),
                ),
            ],
            credit: self.place_credit(),
            art: Art::SunPath(path),
            ..Default::default()
        }
    }

    fn scene(&mut self, env: &Env) -> Card {
        let fr = env.fr;
        let mut card = self.online(env);
        let Some(Answer::Weather(weather)) = &self.answer else {
            return card;
        };
        if self.held.is_none() && Instant::now() >= self.glance_end {
            self.hour = 0;
        }
        let first = (self.there(env) / 3600.0).floor() as i64;
        let coming = weather.hours.iter().filter(|h| h.at >= first).take(25);
        let coming: Vec<&online::Hour> = coming.collect();
        self.hour = self.hour.min(coming.len().saturating_sub(1));
        let Some(hour) = coming.get(self.hour) else {
            return card;
        };
        // Now is measured; the other hours are foreseen.
        let (degrees, code, day) = match self.hour {
            0 => (weather.degrees, weather.code, weather.day),
            _ => (hour.degrees, hour.code.unwrap_or(weather.code), hour.day),
        };
        let named = |(i, h): (usize, &&online::Hour)| {
            let name = match i % 6 == 0 && i < 24 {
                true => hour_name(h.at.rem_euclid(24), fr),
                false => String::new(),
            };
            (h.degrees as f32, name)
        };
        let all = coming.iter().map(|h| h.degrees);
        let (low, high) = all.fold((f64::MAX, f64::MIN), |(l, h), v| (l.min(v), h.max(v)));
        card.value = format!("{:.0}°", whole(degrees));
        card.detail = online::sky_of(code, day, fr).1.to_string() + self.stale(fr);
        card.rows.clear();
        card.art = Art::Scene(Box::new(Scene {
            hours: coming.iter().enumerate().map(named).collect(),
            at: self.hour,
            code,
            day,
            when: match self.hour {
                0 => t(fr, "Maintenant", "Now").into(),
                _ => hour_name(hour.at.rem_euclid(24), fr),
            },
            feels: hour.feels.map_or(String::new(), |f| {
                format!("{} {:.0}°", t(fr, "Ressenti", "Feels like"), whole(f))
            }),
            range: format!("↓ {:.0}°  ↑ {:.0}°", whole(low), whole(high)),
        }));
        card
    }

    fn wind(&self, env: &Env) -> (View, Duration) {
        let fr = env.fr;
        let mut card = self.online(env);
        let Some(Answer::Wind(wind)) = &self.answer else {
            return (View::Card(card), NEVER);
        };
        // Faster than a large turbine, but the eye can still follow it from picture to picture.
        let turns = if wind.speed < 1.0 {
            0.0
        } else {
            (wind.speed / 90.0).clamp(0.03, 0.6)
        };
        let moves = self.moves(env) && turns > 0.0;
        card.art = Art::Wind {
            turn: if moves {
                (env.now * turns).fract() as f32
            } else {
                0.0
            },
            from: wind.from as f32,
        };
        card.value = format!("{:.0}", wind.speed);
        card.unit = "km/h";
        card.detail = online::wind_name(wind.from, fr).to_string() + self.stale(fr);
        card.rows = wind.gusts.map_or(vec![], |g| {
            vec![row(t(fr, "Rafales", "Gusts"), format!("{g:.0} km/h"))]
        });
        card.credit = "Open-Meteo.com";
        (View::Card(card), if moves { FRAME } else { NEVER })
    }

    fn flip(&self, env: &Env) -> (View, Duration) {
        let local = env.local();
        let second = local.rem_euclid(60.0);
        let digits = |t| {
            let (h, m) = time::hm(t);
            [h / 10, h % 10, m / 10, m % 10].map(|d| char::from_digit(d, 10).unwrap_or('0'))
        };
        let part = fall(second).filter(|_| self.moves(env));
        let card = Card {
            value: time::clock(local),
            detail: env.date(local, t(env.fr, "dddd d MMMM", "dddd, MMMM d")),
            art: Art::Flip(Flip {
                digits: digits(local),
                before: digits(local - 60.0),
                part: part.unwrap_or(1.0),
            }),
            ..Default::default()
        };
        // Right at the minute, or the start of the fall would be lost.
        let minute = Duration::from_secs_f64(60.002 - second);
        (View::Card(card), part.map_or(minute, |_| FALLING))
    }

    fn cube(&self, env: &Env) -> (View, Duration) {
        let faces = match (&self.answer, self.failed) {
            (Some(Answer::Pictures(faces)), _) if !faces.is_empty() => faces.clone(),
            (Some(_), _) => {
                return (
                    self.say(t(env.fr, "Aucune photo ici", "No photo here")),
                    NEVER,
                );
            }
            (_, true) => {
                let words = t(env.fr, "Dossier illisible", "Unreadable folder");
                return (self.say(words), NEVER);
            }
            _ => return (self.say("…"), NEVER),
        };
        let moves = self.moves(env);
        // Every side comes in 20 seconds, the top and the bottom in turn.
        let turn = match moves {
            true => (
                (env.now / 20.0).fract() as f32 * std::f32::consts::TAU,
                (env.now / 27.0 * std::f64::consts::TAU).sin() as f32 * 0.55,
            ),
            false => (0.6, -0.4),
        };
        let view = View::Cube { faces, turn };
        (view, if moves { FRAME } else { NEVER })
    }

    fn elapsed(&self, env: &Env) -> f64 {
        self.counted + self.begun.map_or(0.0, |b| (env.now - b).max(0.0))
    }

    /// The test of the speed, in one line.
    pub(super) fn test_line(&self, fr: bool) -> Row {
        let value = match (self.done.busy, self.done.speed) {
            (Some(_), _) => t(fr, "Test en cours…", "Testing…").into(),
            (_, None) => t(fr, "Clique : test de débit", "Click: speed test").into(),
            (_, Some(None)) => t(fr, "Le test a échoué", "The test failed").into(),
            (_, Some(Some(speed))) => {
                let speed = calc::show(
                    if speed < 10.0 {
                        (speed * 10.0).round() / 10.0
                    } else {
                        speed.round()
                    },
                    fr,
                );
                format!(
                    "{} {speed} {}",
                    t(fr, "Test :", "Test:"),
                    t(fr, "Mbit/s", "Mbps")
                )
            }
        };
        row("", value)
    }

    /// Keeps the answer of a work the user asked for. False when it is something else.
    pub(super) fn work_done(&mut self, answer: &Answer) -> bool {
        match answer {
            Answer::Freed(bytes) => self.done.freed = Some(*bytes),
            Answer::Cleaned(bytes) => self.done.cleaned = Some(*bytes),
            Answer::TempSize(0) => self.done.cleaned = Some(0),
            Answer::TempSize(bytes) => self.done.found = Some(*bytes),
            Answer::Speed(speed) => self.done.speed = Some(*speed),
            _ => return false,
        }
        self.done.busy = None;
        true
    }

    /// What the user has to agree to before the files that were found go.
    pub fn ask_first(&mut self, fr: bool) -> Option<Click> {
        let size = size_text(self.done.found.take()?, fr);
        let folder = care::temp_folder()?;
        let folder = folder.to_string_lossy();
        let folder = folder.trim_start_matches(r"\\?\");
        let text = match fr {
            true => format!(
                "Effacer {size} de fichiers temporaires pour toujours ?\n\nDossier : {folder}\nSeuls les fichiers de plus d'un jour partent. Ceux qui servent en ce moment restent."
            ),
            false => format!(
                "Erase {size} of temporary files for ever?\n\nFolder: {folder}\nOnly files older than a day go. Those in use now stay."
            ),
        };
        Some(Click::Confirm(text, Ask::CleanTemp))
    }

    /// Asks for a work of the user, one at a time.
    pub fn work(&mut self, env: &Env, ask: Ask) {
        self.done.busy = Some(match ask {
            Ask::TempSize | Ask::CleanTemp => 1,
            _ => 0,
        });
        self.pending = Some(env.worker.ask(ask));
    }

    pub(super) fn click_newer(&mut self, env: &Env, x: f32, y: f32) -> Click {
        let (w, h) = self.saved.units();
        match self.saved.kind {
            Kind::Stopwatch => {
                self.counted = self.elapsed(env);
                self.begun = match self.begun {
                    None => Some(env.now),
                    Some(_) => None,
                };
            }
            Kind::Performance if self.done.busy.is_none() => {
                let buttons = care_buttons(w, h);
                match buttons.iter().position(|b| b.contains(x, y)) {
                    Some(0) => self.work(env, Ask::FreeMemory),
                    Some(_) => self.work(env, Ask::TempSize),
                    None => {}
                }
            }
            Kind::Network if self.done.busy.is_none() => {
                let (millions, seconds, host) = TEST;
                let text = match env.fr {
                    true => format!(
                        "Mesurer ton débit ?\n\nLe test télécharge {millions} Mo au plus depuis {host} (Cloudflare), pendant {seconds} secondes au plus. Ce serveur voit ton adresse IP."
                    ),
                    false => format!(
                        "Measure your speed?\n\nThe test downloads {millions} MB at most from {host} (Cloudflare), for {seconds} seconds at most. This server sees your IP address."
                    ),
                };
                return Click::Confirm(text, Ask::Speed);
            }
            // A click elsewhere than on the line comes back to now.
            Kind::Scene if !hours_line(w, h).contains(x, y) => self.hour = 0,
            _ => {}
        }
        Click::Nothing
    }

    /// The button goes down on something that is turned or slid: the widget then stays in place.
    pub fn grab(&mut self, x: f32, y: f32) -> bool {
        let (w, h) = self.saved.units();
        let on = match self.saved.kind {
            Kind::Volume => {
                let (center, radius) = knob(w, h);
                (x - center.0).hypot(y - center.1) < radius + 4.0
            }
            Kind::Scene => {
                matches!(&self.answer, Some(Answer::Weather(_))) && hours_line(w, h).contains(x, y)
            }
            _ => false,
        };
        if !on {
            return false;
        }
        let volume = volume_now().map_or(0.0, |v| f32::from(v.1.percent) / 100.0);
        self.held = Some(((x, y), volume));
        self.slide(x, y);
        true
    }

    /// The pointer goes on with the button down.
    pub fn slide(&mut self, x: f32, y: f32) {
        let Some((before, volume)) = self.held else {
            return;
        };
        let (w, h) = self.saved.units();
        if self.saved.kind == Kind::Scene {
            let line = hours_line(w, h);
            self.hour = ((x - line.x) / line.w * 24.0).round().clamp(0.0, 24.0) as usize;
            self.glance_end = Instant::now() + GLANCE;
            return;
        }
        // Turned by as much as the pointer, never to where it is: the sound cannot jump.
        let turn = knob_turn(knob(w, h).0, before, (x, y));
        let volume = (volume + turn).clamp(0.0, 1.0);
        self.held = Some(((x, y), volume));
        if turn != 0.0
            && let Some((all, now)) = volume_now()
        {
            let to = (volume * 100.0).round() as u8;
            if now.muted && to > 0 {
                all.set_muted(false);
            }
            if to != now.percent {
                all.set_volume(to);
            }
        }
    }

    pub fn release(&mut self) {
        self.held = None;
    }
}

/// The country chosen in Windows is under the equator.
fn south() -> bool {
    use windows::Win32::Globalization::*;
    let mut text = [0u16; 32];
    unsafe {
        let country = GetUserGeoID(GEOCLASS_NATION);
        GetGeoInfoW(country, GEO_LATITUDE, Some(&mut text), 0);
    }
    text[0] == u16::from(b'-')
}
