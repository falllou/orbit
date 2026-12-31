//! What the closed island shows when nothing plays: the time, or one other thing the user chose.
//!
//! What is not known (no battery, no event, no weather yet) leaves its place to the time.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Kind {
    #[default]
    Time,
    Date,
    Weather,
    Battery,
    Cpu,
    Event,
    Pet,
}

/// Identifier in the settings, then name in French and in English.
pub const KINDS: [(Kind, &str, &str, &str); 7] = [
    (Kind::Time, "time", "Heure", "Time"),
    (Kind::Date, "date", "Date", "Date"),
    (Kind::Weather, "weather", "Météo", "Weather"),
    (Kind::Battery, "battery", "Batterie", "Battery"),
    (Kind::Cpu, "cpu", "Processeur", "Processor"),
    (
        Kind::Event,
        "event",
        "Événement en cours ou prochain",
        "Current or next event",
    ),
    (Kind::Pet, "pet", "Petit animal", "Little pet"),
];

impl Kind {
    pub fn id(self) -> &'static str {
        KINDS.iter().find(|k| k.0 == self).map_or("time", |k| k.1)
    }

    pub fn from_id(id: &str) -> Option<Kind> {
        KINDS.iter().find(|k| k.1 == id).map(|k| k.0)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Shown {
    Text(String),
    /// Its moment in `pet`.
    Pet(u32),
}

impl Shown {
    /// Width of the closed island that holds it.
    pub fn width(&self) -> f32 {
        match self {
            Shown::Text(t) => (t.chars().count() as f32 * 8.0 + 36.0).clamp(92.0, 210.0),
            Shown::Pet(_) => 92.0,
        }
    }
}

/// Two places for the number: the island must not change size with each reading.
fn cpu_text(percent: f32) -> String {
    let n = percent.round() as u32;
    let pad = if n < 10 { "\u{2007}" } else { "" };
    format!("CPU {pad}{n} %")
}

/// Points of the pet, `#` for its colour and `+` for its collar. It looks to the right.
pub type Sprite = [&'static str; 9];
/// Side of a point of the pet.
pub const POINT: f32 = 2.0;

const HEAD: [&str; 6] = [
    ".........#...#",
    "#........#####",
    "##.......#.#.#",
    ".#.......#####",
    ".##########++.",
    "..##########..",
];
const BLINK: &str = "##.......#####";
const BODY: &str = "..##########..";
const STAND: [&str; 2] = ["..##.....##...", "..##.....##..."];
const STEP: [&str; 2] = ["..##.....##...", ".##.......##.."];

/// Where the pet is at a moment, in points from the centre, whether it looks to the left, and its
/// picture. Two moments a second: it sits, walks to one side, sits, and comes back.
pub fn pet(moment: u32) -> (i32, bool, Sprite) {
    const SIT: u32 = 10;
    const WALK: u32 = 12;
    const HALF: u32 = SIT + WALK;
    let at = moment % (2 * HALF);
    let (left, at) = (at >= HALF, at % HALF);
    let steps = at.saturating_sub(SIT - 1) as i32;
    let x = steps - WALK as i32 / 2;
    let legs = if steps % 2 == 1 { STEP } else { STAND };
    let mut face = HEAD;
    if at == 4 {
        face[2] = BLINK;
    }
    let [a, b, c, d, e, f] = face;
    let sprite = [a, b, c, d, e, f, BODY, legs[0], legs[1]];
    (if left { -x } else { x }, left, sprite)
}

#[cfg(windows)]
pub use win::{Rest, Sky};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::levels::Battery;
    use crate::panel::Waker;
    use crate::widgets::online::{Place, Weather, coordinates, sky_of};
    use crate::widgets::processors;
    use crate::widgets::worker::{Answer, Ask, Worker};
    use crate::{logic, perf, when};
    use std::time::{Duration, Instant};

    const CPU: Duration = Duration::from_secs(3);
    const PET: Duration = Duration::from_millis(500);
    /// As the weather widget.
    const WEATHER: Duration = Duration::from_secs(30 * 60);

    /// Asks a server only for the weather, once the user gave a city.
    #[derive(Default)]
    pub struct Sky {
        city: String,
        place: Option<Place>,
        worker: Option<Worker>,
        /// A question waits for its reply.
        asked: bool,
        /// When to ask next.
        due: Option<Instant>,
        /// No server knows this city.
        pub unknown: bool,
        pub weather: Option<Weather>,
    }

    impl Sky {
        pub fn new(city: &str) -> Sky {
            let city: String = city.trim().chars().take(100).collect();
            Sky {
                place: coordinates(&city),
                city,
                ..Default::default()
            }
        }

        pub fn city(&self) -> &str {
            &self.city
        }

        /// Asks when what is known is missing or old. The reply wakes the thread that calls this.
        pub fn ask(&mut self, french: bool) {
            let early = self.due.is_some_and(|d| Instant::now() < d);
            if self.city.is_empty() || self.asked || self.unknown || early {
                return;
            }
            let ask = match &self.place {
                Some(place) => Ask::Weather(place.clone()),
                None => Ask::Place {
                    city: self.city.clone(),
                    fr: french,
                },
            };
            let worker = self
                .worker
                .get_or_insert_with(|| Worker::new(Waker::here()));
            worker.ask(ask);
            self.asked = true;
        }

        /// True when there was a reply.
        pub fn hear(&mut self) -> bool {
            let replies = self.worker.as_ref().map_or(vec![], Worker::replies);
            let heard = !replies.is_empty();
            for (_, reply) in replies {
                self.asked = false;
                self.due = None;
                match reply {
                    Ok(Answer::Place(place)) => self.place = Some(place),
                    Ok(Answer::Weather(weather)) => {
                        self.weather = Some(weather);
                        self.due = Some(Instant::now() + WEATHER);
                    }
                    Ok(_) => self.unknown = true,
                    Err(wait) => self.due = Some(Instant::now() + wait),
                }
            }
            heard
        }
    }

    pub struct Rest {
        french: bool,
        kind: Kind,
        sky: Sky,
        /// Of the processors, and when they were read.
        load: Option<((u64, u64), Instant)>,
        percent: Option<f32>,
        moment: u32,
        /// When it changes by itself, for the processor and the pet.
        next: Option<Instant>,
        minute: String,
        shown: Shown,
    }

    impl Rest {
        pub fn new(french: bool) -> Rest {
            Rest {
                french,
                kind: Kind::Time,
                sky: Sky::default(),
                load: None,
                percent: None,
                moment: 0,
                next: None,
                minute: String::new(),
                shown: Shown::Text(String::new()),
            }
        }

        /// As the user chose. The same choice changes nothing.
        pub fn set(&mut self, kind: Kind, city: &str) {
            let sky = Sky::new(city);
            if (kind, sky.city()) == (self.kind, self.sky.city()) {
                return;
            }
            *self = Rest::new(self.french);
            self.kind = kind;
            self.sky = sky;
        }

        pub fn shown(&self) -> &Shown {
            &self.shown
        }

        /// Something it may show has changed: it is read again at the next `refresh`.
        pub fn stale(&mut self) {
            self.minute.clear();
        }

        /// When to call `refresh` again, sooner than the next minute. `still`: no animation.
        pub fn next(&self, still: bool) -> Option<Instant> {
            self.next.filter(|_| self.kind != Kind::Pet || !still)
        }

        /// To be called often, but only while it is seen. True when the picture changes.
        pub fn refresh(
            &mut self,
            time: &str,
            still: bool,
            battery: impl FnOnce() -> Option<Battery>,
            event: impl FnOnce() -> Option<String>,
        ) -> bool {
            let now = Instant::now();
            let due = self.next(still).is_some_and(|t| now >= t);
            if !self.sky.hear() && !due && self.minute == time {
                return false;
            }
            self.minute = time.into();
            let text = match self.kind {
                Kind::Time => None,
                Kind::Date => {
                    let day = |t: i64| (t + when::offset(t)).div_euclid(when::DAY);
                    let today = day(when::now());
                    // Seen from another day, it is not called "today".
                    Some(when::day_name(today, today - 2, self.french))
                }
                Kind::Weather => {
                    self.sky.ask(self.french);
                    let unknown = if self.french {
                        "Ville inconnue"
                    } else {
                        "Unknown city"
                    };
                    let known = self.sky.weather.as_ref().map(|w| {
                        let (picture, _) = sky_of(w.code, w.day, self.french);
                        // `+ 0.0`: never "-0".
                        format!("{picture} {:.0}°", w.degrees.round() + 0.0)
                    });
                    known.or(self.sky.unknown.then(|| unknown.into()))
                }
                Kind::Battery => battery().map(|b| {
                    let plug = if b.plugged { "⚡ " } else { "" };
                    format!("{plug}{} %", b.percent)
                }),
                Kind::Cpu => {
                    if self.next.is_none_or(|t| now >= t) {
                        self.next = Some(now + CPU);
                        let load = processors();
                        // After a pause, the average since then would mean nothing.
                        let before = self.load.take().filter(|l| now - l.1 < CPU * 3);
                        self.percent = before.zip(load).and_then(|(b, l)| perf::cpu_load(b.0, l));
                        self.load = load.map(|l| (l, now));
                    }
                    self.percent.map(cpu_text)
                }
                Kind::Event => event().map(|e| logic::one_line(&e)),
                Kind::Pet => {
                    if due {
                        self.moment = self.moment.wrapping_add(1);
                    }
                    if due || self.next.is_none() {
                        self.next = Some(now + PET);
                    }
                    None
                }
            };
            let shown = match (self.kind, text) {
                (Kind::Pet, _) => Shown::Pet(self.moment),
                (_, text) => Shown::Text(text.unwrap_or_else(|| time.into())),
            };
            let changed = shown != self.shown;
            self.shown = shown;
            changed
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pet_walks_without_a_jump() {
        let points = |s: Sprite| s.map(str::len);
        for moment in 0..100 {
            let ((x, _, sprite), (then, ..)) = (pet(moment), pet(moment + 1));
            assert!((x - then).abs() <= 1, "jumps at {moment}");
            assert_eq!(points(sprite), [14; 9]);
            // Inside the island, whichever way it looks.
            assert!((x.abs() as f32 + 7.0) * POINT < 46.0);
        }
        assert_ne!(pet(3).2, pet(4).2);
        assert_eq!((pet(0).0, pet(0).1), (-6, false));
        assert_eq!((pet(22).0, pet(22).1), (6, true));
    }

    #[test]
    fn the_island_is_as_wide_as_its_text() {
        let width = |t: &str| Shown::Text(t.into()).width();
        assert_eq!(width("12:34"), 92.0);
        assert_eq!(width(&cpu_text(3.0)), width(&cpu_text(42.4)));
        assert_eq!(width(&"é".repeat(120)), 210.0);
        assert!(width("mer. 28 déc.") > 92.0);
    }

    #[test]
    fn choices_read_back() {
        for (kind, id, ..) in KINDS {
            assert_eq!((Kind::from_id(id), kind.id()), (Some(kind), id));
        }
        assert_eq!(Kind::from_id("cat"), None);
    }
}
