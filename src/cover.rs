//! What becomes of the island under the active app: full screen, and the rules of the user.

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Cover {
    /// As everywhere: whole, or a handle over a window.
    #[default]
    Usual,
    /// Whole, over any window.
    Whole,
    /// A thin line that lets the clicks through.
    Line,
    Hidden,
}

/// Is this program in a list such as `game.exe, obs64`?
fn listed(list: &str, app: &str) -> bool {
    let bare = |name: &str| {
        let name = name.trim().to_lowercase();
        name.strip_suffix(".exe").map(String::from).unwrap_or(name)
    };
    let app = bare(app);
    !app.is_empty() && list.split([',', ';']).any(|name| bare(name) == app)
}

/// `full`: an app has the whole screen. `line`: the user wants to keep a line then. `app` is the
/// program of the active window. In both lists, it hides the island.
pub fn choose(full: bool, line: bool, app: &str, shown: &str, hidden: &str) -> Cover {
    if listed(hidden, app) {
        Cover::Hidden
    } else if listed(shown, app) {
        Cover::Whole
    } else if !full {
        Cover::Usual
    } else if line {
        Cover::Line
    } else {
        Cover::Hidden
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rules_come_before_the_full_screen() {
        let choose = |full, line, app| choose(full, line, app, "VLC.exe, both", "game ;both,");
        assert_eq!(choose(false, false, "chrome"), Cover::Usual);
        assert_eq!(choose(true, false, "chrome"), Cover::Hidden);
        assert_eq!(choose(true, true, "chrome"), Cover::Line);
        assert_eq!(choose(true, false, "vlc"), Cover::Whole);
        assert_eq!(choose(false, false, "Game.exe"), Cover::Hidden);
        assert_eq!(choose(false, true, "both"), Cover::Hidden);
        // No known app, against the empty name after the last comma.
        assert_eq!(choose(false, true, ""), Cover::Usual);
        assert_eq!(choose(true, true, "vlc2"), Cover::Line);
    }
}
