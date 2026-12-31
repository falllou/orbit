//! The choices of the Home tab: what each of its four squares shows, and its central button.
//! `panes.rs` draws them.

/// What a square shows. The last ones look into another tab.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Square {
    Date,
    Focus,
    Weather,
    Load,
    Music,
    Alerts,
    Agents,
    Day,
    Copies,
    Files,
}

/// Identifier in the settings, then name in French and in English.
pub const SQUARES: [(Square, &str, &str, &str); 10] = [
    (Square::Date, "date", "Date et semaine", "Date and week"),
    (Square::Focus, "focus", "Concentration", "Focus timer"),
    (Square::Weather, "weather", "Météo", "Weather"),
    (Square::Load, "load", "Charge du PC", "Load of the PC"),
    (Square::Music, "music", "Musique", "Music"),
    (Square::Alerts, "alerts", "Alertes", "Alerts"),
    (Square::Agents, "agents", "Agents", "Agents"),
    (Square::Day, "day", "Journée", "Day"),
    (Square::Copies, "copies", "Dernière copie", "Last copy"),
    (Square::Files, "files", "Fichiers", "Files"),
];

/// What the round button in the middle does.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Reminder,
    Alerts,
    Mic,
    Mute,
    Play,
    Focus,
    Quiet,
    Screenshot,
    Snip,
    Film,
    Color,
    Lock,
}

/// As `SQUARES`.
pub const BUTTONS: [(Button, &str, &str, &str); 12] = [
    (
        Button::Reminder,
        "reminder",
        "Nouveau rappel",
        "New reminder",
    ),
    (
        Button::Alerts,
        "alerts",
        "Voir les alertes",
        "Show the alerts",
    ),
    (Button::Mic, "mic", "Couper le micro", "Mute the microphone"),
    (Button::Mute, "mute", "Couper le son", "Mute the sound"),
    (Button::Play, "play", "Lecture ou pause", "Play or pause"),
    (
        Button::Focus,
        "focus",
        "Lancer la concentration",
        "Start the focus timer",
    ),
    (Button::Quiet, "quiet", "Ne pas déranger", "Do not disturb"),
    (
        Button::Screenshot,
        "screenshot",
        "Capture d'écran",
        "Screenshot",
    ),
    (Button::Snip, "snip", "Découpe d'écran", "Screen snip"),
    (Button::Film, "film", "Filmer l'écran", "Record the screen"),
    (Button::Color, "color", "Pipette", "Colour picker"),
    (Button::Lock, "lock", "Verrouiller le PC", "Lock the PC"),
];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Home {
    pub squares: [Square; 4],
    pub button: Button,
}

impl Default for Home {
    /// With the music within reach, since the island opens here.
    fn default() -> Home {
        Home {
            squares: [Square::Date, Square::Focus, Square::Weather, Square::Music],
            button: Button::Reminder,
        }
    }
}
