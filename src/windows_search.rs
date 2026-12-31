//! Turns off the search window of Windows (`SearchHost.exe` and its web pages, about 130 MB),
//! as `windows_start` does for the Start menu. The index of files stays. The search comes back when
//! the island ends or crashes with its taskbar on. The choice is kept, and done again when the
//! island starts.

use crate::json::{Json, object, parse_json};
use crate::windows_start::{SEARCH, allow};
use std::sync::Mutex;

const FILE: &str = "windows-search.json";

/// One question of Windows at a time.
static ASKING: Mutex<()> = Mutex::new(());

fn chosen() -> Option<bool> {
    let file = std::fs::read(crate::store::path(FILE)?).ok()?;
    parse_json(&file)?.bool("off")
}

fn keep(off: bool) {
    let text = object([("off", Json::Bool(off))]).to_string();
    let path = crate::store::path(FILE).ok_or(std::io::ErrorKind::NotFound.into());
    if let Err(e) = path.and_then(|p| crate::store::replace_file(&p, text.as_bytes())) {
        crate::log(&format!("search of Windows, choice not saved: {e}"));
    }
}

/// What the switch shows. `None`: nothing to turn off here.
pub fn is_off() -> Option<bool> {
    SEARCH.blocked().map(|b| b || chosen() == Some(true))
}

/// Blocks while Windows asks for the administrator, the first time only. Says if it is as wanted
/// in the end.
pub fn set(off: bool) -> bool {
    let Ok(_one) = ASKING.try_lock() else {
        return true;
    };
    // Already off, the tasks are still needed to bring it back.
    if (off || SEARCH.blocked() == Some(true)) && allow() {
        if off {
            SEARCH.turn_off();
        } else {
            SEARCH.bring_back();
        }
    }
    let done = SEARCH.blocked() == Some(off);
    if done {
        keep(off);
    }
    done
}

/// By the guard of the taskbar, which brought it back when the last island ended.
pub fn turn_off_again() {
    if chosen() == Some(true) {
        SEARCH.turn_off();
    }
}

/// When the island starts.
pub fn follow() {
    if SEARCH.blocked() == Some(true) && chosen().is_none() {
        // Done by hand before this setting was there.
        keep(true);
    }
    if chosen() == Some(true) && SEARCH.blocked().is_some() {
        std::thread::spawn(|| set(true));
    }
}

/// `--probe-windows-search`: only looks.
pub fn probe() {
    crate::log(&format!(
        "search of Windows: blocked {:?}, chosen {:?}",
        SEARCH.blocked(),
        chosen()
    ));
}
