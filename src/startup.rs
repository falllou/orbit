//! Starts the island with the session, through the list of Windows that its Task Manager shows.

use crate::settings::{Kind, Page, Row, Section};
use windows::Win32::System::Registry::*;
use windows::core::{PCWSTR, w};

pub const ID: &str = "startup.on";
const LIST: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Run");
/// Where Windows notes that the user turned a program of the list off.
const APPROVED: PCWSTR =
    w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\StartupApproved\\Run");
const NAME: PCWSTR = w!("ORBIT");
/// The name of the app until 0.6.0.
const FORMER: PCWSTR = w!("Ilot");

/// This program, as the list has to hold it.
fn command() -> Option<Vec<u16>> {
    let path = std::env::current_exe().ok()?;
    let quoted = format!("\"{}\"\0", path.to_str()?);
    Some(quoted.encode_utf16().collect())
}

/// Also `false` when the list holds the program at another place.
fn is_on() -> bool {
    let mut held = [0u16; 1024];
    let mut size = size_of_val(&held) as u32;
    let data = Some(held.as_mut_ptr().cast());
    let read = unsafe {
        RegGetValueW(
            HKEY_CURRENT_USER,
            LIST,
            NAME,
            RRF_RT_REG_SZ,
            None,
            data,
            Some(&mut size),
        )
    };
    read.is_ok() && command().is_some_and(|c| held.starts_with(&c))
}

/// The very first time on this PC, turns this on. Later the choice made in the settings stays:
/// the folder of the app is there.
pub fn first_time() {
    let Some(folder) = crate::store::path("").filter(|f| !f.exists()) else {
        return;
    };
    if std::fs::create_dir_all(folder).is_ok() && !set(true) {
        crate::log("start with Windows: refused");
    }
}

/// The list keeps naming the version that turned this on: another one takes its place.
pub fn follow() {
    follow_former();
    let flags = RRF_RT_REG_SZ;
    let held = unsafe { RegGetValueW(HKEY_CURRENT_USER, LIST, NAME, flags, None, None, None) };
    if held.is_ok() && !is_on() && !set(true) {
        crate::log("start with Windows: still the previous version");
    }
}

/// The choice made for Ilot becomes ours, also when it was made in the Task Manager.
fn follow_former() {
    let flags = RRF_RT_REG_SZ;
    let held = unsafe { RegGetValueW(HKEY_CURRENT_USER, LIST, FORMER, flags, None, None, None) };
    if held.is_err() {
        return;
    }
    let mut state = [0u8; 64];
    let mut size = state.len() as u32;
    unsafe {
        let data = Some(state.as_mut_ptr().cast());
        let flags = RRF_RT_REG_BINARY;
        let key = HKEY_CURRENT_USER;
        if RegGetValueW(key, APPROVED, FORMER, flags, None, data, Some(&mut size)).is_ok() {
            let data = Some(state.as_ptr().cast());
            let _ = RegSetKeyValueW(key, APPROVED, NAME, REG_BINARY.0, data, size);
            let _ = RegDeleteKeyValueW(key, APPROVED, FORMER);
        }
        if set(true) {
            let _ = RegDeleteKeyValueW(key, LIST, FORMER);
        }
    }
}

/// `false` when Windows refuses.
pub fn set(on: bool) -> bool {
    if !on {
        return !is_on() || unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, LIST, NAME) }.is_ok();
    }
    let Some(command) = command() else {
        return false;
    };
    let size = size_of_val(&command[..]) as u32;
    let data = Some(command.as_ptr().cast());
    unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, LIST, NAME, REG_SZ.0, data, size) }.is_ok()
}

pub fn section(french: bool) -> Section {
    let say = |fr, en| if french { fr } else { en };
    let row = Row::new(
        ID,
        say("Démarrer avec Windows", "Start with Windows"),
        Kind::Switch(is_on()),
    )
    .help(say(
        "L'îlot est là dès que tu ouvres ta session.",
        "The island is there as soon as you sign in.",
    ));
    let title = say("Au démarrage", "At startup");
    Section::new(Page::General, title, vec![row])
}
