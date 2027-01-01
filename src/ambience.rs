//! Ambiences: one choice that dresses the island, the bar with its panels and menus, the widgets
//! and the animated wallpaper. What the user chose for each of them is kept aside, and is back as
//! soon as there is no ambience.
//!
//! The one in use is the same for all threads: the island sets it, then tells the modules.

use crate::look::{Rgb, Theme, rgb};
use crate::wallpaper::Scene;
use crate::widgets::skin::Tint;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

#[derive(Debug, PartialEq)]
pub struct Ambience {
    /// In the settings: never change one.
    pub id: &'static str,
    french: &'static str,
    english: &'static str,
    /// Of the island and of the bar.
    pub theme: Theme,
    /// What is on or chosen, and the dot in the menus.
    pub accent: u32,
    /// Of the widgets.
    pub tint: Tint,
    pub scene: Scene,
    /// Of the drawing behind the icons.
    pub colour: &'static str,
}

const fn ambience(
    (id, french, english): (&'static str, &'static str, &'static str),
    theme: Theme,
    accent: u32,
    tint: Tint,
    scene: Scene,
    colour: &'static str,
) -> Ambience {
    Ambience {
        id,
        french,
        english,
        theme,
        accent,
        tint,
        scene,
        colour,
    }
}

pub static ALL: [Ambience; 6] = [
    ambience(
        ("nebula", "Nébuleuse", "Nebula"),
        Theme::Nebula,
        0xa79bff,
        Tint::Violet,
        Scene::Particles,
        "#8a7dff",
    ),
    ambience(
        ("ocean", "Océan", "Ocean"),
        Theme::Ocean,
        0x4fdcff,
        Tint::Blue,
        Scene::Waves,
        "#1a99cc",
    ),
    ambience(
        ("forest", "Forêt", "Forest"),
        Theme::Forest,
        0x5fe3a1,
        Tint::Green,
        Scene::Rain,
        "#4fb98a",
    ),
    ambience(
        ("ember", "Braise", "Ember"),
        Theme::Ember,
        0xffab5e,
        Tint::Ember,
        Scene::Particles,
        "#ff7d42",
    ),
    ambience(
        ("night-rain", "Pluie de nuit", "Night rain"),
        Theme::Black,
        0xc9d3e3,
        Tint::Graphite,
        Scene::Rain,
        "#8fa3bf",
    ),
    ambience(
        ("cherry", "Cerisier", "Cherry tree"),
        Theme::Cherry,
        0xff6fae,
        Tint::Rose,
        Scene::Particles,
        "#ff9ecb",
    ),
];

/// Its place in `ALL`, or one that does not exist.
static CURRENT: AtomicUsize = AtomicUsize::new(usize::MAX);
static SCENERY: AtomicBool = AtomicBool::new(false);

impl Ambience {
    pub fn from_id(id: &str) -> Option<&'static Ambience> {
        ALL.iter().find(|a| a.id == id)
    }

    pub fn name(&self, french: bool) -> &'static str {
        if french { self.french } else { self.english }
    }

    pub fn accent(&self) -> Rgb {
        rgb(self.accent)
    }
}

/// The one in use.
pub fn current() -> Option<&'static Ambience> {
    ALL.get(CURRENT.load(Ordering::Relaxed))
}

/// The one in use, if it also brings its wallpaper.
pub fn scenery() -> Option<&'static Ambience> {
    current().filter(|_| SCENERY.load(Ordering::Relaxed))
}

pub fn set(chosen: Option<&Ambience>, scenery: bool) {
    let place = ALL.iter().position(|a| Some(a) == chosen);
    CURRENT.store(place.unwrap_or(usize::MAX), Ordering::Relaxed);
    SCENERY.store(scenery, Ordering::Relaxed);
}

/// For the pictures of the probes: an ambience named after them is put on.
#[cfg(windows)]
pub fn from_command_line() {
    let named = std::env::args().skip(2).find_map(|a| Ambience::from_id(&a));
    set(named, named.is_some());
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::look::{Look, READABLE, contrast, parse_rgb};

    #[test]
    fn each_one_is_whole_and_readable() {
        for (i, a) in ALL.iter().enumerate() {
            assert_eq!(Ambience::from_id(a.id), Some(a));
            assert!(ALL[..i].iter().all(|b| b.id != a.id), "{}", a.id);
            assert!(parse_rgb(a.colour).is_some(), "{}", a.id);
            // The bar draws for the black theme, and `turn` dresses it.
            let look = Look::new(a.theme, None);
            let accent = look.turn(a.accent());
            for (name, ground) in [("bar", 0x0a0a0b), ("card", 0x1c1c1e), ("lit", 0x262628)] {
                let ratio = contrast(accent, look.turn(rgb(ground)));
                assert!(ratio >= READABLE, "{} accent on {name}: {ratio}", a.id);
            }
        }
    }

    #[test]
    fn nothing_changes_without_one() {
        // The only test that sets it: the others run at the same time.
        assert_eq!((current(), scenery()), (None, None));
        assert_eq!(Ambience::from_id(""), None);
    }
}
