//! Makes the downloaded program an app of Windows: a fixed place, the Start menu, and the list
//! of installed apps. Everything is the user's own: no administrator is needed.

use crate::settings::{Kind, Page, Row, Section};
use crate::startup;
use crate::taskbar::{french, guard};
use std::io::Result;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{CloseHandle, LPARAM, WPARAM};
use windows::Win32::System::Com::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Threading::{
    CREATE_NO_WINDOW, OpenMutexW, SYNCHRONIZATION_SYNCHRONIZE,
};
use windows::Win32::UI::Shell::{IShellLinkW, ShellLink};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{HSTRING, Interface, PCWSTR, w};

const LISTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\ORBIT");
/// The app was called Ilot until 0.6.0.
const FORMER_LISTED: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Uninstall\\Ilot");
const UNINSTALL: &str = "--uninstall";
pub const ID: &str = "island.uninstall";
const PATIENCE: Duration = Duration::from_secs(15);

/// Where the app lives, as Windows advises for one without an administrator.
fn home() -> Option<PathBuf> {
    program("ORBIT\\orbit.exe")
}

fn former_home() -> Option<PathBuf> {
    program("Ilot\\ilot.exe")
}

fn program(name: &str) -> Option<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA")?;
    Some(Path::new(&local).join("Programs").join(name))
}

fn shortcut(name: &str) -> Option<PathBuf> {
    let roaming = std::env::var_os("APPDATA")?;
    let menu = Path::new(&roaming).join("Microsoft\\Windows\\Start Menu\\Programs");
    Some(menu.join(name))
}

/// Whether this program runs from the place of the app.
pub fn installed() -> bool {
    let (Ok(me), Some(home)) = (std::env::current_exe(), home()) else {
        return false;
    };
    home.canonicalize()
        .is_ok_and(|h| me.canonicalize().is_ok_and(|m| m == h))
}

fn ask(french_text: &str, english_text: &str, style: MESSAGEBOX_STYLE) -> MESSAGEBOX_RESULT {
    let text = if french() { french_text } else { english_text };
    unsafe {
        MessageBoxW(
            None,
            &HSTRING::from(text),
            w!("ORBIT"),
            style | MB_SETFOREGROUND,
        )
    }
}

/// Opened without argument from another place than its own, the program installs itself, or
/// updates the app, then starts it. `true` when there is nothing more to do here.
/// With any argument it runs where it is.
pub fn start() -> bool {
    if cfg!(debug_assertions) || std::env::args_os().len() > 1 {
        return false;
    }
    let (Ok(me), Some(home)) = (std::env::current_exe(), home()) else {
        return false;
    };
    if installed() {
        return false;
    }
    // An update was already agreed to, by opening the new version.
    let agreed = home.exists()
        || former_home().is_some_and(|h| h.exists())
        || IDOK
            == ask(
                "Installer ORBIT sur ce PC ?\n\nTu le retrouveras dans le menu Démarrer. Ensuite, tu pourras supprimer ce fichier.",
                "Install ORBIT on this PC?\n\nYou will find it in the Start menu. You can then delete this file.",
                MB_OKCANCEL | MB_ICONQUESTION,
            );
    if !agreed {
        return true;
    }
    let done = place(&me, &home).and_then(|()| Command::new(&home).spawn());
    if let Err(e) = done {
        crate::log(&format!("install: {e}"));
        // It still works from here.
        ask(
            "ORBIT n'a pas pu s'installer. Il démarre depuis ce fichier.",
            "ORBIT could not be installed. It starts from this file.",
            MB_ICONWARNING,
        );
        return false;
    }
    true
}

fn place(me: &Path, home: &Path) -> Result<()> {
    // Only the bytes: the mark of a download would make Windows ask again at each start.
    let bytes = std::fs::read(me)?;
    close_island();
    let end = Instant::now() + PATIENCE;
    while let Err(e) = crate::store::replace_file(home, &bytes) {
        // A helper of the island may still be ending.
        if Instant::now() > end {
            return Err(e);
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    for done in [add_shortcut(home), list(home, bytes.len())] {
        if let Err(e) = done {
            crate::log(&format!("install: {e}"));
        }
    }
    remove_former();
    Ok(())
}

/// What the installer of Ilot had put on this PC, its settings excepted: they are still ours.
fn remove_former() {
    if let Some(former) = former_home().filter(|f| f.exists()) {
        if let Err(e) = std::fs::remove_file(&former) {
            crate::log(&format!("install: former program: {e}"));
        }
        // The folder only goes when nothing else is in it.
        let _ = former.parent().map(std::fs::remove_dir);
    }
    if let Some(link) = shortcut("Ilot.lnk") {
        let _ = std::fs::remove_file(link);
    }
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, FORMER_LISTED) };
}

/// Asks the island, or Ilot whose window has the same class, to quit as its menu does, and waits until everything of Windows is back.
fn close_island() {
    let running = || unsafe {
        let found = OpenMutexW(
            SYNCHRONIZATION_SYNCHRONIZE,
            false,
            w!("Local\\ilot-single-instance"),
        );
        found.is_ok_and(|m| CloseHandle(m).is_ok())
    };
    let end = Instant::now() + PATIENCE;
    while running() && Instant::now() < end {
        if let Ok(window) = unsafe { FindWindowW(w!("ilot"), None) } {
            let _ = unsafe { PostMessageW(Some(window), WM_CLOSE, WPARAM(0), LPARAM(0)) };
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    guard::finished(PATIENCE);
}

fn add_shortcut(home: &Path) -> Result<()> {
    let Some(at) = shortcut("ORBIT.lnk") else {
        return Ok(());
    };
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.SetPath(&HSTRING::from(home))?;
        link.cast::<IPersistFile>()?
            .Save(&HSTRING::from(at.as_path()), true)?;
    }
    Ok(())
}

/// Tells Windows how to name and remove the app.
fn list(home: &Path, size: usize) -> Result<()> {
    let path = home.display();
    let texts = [
        (w!("DisplayName"), "ORBIT".to_string()),
        (w!("DisplayVersion"), env!("CARGO_PKG_VERSION").to_string()),
        (w!("DisplayIcon"), path.to_string()),
        (w!("UninstallString"), format!("\"{path}\" {UNINSTALL}")),
    ];
    let numbers = [
        (w!("EstimatedSize"), size as u32 / 1024),
        (w!("NoModify"), 1),
        (w!("NoRepair"), 1),
    ];
    let set = |name, kind: REG_VALUE_TYPE, data: *const _, size| unsafe {
        RegSetKeyValueW(HKEY_CURRENT_USER, LISTED, name, kind.0, Some(data), size).ok()
    };
    for (name, text) in texts {
        let text: Vec<u16> = text.encode_utf16().chain([0]).collect();
        set(
            name,
            REG_SZ,
            text.as_ptr().cast(),
            size_of_val(&text[..]) as u32,
        )?;
    }
    for (name, number) in numbers {
        set(name, REG_DWORD, (&raw const number).cast(), 4)?;
    }
    Ok(())
}

pub fn section(french: bool) -> Section {
    let say = |fr, en| if french { fr } else { en };
    let here = installed();
    let button = Kind::Button {
        label: say("Désinstaller", "Uninstall").into(),
        // The uninstaller asks by itself.
        confirm: false,
    };
    let help = if here {
        say(
            "Retire ORBIT de ce PC et remet ce qu'il a changé dans Windows. ORBIT demande d'abord s'il faut garder tes réglages.",
            "Removes ORBIT from this PC and puts back what it changed in Windows. ORBIT first asks whether to keep your settings.",
        )
    } else {
        say(
            "ORBIT tourne depuis un fichier, sans être installé.",
            "ORBIT runs from a file, without being installed.",
        )
    };
    let label = say("Désinstaller ORBIT", "Uninstall ORBIT");
    let row = Row::new(ID, label, button).help(help).when(here);
    let title = say("Zone de danger", "Danger zone");
    Section::new(Page::About, title, vec![row]).danger()
}

/// Another process: this one is closed by it. A second click does not open it twice.
pub fn open_uninstaller() -> Result<()> {
    static OPEN: Mutex<Option<Child>> = Mutex::new(None);
    let mut open = OPEN.lock().unwrap();
    if let Some(child) = &mut *open
        && child.try_wait()?.is_none()
    {
        return Ok(());
    }
    *open = Some(
        Command::new(std::env::current_exe()?)
            .arg(UNINSTALL)
            .spawn()?,
    );
    Ok(())
}

/// `orbit.exe --uninstall`, which the settings of Windows and those of ORBIT call.
pub fn command_line() -> Option<i32> {
    if std::env::args_os().nth(1)? != UNINSTALL {
        return None;
    }
    let answer = ask(
        "Désinstaller ORBIT. Effacer aussi tes réglages, tes widgets et l'historique des copies ?\n\nNon : ils seront là si tu réinstalles ORBIT.",
        "Uninstall ORBIT. Also erase your settings, your widgets and the history of copies?\n\nNo: they will be there if you install ORBIT again.",
        MB_YESNOCANCEL | MB_ICONQUESTION | MB_DEFBUTTON2,
    );
    if answer != IDYES && answer != IDNO {
        return Some(1);
    }
    close_island();
    startup::set(false);
    // Nothing else would give it back.
    if crate::windows_search::is_off() == Some(true) && !crate::windows_search::set(false) {
        ask(
            "La recherche de Windows reste coupée. Pour la remettre, réinstalle ORBIT et éteins « Couper la recherche de Windows » dans ses réglages.",
            "The search of Windows stays off. To have it back, install ORBIT again and turn off \"Turn off the search of Windows\" in its settings.",
            MB_ICONWARNING,
        );
    }
    crate::windows_start::forget();
    // Claude Code and Codex would call a program that is gone.
    let _ = crate::agents::connect(false);
    let _ = crate::agents::connect_codex(false);
    let _ = crate::agents::connect_limits(false);
    if let Some(link) = shortcut("ORBIT.lnk") {
        let _ = std::fs::remove_file(link);
    }
    if answer == IDYES
        && let Some(kept) = crate::store::path("")
    {
        let _ = std::fs::remove_dir_all(kept);
    }
    let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, LISTED) };
    ask(
        "ORBIT est désinstallé.",
        "ORBIT is uninstalled.",
        MB_ICONINFORMATION,
    );
    remove_program();
    Some(0)
}

/// A running program cannot delete itself: a command does it once this one ended.
fn remove_program() {
    let Some(home) = home() else {
        return;
    };
    let Some(folder) = home.parent() else {
        return;
    };
    // The folder only goes when nothing else is in it.
    let line = format!(
        "/D /C ping -n 3 127.0.0.1 >nul & del \"{}\" & rmdir \"{}\"",
        home.display(),
        folder.display()
    );
    let started = Command::new("cmd.exe")
        .raw_arg(line)
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW.0)
        .spawn();
    if let Err(e) = started {
        crate::log(&format!("uninstall: {e}"));
    }
}
