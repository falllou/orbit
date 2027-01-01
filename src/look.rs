//! Themes of the island: their colours, checked to keep every text readable.
//!
//! `render.rs` and `island.hlsl` paint a `Look`; nothing here calls Windows but `GlassWatch`.

use std::time::Duration;

/// Red, green and blue from 0 to 1, as stored in a picture.
pub type Rgb = [f32; 3];

/// Least contrast of a text with what is behind it (WCAG AA).
pub const READABLE: f32 = 4.5;
/// Least contrast of a bar or a dot.
const VISIBLE: f32 = 3.0;
/// The glass is mixed with this grey, by this much: the least that keeps white text readable over
/// a white window.
const TINT: (f32, f32) = (0.05, 0.66);
const CANDY: Rgb = rgb(0xffbfe0);
/// How much of white a snowflake adds.
const SNOW: f32 = 0.14;
/// Lightest wash behind the selected tab, as a part of the text colour.
const WASH: f32 = 0.2;
/// Of that wash: a card, and the one under the pointer.
pub const CARD: f32 = 0.5;
pub const OVER: f32 = 0.8;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Theme {
    Glass,
    #[default]
    Black,
    Graphite,
    PureBlack,
    PureWhite,
    Sand,
    Rose,
    Mint,
    Lavender,
    Metal,
    Christmas,
    Cherry,
    Peach,
    Candy,
    Nebula,
    Ocean,
    Forest,
    Ember,
}

/// Identifier in the settings, then name in French and in English.
pub const THEMES: [(Theme, &str, &str, &str); 18] = [
    (Theme::Glass, "glass", "Verre", "Glass"),
    (Theme::Black, "black", "Noir", "Black"),
    (Theme::Graphite, "graphite", "Graphite", "Graphite"),
    (Theme::PureBlack, "pure-black", "Noir pur", "Pure black"),
    (Theme::PureWhite, "pure-white", "Blanc pur", "Pure white"),
    (Theme::Sand, "sand", "Sable", "Sand"),
    (Theme::Rose, "rose", "Rose", "Rose"),
    (Theme::Mint, "mint", "Menthe", "Mint"),
    (Theme::Lavender, "lavender", "Lavande", "Lavender"),
    (Theme::Metal, "metal", "Métal liquide", "Liquid metal"),
    (Theme::Christmas, "christmas", "Noël", "Christmas"),
    (
        Theme::Cherry,
        "cherry",
        "Fleur de cerisier",
        "Cherry blossom",
    ),
    (Theme::Peach, "peach", "Pêche", "Peach"),
    (Theme::Candy, "candy", "Verre bonbon", "Candy glass"),
    (Theme::Nebula, "nebula", "Nébuleuse", "Nebula"),
    (Theme::Ocean, "ocean", "Océan", "Ocean"),
    (Theme::Forest, "forest", "Forêt", "Forest"),
    (Theme::Ember, "ember", "Braise", "Ember"),
];

impl Theme {
    pub fn id(self) -> &'static str {
        THEMES.iter().find(|t| t.0 == self).map_or("glass", |t| t.1)
    }

    pub fn from_id(id: &str) -> Option<Theme> {
        THEMES.iter().find(|t| t.1 == id).map(|t| t.0)
    }

    /// Shows the desktop behind it: it has to be read, thus the island left out of it.
    pub fn is_glass(self) -> bool {
        matches!(self, Theme::Glass | Theme::Candy)
    }
}

pub const fn rgb(hex: u32) -> Rgb {
    [
        (hex >> 16 & 0xff) as f32 / 255.0,
        (hex >> 8 & 0xff) as f32 / 255.0,
        (hex & 0xff) as f32 / 255.0,
    ]
}

/// Reads `#ff8800`.
pub fn parse_rgb(text: &str) -> Option<Rgb> {
    let hex = text.trim().strip_prefix('#')?;
    let digits = hex.len() == 6 && hex.bytes().all(|b| b.is_ascii_hexdigit());
    digits.then(|| u32::from_str_radix(hex, 16).ok().map(rgb))?
}

/// `top` seen over `below`.
fn over(below: Rgb, top: Rgb, alpha: f32) -> Rgb {
    std::array::from_fn(|i| below[i] + (top[i] - below[i]) * alpha)
}

/// Contrast ratio of two colours, from 1 to 21 (WCAG 2).
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let light = |c: Rgb| {
        let [r, g, b] = c.map(|v| {
            if v <= 0.04045 {
                v / 12.92
            } else {
                ((v + 0.055) / 1.055).powf(2.4)
            }
        });
        0.2126 * r + 0.7152 * g + 0.0722 * b
    };
    let (a, b) = (light(a), light(b));
    (a.max(b) + 0.05) / (a.min(b) + 0.05)
}

/// The least contrast of `c` with any of `grounds`.
fn worst(c: Rgb, grounds: &[Rgb]) -> f32 {
    grounds
        .iter()
        .map(|g| contrast(c, *g))
        .fold(f32::MAX, f32::min)
}

const WHITE: Rgb = [1.0; 3];
const PAPER: Rgb = rgb(0xf5f3ee);
const INK: Rgb = rgb(0x121214);

/// What the shader fills the shape with. The numbers are known to `island.hlsl`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fill {
    Plain = 0,
    Glass = 1,
    Metal = 2,
    Christmas = 3,
}

#[derive(Clone, Copy, Debug)]
pub struct Look {
    pub fill: Fill,
    /// Colours of the top and of the bottom, or the two ends of the metal.
    pub top: Rgb,
    pub bottom: Rgb,
    /// Part of the tint in the glass, or of white in the snow.
    pub mix: f32,
    /// Added along the outline, negative to darken it.
    pub rim: f32,
    /// Colour of the text.
    pub ink: Rgb,
    /// Lowest opacity of a text that has to be read.
    dim: f32,
    /// Opacity of the wash behind the selected tab, the strongest one under a text.
    pub wash: f32,
    /// Bars, marks and the selected tab, when the user chose a colour.
    pub accent: Option<Rgb>,
    /// Roundness of the corners, from 0 to 1.
    pub corners: f32,
    /// Factor on the speed of every animation.
    pub speed: f32,
    /// Windows asks for no animation.
    pub still: bool,
}

impl Look {
    pub fn new(theme: Theme, accent: Option<Rgb>) -> Look {
        let (fill, top, bottom, mix, rim) = match theme {
            Theme::Glass => (Fill::Glass, [TINT.0; 3], [TINT.0; 3], TINT.1, 0.0),
            // Its outline tells it from a black window; the pure one melts into the screen edge.
            Theme::Black => (Fill::Plain, rgb(0x0a0a0b), rgb(0x0a0a0b), 0.0, 0.1),
            Theme::PureBlack => (Fill::Plain, [0.0; 3], [0.0; 3], 0.0, 0.0),
            Theme::Graphite => (Fill::Plain, rgb(0x34363b), rgb(0x222327), 0.0, 0.1),
            Theme::PureWhite => (Fill::Plain, WHITE, WHITE, 0.0, -0.12),
            Theme::Sand => (Fill::Plain, rgb(0xf6ecdc), rgb(0xecdcc3), 0.0, -0.1),
            Theme::Rose => (Fill::Plain, rgb(0xfbe4e6), rgb(0xf3cfd5), 0.0, -0.1),
            Theme::Mint => (Fill::Plain, rgb(0xe0f3e8), rgb(0xc6e6d4), 0.0, -0.1),
            Theme::Lavender => (Fill::Plain, rgb(0xeae5f8), rgb(0xd7cdf0), 0.0, -0.1),
            Theme::Metal => (Fill::Metal, rgb(0xf4f6f9), rgb(0xa3a9b3), 0.0, 0.12),
            Theme::Christmas => (Fill::Christmas, rgb(0x0d3a2b), rgb(0x4a1020), SNOW, 0.08),
            Theme::Cherry => (Fill::Plain, rgb(0xffcfe0), rgb(0xf79fc0), 0.0, -0.1),
            Theme::Peach => (Fill::Plain, rgb(0xffdfc6), rgb(0xffbc96), 0.0, -0.1),
            Theme::Nebula => (Fill::Plain, rgb(0x1b1740), rgb(0x0f0c26), 0.0, 0.1),
            Theme::Ocean => (Fill::Plain, rgb(0x0c2c44), rgb(0x071b2c), 0.0, 0.1),
            Theme::Forest => (Fill::Plain, rgb(0x113324), rgb(0x091d14), 0.0, 0.1),
            Theme::Ember => (Fill::Plain, rgb(0x371b12), rgb(0x1e0e0a), 0.0, 0.1),
            // Light enough to keep dark text readable over a black window.
            Theme::Candy => (Fill::Glass, CANDY, CANDY, 0.72, 0.0),
        };
        let mut look = Look {
            fill,
            top,
            bottom,
            mix,
            rim,
            ink: if fill == Fill::Glass { WHITE } else { PAPER },
            dim: 1.0,
            wash: 0.0,
            accent: None,
            corners: 1.0,
            speed: 1.0,
            still: false,
        };
        let grounds = look.grounds();
        if worst(INK, &grounds) > worst(WHITE, &grounds) {
            look.ink = INK;
        }
        // A hair above the limit: the screen rounds each colour to one of 256 levels.
        let steps = (0..=100).map(|i| i as f32 / 100.0);
        let washed = |alpha: f32| grounds.map(|g| over(g, look.ink, alpha));
        let wash = (steps.clone().rev())
            .map(|p| p * WASH)
            .find(|a| worst(look.ink, &washed(*a)) >= READABLE * 1.02);
        look.wash = wash.unwrap_or(0.0);
        // Also on a card under the pointer.
        let all = [grounds, washed(look.wash * OVER)].concat();
        let seen = |alpha| {
            let each = all.iter().map(|g| contrast(over(*g, look.ink, alpha), *g));
            each.fold(f32::MAX, f32::min)
        };
        let dim = steps.clone().find(|a| seen(*a) >= READABLE * 1.02);
        look.dim = dim.unwrap_or(1.0);
        look.accent = accent.map(|c| look.visible(c));
        look
    }

    /// The colours that bound all those a text may have behind it.
    fn grounds(&self) -> [Rgb; 4] {
        match self.fill {
            // Over a black window, and over a white one.
            Fill::Glass => {
                let (dark, light) = (
                    over([0.0; 3], self.top, self.mix),
                    over(WHITE, self.top, self.mix),
                );
                [dark, light, dark, light]
            }
            _ => {
                let snow = |c| over(c, WHITE, self.mix);
                [self.top, self.bottom, snow(self.top), snow(self.bottom)]
            }
        }
    }

    /// Opacity of a text that wants to be at `alpha`: never too pale to read.
    pub fn text(&self, alpha: f32) -> f32 {
        alpha.max(self.dim)
    }

    /// A colour made for the black theme, on this one: as far between the ground and the text.
    pub fn turn(&self, c: Rgb) -> Rgb {
        let black = rgb(0x0a0a0b);
        let turn = |c: Rgb| {
            std::array::from_fn(|i| {
                let part = (c[i] - black[i]) / (PAPER[i] - black[i]);
                // What is meant as text stays readable.
                let part = if part > 0.5 { self.text(part) } else { part };
                (self.top[i] + (self.ink[i] - self.top[i]) * part).clamp(0.0, 1.0)
            })
        };
        if self.ink != INK {
            return turn(c);
        }
        // A pale theme swaps light and dark: without the opposite hue first, red would turn green.
        let sum = c.into_iter().fold(0.0, f32::max) + c.into_iter().fold(1.0, f32::min);
        let pale = turn(c.map(|v| sum - v));
        if contrast(c, black) < READABLE {
            return pale;
        }
        // A bright colour is too light there for a text, on a card at the top or at the bottom.
        let card = turn(rgb(0x262628));
        let cards = [card, over(card, self.bottom, 0.5)];
        (0..=20)
            .map(|i| over(pale, self.ink, i as f32 / 20.0))
            .find(|c| worst(*c, &cards) >= READABLE)
            .unwrap_or(self.ink)
    }

    /// `c`, moved towards the text colour as far as it takes to be seen on this theme.
    pub fn visible(&self, c: Rgb) -> Rgb {
        let grounds = self.grounds();
        (0..=20)
            .map(|i| over(c, self.ink, i as f32 / 20.0))
            .find(|c| worst(*c, &grounds) >= VISIBLE)
            .unwrap_or(self.ink)
    }

    /// `c` for a small text on a card, on a band of the same colour at `band`.
    pub fn label(&self, c: Rgb, band: f32) -> Rgb {
        let below = self.visible(c);
        let card = |g| over(g, self.ink, self.wash * OVER);
        let grounds = (self.grounds()).map(|g| over(card(g), below, band));
        (0..=20)
            .map(|i| over(c, self.ink, i as f32 / 20.0))
            .find(|c| worst(*c, &grounds) >= READABLE * 1.02)
            .unwrap_or(self.ink)
    }

    /// Part of the cover in the ground behind the music.
    pub fn tint(&self) -> f32 {
        match self.fill {
            // They move, and already use all the contrast the text can spare.
            Fill::Metal | Fill::Christmas => 0.0,
            // A dark window behind it already does.
            Fill::Glass if self.ink == INK => 0.0,
            _ if self.ink == INK => 0.25,
            _ => 0.9,
        }
    }

    /// Text colour on a surface of the colour `c`.
    pub fn on(c: Rgb) -> Rgb {
        // One of the two is always above 4.5.
        let black = [0.0; 3];
        if contrast(black, c) > contrast(WHITE, c) {
            black
        } else {
            WHITE
        }
    }

    /// Its texts are dark.
    pub fn pale(&self) -> bool {
        self.ink == INK
    }

    /// Time between two pictures while the island is open, `None` when nothing moves by itself.
    pub fn pace(&self) -> Option<Duration> {
        let moves = matches!(self.fill, Fill::Metal | Fill::Christmas);
        (moves && !self.still).then_some(Duration::from_millis(33))
    }
}

#[cfg(windows)]
pub use win::GlassWatch;

#[cfg(windows)]
mod win {
    use windows::Win32::System::Registry::*;
    use windows::core::w;

    /// Tells at the next start that the app died while it drew glass.
    ///
    /// The mark is a volatile registry key: Windows forgets it at the end of the session, so a
    /// shutdown never passes for a crash.
    // shortcut: an app ended from the task manager counts as a crash, tell them apart if it annoys
    pub struct GlassWatch {
        crashed: bool,
    }

    const KEY: windows::core::PCWSTR = w!("Software\\ilot-glass-in-use");

    impl GlassWatch {
        /// To be called once, before any drawing, and kept until the end of the app.
        pub fn start() -> GlassWatch {
            let gone = unsafe { RegDeleteKeyW(HKEY_CURRENT_USER, KEY) };
            GlassWatch {
                crashed: gone.is_ok(),
            }
        }

        /// The previous run crashed in glass: start in black.
        pub fn crashed(&self) -> bool {
            self.crashed
        }

        /// To be called at the start, and each time the theme changes.
        pub fn set(&self, glass: bool) {
            unsafe {
                if !glass {
                    let _ = RegDeleteKeyW(HKEY_CURRENT_USER, KEY);
                    return;
                }
                let mut key = HKEY::default();
                let made = RegCreateKeyExW(
                    HKEY_CURRENT_USER,
                    KEY,
                    None,
                    None,
                    REG_OPTION_VOLATILE,
                    KEY_WRITE,
                    None,
                    &mut key,
                    None,
                );
                if made.is_ok() {
                    let _ = RegCloseKey(key);
                }
            }
        }
    }

    impl Drop for GlassWatch {
        fn drop(&mut self) {
            self.set(false);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As the screen stores it.
    fn stored(c: Rgb) -> Rgb {
        c.map(|v| (v * 255.0).round() / 255.0)
    }

    #[test]
    fn every_text_is_readable_on_every_theme() {
        for (theme, id, ..) in THEMES {
            let look = Look::new(theme, None);
            for ground in look.grounds() {
                for alpha in [0.5, 0.7, 0.72, 0.8, 1.0] {
                    let c = stored(over(ground, look.ink, look.text(alpha)));
                    let ratio = contrast(c, stored(ground));
                    assert!(ratio >= READABLE, "{id} at {alpha}: {ratio}");
                }
                // The grey text and the cards of `panes`.
                let grey = look.turn(rgb(0xa8a7a3));
                assert!(contrast(grey, stored(ground)) >= READABLE, "{id}, grey");
                let card = look.turn(rgb(0x262628));
                assert!(contrast(grey, card) >= READABLE, "{id}, grey on a card");
                // The selected tab, and the line under the pointer.
                let washed = stored(over(ground, look.ink, look.wash));
                assert!(contrast(look.ink, washed) >= READABLE, "{id} washed");
                assert!(look.wash > 0.08, "{id}: the selected tab would not show");
            }
        }
    }

    #[test]
    fn colours_keep_their_hue_on_a_pale_theme() {
        for (theme, id, ..) in THEMES {
            let look = Look::new(theme, None);
            let card = look.turn(rgb(0x1c1c1e));
            for (name, c) in [("red", 0xff453a), ("green", 0x30d158), ("amber", 0xff9f0a)] {
                let c = look.turn(rgb(c));
                if name == "green" {
                    assert!(
                        c[1] > c[0] && c[1] > c[2],
                        "{id}, {name} {c:?} {:?}",
                        look.ink
                    );
                } else {
                    assert!(
                        c[0] > c[1] && c[0] > c[2],
                        "{id}, {name} {c:?} {:?}",
                        look.ink
                    );
                }
                if look.ink == INK {
                    assert!(
                        contrast(c, card) >= READABLE,
                        "{id}, {name} {c:?} {:?}",
                        look.ink
                    );
                }
            }
        }
    }

    #[test]
    fn a_coloured_label_is_readable_on_its_band() {
        for (theme, id, ..) in THEMES {
            let look = Look::new(theme, None);
            for hex in [0x30d158, 0x66a6ff, 0xff9e0a, 0xc780fa] {
                let (c, band) = (look.label(rgb(hex), 0.13), look.visible(rgb(hex)));
                for ground in look.grounds() {
                    let card = over(ground, look.ink, look.wash * OVER);
                    let ratio = contrast(stored(c), stored(over(card, band, 0.13)));
                    // The text colour itself is the most a theme can do.
                    assert!(
                        ratio >= READABLE || c == look.ink,
                        "{id} {hex:06x}: {ratio}"
                    );
                }
            }
        }
    }

    #[test]
    fn any_accent_shows_and_can_carry_text() {
        for (theme, id, ..) in THEMES {
            for hex in [0, 0xffffff, 0xff8800, 0x3366ff, 0x808080, 0xffff00] {
                let look = Look::new(theme, Some(rgb(hex)));
                let c = look.accent.unwrap();
                let ratio = worst(c, &look.grounds());
                assert!(ratio >= VISIBLE, "{id} {hex:06x}: {ratio}");
                assert!(contrast(Look::on(c), c) >= READABLE);
            }
        }
    }

    #[test]
    fn contrast_follows_the_standard() {
        assert!((contrast(WHITE, [0.0; 3]) - 21.0).abs() < 0.01);
        assert!((contrast(rgb(0x767676), WHITE) - 4.54).abs() < 0.01);
    }

    #[test]
    fn only_animated_themes_ask_for_pictures() {
        for (theme, ..) in THEMES {
            let mut look = Look::new(theme, None);
            let moves = matches!(theme, Theme::Metal | Theme::Christmas);
            assert_eq!(look.pace().is_some(), moves);
            look.still = true;
            assert_eq!(look.pace(), None);
        }
    }

    #[test]
    fn names_and_colours_read_back() {
        for (theme, id, ..) in THEMES {
            assert_eq!(Theme::from_id(id), Some(theme));
            assert_eq!(theme.id(), id);
            let glass = Look::new(theme, None).fill == Fill::Glass;
            assert_eq!(theme.is_glass(), glass, "{id}");
        }
        assert_eq!(parse_rgb(" #Ff8000 "), Some([1.0, 128.0 / 255.0, 0.0]));
        for bad in ["", "#", "ff8000", "#ff80", "#gg0000", "#+f8000", "#é0000"] {
            assert_eq!(parse_rgb(bad), None);
        }
    }
}
