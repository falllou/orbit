//! The looks of the big clock. The chosen one is kept in the text of its widget, which a clock has
//! no other use for: files of older versions have it empty and get the first look.

use super::t;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Style {
    Mono,
    Classic,
    Day,
    Stacked,
    Outline,
}

impl Style {
    /// The word is in the saved file: never change one.
    pub const ALL: [(Style, &'static str); 5] = [
        (Style::Mono, "mono"),
        (Style::Classic, "classic"),
        (Style::Day, "day"),
        (Style::Stacked, "stacked"),
        (Style::Outline, "outline"),
    ];

    pub fn name(self, fr: bool) -> &'static str {
        match self {
            Style::Mono => t(fr, "Chiffres mono", "Mono digits"),
            Style::Classic => t(fr, "Classique", "Classic"),
            Style::Day => t(fr, "Grande date", "Big date"),
            Style::Stacked => t(fr, "Mots empilés", "Stacked words"),
            Style::Outline => t(fr, "Contour", "Outline"),
        }
    }
}

/// Offered in the menu, before the choice of any other.
pub const COLORS: [(u32, &str, &str); 8] = [
    (0xffffff, "Blanc", "White"),
    (0xf0eee8, "Crème", "Cream"),
    (0xffd27a, "Miel", "Honey"),
    (0xff9e7d, "Corail", "Coral"),
    (0xf5a3c7, "Rose", "Pink"),
    (0xb9a5ff, "Lavande", "Lavender"),
    (0x9ed8b4, "Menthe", "Mint"),
    (0x141416, "Noir", "Black"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Look {
    pub style: Style,
    pub rgb: u32,
}

impl Look {
    /// Any text gives a look: what is not understood keeps its first value.
    pub fn read(text: &str) -> Look {
        let mut look = Look {
            style: Style::Mono,
            rgb: COLORS[0].0,
        };
        for word in text.split_whitespace() {
            if let Some((style, _)) = Style::ALL.iter().find(|s| s.1 == word) {
                look.style = *style;
            } else if let Some(hex) = word.strip_prefix('#')
                && let Ok(rgb) = u32::from_str_radix(hex, 16)
            {
                look.rgb = rgb & 0xffffff;
            }
        }
        look
    }

    pub fn write(self) -> String {
        let style = Style::ALL.iter().find(|s| s.0 == self.style);
        format!("{} #{:06x}", style.map_or("", |s| s.1), self.rgb)
    }
}

/// What the big clock shows. A bar only uses the value and the detail of its card.
#[derive(Clone, Debug, PartialEq)]
pub struct Face {
    pub look: Look,
    pub time: String,
    pub weekday: String,
    /// Day and month, in the order of the language.
    pub date: String,
    pub day: String,
    pub month: String,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_come_back() {
        for (style, _) in Style::ALL {
            let look = Look {
                style,
                rgb: 0x0a0b0c,
            };
            assert_eq!(Look::read(&look.write()), look);
        }
        let first = Look::read("");
        assert_eq!((first.style, first.rgb), (Style::Mono, 0xffffff));
        assert_eq!(Look::read("é #zz # mono- #fffffffff"), first);
        assert_eq!(Look::read("#ff112233 day").rgb, 0x112233);
    }
}
