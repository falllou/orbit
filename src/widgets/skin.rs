//! The colours of a card: its ground, its light edge, its gauges. Each kind has its own, and the
//! user may give another to a widget.

use super::{Kind, t};
use crate::look::{Rgb, contrast};

/// Colours as `0xrrggbb`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Skin {
    /// The ground, from the top to the bottom.
    pub top: u32,
    pub bottom: u32,
    /// The edge, the gauges and the marks go from one to the other.
    pub from: u32,
    pub to: u32,
    /// Texts that matter less.
    pub soft: u32,
}

const fn skin(top: u32, bottom: u32, from: u32, to: u32) -> Skin {
    Skin {
        top,
        bottom,
        from,
        to,
        soft: 0xc9c7cf,
    }
}

/// How much is seen of the ground, and of the light of `from` in its corner.
pub const SOLID: f32 = 0.95;
pub const LIGHT: f32 = 0.2;

impl Skin {
    /// Flat and grey: the only one in a bar.
    pub const PLAIN: Skin = Skin {
        soft: 0xb4b2ad,
        ..skin(0x28282a, 0x28282a, 0xd6d3cc, 0xd6d3cc)
    };

    /// The sky of a WMO weather code.
    pub fn sky(code: u32, day: bool) -> Skin {
        let (top, bottom, from, to) = match code {
            0 | 1 if day => (0x1f5a9f, 0x174381, 0xffdc7a, 0x8fd0ff),
            0 | 1 => (0x1d2558, 0x0c1033, 0xc3cdff, 0x7d8cff),
            2 if day => (0x235490, 0x1b4172, 0xffe3a0, 0x9fd2ff),
            95..=99 => (0x37325c, 0x181830, 0xffd76a, 0x9d8cff),
            71..=77 | 85 | 86 if day => (0x39516a, 0x2b3e54, 0xffffff, 0xb5dcff),
            51..=82 if day => (0x314b68, 0x1c2b42, 0x9fd8ff, 0x78b2ff),
            _ if day => (0x43546a, 0x2a3647, 0xe6eef8, 0x9db8d6),
            _ => (0x252f4a, 0x111728, 0xb9c6ea, 0x6f86c9),
        };
        Skin {
            soft: 0xe2e9f3,
            ..skin(top, bottom, from, to)
        }
    }

    /// Around a colour, such as the one of a cover: dark enough for the texts, whatever it is.
    pub fn around(tone: Rgb) -> Skin {
        let most = tone.into_iter().fold(0.01, f32::max);
        let bright = tone.map(|v| v / most);
        let word = |c: Rgb| c.iter().fold(0, |all, v| all << 8 | (v * 255.0) as u32);
        let mut top = bright.map(|v| 0.08 + v * 0.3);
        while contrast(top, [1.0; 3]) < 10.0 {
            top = top.map(|v| v * 0.95);
        }
        let paler = bright.map(|v| v + (1.0 - v) * 0.45);
        let mut to = bright.map(|v| v + (1.0 - v) * 0.2);
        while contrast(to, top) < 3.5 {
            to = to.map(|v| v + (1.0 - v) * 0.1);
        }
        skin(
            word(top),
            word(top.map(|v| v * 0.45)),
            word(paler),
            word(to),
        )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Tint {
    /// The one of its kind, or of what it shows.
    #[default]
    Own,
    Plain,
    Graphite,
    Blue,
    Violet,
    Rose,
    Ember,
    Green,
}

impl Tint {
    /// The word is in the saved file: never change one.
    pub const ALL: [(Tint, &'static str); 8] = [
        (Tint::Own, "own"),
        (Tint::Plain, "plain"),
        (Tint::Graphite, "graphite"),
        (Tint::Blue, "blue"),
        (Tint::Violet, "violet"),
        (Tint::Rose, "rose"),
        (Tint::Ember, "ember"),
        (Tint::Green, "green"),
    ];

    pub fn name(self, fr: bool) -> &'static str {
        match self {
            Tint::Own => t(fr, "Automatique", "Automatic"),
            Tint::Plain => t(fr, "Sombre uni", "Plain dark"),
            Tint::Graphite => t(fr, "Graphite", "Graphite"),
            Tint::Blue => t(fr, "Bleu", "Blue"),
            Tint::Violet => t(fr, "Violet", "Violet"),
            Tint::Rose => t(fr, "Rose", "Pink"),
            Tint::Ember => t(fr, "Braise", "Ember"),
            Tint::Green => t(fr, "Vert", "Green"),
        }
    }

    pub fn word(self) -> &'static str {
        Tint::ALL.iter().find(|a| a.0 == self).map_or("", |a| a.1)
    }

    /// What is not known, or missing in files of older versions, is the first one.
    pub fn read(word: Option<&str>) -> Tint {
        let known = Tint::ALL.iter().find(|a| Some(a.1) == word);
        known.map_or(Tint::Own, |a| a.0)
    }

    pub fn skin(self, kind: Kind) -> Skin {
        match self {
            Tint::Own => kind.tint().skin(kind),
            Tint::Plain => Skin::PLAIN,
            Tint::Graphite => skin(0x32343d, 0x17181d, 0xf3f1ec, 0x93a4b8),
            Tint::Blue => skin(0x183652, 0x0c1a2e, 0x4fdcff, 0x5b85ff),
            Tint::Violet => skin(0x33225a, 0x170f2d, 0xd08bff, 0x7a7dff),
            Tint::Rose => skin(0x4a1d45, 0x210d27, 0xff6fae, 0xffab7a),
            Tint::Ember => skin(0x47261b, 0x200f10, 0xffd27a, 0xff7d52),
            Tint::Green => skin(0x123f3a, 0x0a1e22, 0x3fe6a8, 0x9be87a),
        }
    }
}

impl Kind {
    fn tint(self) -> Tint {
        match self {
            Kind::Network
            | Kind::Pc
            | Kind::World
            | Kind::Weather
            | Kind::Scene
            | Kind::Wind
            | Kind::Cores
            | Kind::Ping
            | Kind::Site => Tint::Blue,
            Kind::Dial
            | Kind::Spectrum
            | Kind::Progress
            | Kind::Disk
            | Kind::ScreenTime
            | Kind::Sky
            | Kind::Moon
            | Kind::Gpu
            | Kind::ClaudePlan => Tint::Violet,
            Kind::Month
            | Kind::Agenda
            | Kind::Countdown
            | Kind::Cover
            | Kind::GameTime
            | Kind::Memory
            | Kind::Followers => Tint::Rose,
            Kind::Timer
            | Kind::Stopwatch
            | Kind::Note
            | Kind::Heat
            | Kind::Crypto
            | Kind::SunPath
            | Kind::Volume => Tint::Ember,
            Kind::Batteries
            | Kind::Tasks
            | Kind::Air
            | Kind::Performance
            | Kind::Currency
            | Kind::GitHub
            | Kind::Stocks => Tint::Green,
            Kind::Clock
            | Kind::Calculator
            | Kind::Text
            | Kind::Photos
            | Kind::Cube
            | Kind::Flip
            | Kind::Gif
            | Kind::Bin
            | Kind::CodexPlan => Tint::Graphite,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{READABLE, rgb};
    use crate::widgets::KINDS;

    #[test]
    fn texts_are_read_on_every_ground() {
        let mix = |below: Rgb, top: Rgb, a: f32| -> Rgb {
            std::array::from_fn(|i| below[i] + (top[i] - below[i]) * a)
        };
        let mut all: Vec<Skin> = KINDS
            .iter()
            .flat_map(|k| Tint::ALL.map(|a| a.0.skin(k.kind)))
            .collect();
        all.extend((0..100).flat_map(|code| [true, false].map(|day| Skin::sky(code, day))));
        let steps = [0.0, 0.3, 0.7, 1.0];
        for r in steps {
            all.extend(
                steps
                    .iter()
                    .flat_map(|g| steps.map(|b| Skin::around([r, *g, b]))),
            );
        }
        for skin in all {
            for ground in [skin.top, skin.bottom] {
                for wall in [[0.0; 3], [1.0; 3]] {
                    let seen = mix(wall, rgb(ground), SOLID);
                    let lit = mix(
                        seen,
                        rgb(skin.from),
                        if skin == Skin::PLAIN {
                            0.0
                        } else {
                            LIGHT * 0.5
                        },
                    );
                    // The light falls on the title; what is soft is further.
                    assert!(
                        contrast(rgb(0xf5f3ee), lit) >= READABLE,
                        "{skin:06x?} title"
                    );
                    assert!(
                        contrast(rgb(skin.soft), seen) >= READABLE,
                        "{skin:06x?} soft"
                    );
                    // Enough for a mark.
                    assert!(contrast(rgb(skin.from), seen) >= 3.0, "{skin:06x?} from");
                    assert!(contrast(rgb(skin.to), seen) >= 3.0, "{skin:06x?} to");
                }
            }
        }
    }

    #[test]
    fn tints_come_back() {
        for (tint, word) in Tint::ALL {
            assert_eq!(Tint::read(Some(word)), tint);
            assert_eq!(tint.word(), word);
        }
        assert_eq!(Tint::read(None), Tint::Own);
        assert_eq!(Tint::read(Some("?")), Tint::Own);
    }
}
