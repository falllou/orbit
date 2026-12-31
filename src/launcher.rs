//! Six places for what the user opens often: an app, a folder or a link. Saved in
//! %APPDATA%\ilot\launcher.json. Nothing starts without a call to `open`, and never through a
//! command line: Windows gets the target alone, with no arguments.

use crate::json::{Json, object, parse_json};
use std::path::{Path, PathBuf};

pub const SLOTS: usize = 6;

/// Made only by `path`, `app` and `link`, which refuse anything else, also when the file is read.
#[derive(Clone, Debug, PartialEq)]
pub enum Target {
    /// A .exe, a .lnk or a folder.
    Path(PathBuf),
    /// The AppUserModelID of an app of the Start menu.
    App(String),
    /// An https address.
    Link(String),
}

impl Target {
    /// `None` for another type of file: a script would start its interpreter.
    pub fn path(path: PathBuf, is_folder: bool) -> Option<Target> {
        let known =
            |e: &std::ffi::OsStr| e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk");
        // Kept as text in the file. A Windows name that is not valid text is rare enough.
        let fine = path.is_absolute()
            && path.to_str().is_some_and(|p| !p.contains(char::is_control))
            && (is_folder || path.extension().is_some_and(known));
        fine.then_some(Target::Path(path))
    }

    pub fn app(id: &str) -> Option<Target> {
        let fine = !id.is_empty() && id.len() <= 512 && !id.contains(char::is_control);
        fine.then(|| Target::App(id.into()))
    }

    /// Takes what the user typed or pasted. `None` unless it is an https address.
    pub fn link(text: &str) -> Option<Target> {
        let text = text.trim();
        let rest = text.get(..8).filter(|s| s.eq_ignore_ascii_case("https://"));
        let rest = &text[rest?.len()..];
        let bad = |c: char| c.is_control() || c.is_whitespace() || "\"<>\\^`{|}".contains(c);
        let host = host(rest);
        let fine = !host.is_empty() && text.len() <= 2048 && !text.contains(bad);
        fine.then(|| Target::Link(text.into()))
    }

    /// Shown until the user gives another name.
    fn name(&self) -> String {
        match self {
            Target::Path(p) => {
                let app = p.extension().is_some_and(|e| {
                    e.eq_ignore_ascii_case("exe") || e.eq_ignore_ascii_case("lnk")
                });
                let name = if app { p.file_stem() } else { p.file_name() };
                name.unwrap_or(p.as_os_str()).to_string_lossy().into_owned()
            }
            Target::App(id) => id.clone(),
            Target::Link(l) => host(&l[8..]).trim_start_matches("www.").into(),
        }
    }
}

/// The site an address without its scheme really goes to: not what comes before an `@`.
pub(crate) fn host(rest: &str) -> &str {
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    authority.rsplit('@').next().unwrap_or("")
}

#[derive(Clone, Debug, PartialEq)]
pub struct Slot {
    pub target: Target,
    pub name: String,
}

impl Slot {
    /// Without a name, the slot takes the one of its target.
    pub fn new(target: Target, name: Option<&str>) -> Slot {
        let name = name.map(str::trim).filter(|n| !n.is_empty());
        Slot {
            name: name.map_or_else(|| target.name(), |n| n.chars().take(100).collect()),
            target,
        }
    }
}

type Slots = [Option<Slot>; SLOTS];

/// A place that is damaged in the file is empty, the others stay.
fn read(file: &[u8]) -> Slots {
    let json = parse_json(file).unwrap_or(Json::Null);
    let mut slots = Slots::default();
    for (slot, item) in slots.iter_mut().zip(json.list("slots")) {
        let target = if let Some(p) = item.str("file") {
            Target::path(p.into(), false)
        } else if let Some(p) = item.str("folder") {
            Target::path(p.into(), true)
        } else if let Some(id) = item.str("app") {
            Target::app(id)
        } else {
            item.str("link").and_then(Target::link)
        };
        *slot = target.map(|t| Slot::new(t, item.str("name")));
    }
    slots
}

fn write(slots: &Slots) -> String {
    let item = |slot: &Option<Slot>| {
        let Some(slot) = slot else { return Json::Null };
        let (kind, value) = match &slot.target {
            // A folder may be called `x.exe`: opening it is harmless either way.
            Target::Path(p) => match Target::path(p.clone(), false) {
                Some(_) => ("file", p.to_str().unwrap_or("")),
                None => ("folder", p.to_str().unwrap_or("")),
            },
            Target::App(id) => ("app", id.as_str()),
            Target::Link(l) => ("link", l.as_str()),
        };
        object([(kind, value.into()), ("name", slot.name.as_str().into())])
    };
    object([("slots", Json::Array(slots.iter().map(item).collect()))]).to_string()
}

/// What `open` gives to Windows for a path or an app.
pub fn shell_name(target: &Target) -> Option<PathBuf> {
    match target {
        Target::Path(p) => Some(p.clone()),
        Target::App(id) => Some(Path::new(&format!(r"shell:AppsFolder\{id}")).into()),
        Target::Link(_) => None,
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::{picture, store};
    use std::sync::Mutex;
    use windows::Win32::Foundation::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::UI::Shell::Common::{COMDLG_FILTERSPEC, ITEMIDLIST};
    use windows::Win32::UI::Shell::*;
    use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
    use windows::core::{HSTRING, PCWSTR, PWSTR, Result, w};

    pub struct Launcher {
        slots: Mutex<Slots>,
    }

    impl Launcher {
        pub fn load() -> Launcher {
            let file = store::path("launcher.json").and_then(|p| std::fs::read(p).ok());
            Launcher {
                slots: Mutex::new(read(&file.unwrap_or_default())),
            }
        }

        pub fn slots(&self) -> [Option<Slot>; SLOTS] {
            self.slots.lock().unwrap().clone()
        }

        /// `None` empties the place. Does nothing for a place that does not exist. On error the
        /// change still holds until the app ends.
        pub fn set(&self, i: usize, slot: Option<Slot>) -> std::io::Result<()> {
            let text = {
                let mut slots = self.slots.lock().unwrap();
                let Some(place) = slots.get_mut(i) else {
                    return Ok(());
                };
                *place = slot;
                write(&slots)
            };
            let path = store::path("launcher.json");
            let path = path.ok_or_else(|| std::io::Error::other("no APPDATA"))?;
            store::replace_file(&path, text.as_bytes())
        }

        /// Only for a click or a shortcut of the user. `done` runs on a thread that then ends. An
        /// empty place does nothing, and gives no result.
        pub fn open(&self, i: usize, done: impl FnOnce(Result<()>) + Send + 'static) {
            if let Some(Some(slot)) = self.slots().into_iter().nth(i) {
                on_shell_thread(move || done(open(&slot.target)));
            }
        }
    }

    /// The shell can be slow, and wants a single-threaded apartment.
    pub fn on_shell_thread(work: impl FnOnce() + Send + 'static) {
        std::thread::spawn(|| unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_ok() {
                work();
                CoUninitialize();
            }
        });
    }

    fn open(target: &Target) -> Result<()> {
        start(target, "", "")
    }

    /// `verb` is empty, or `runas` to have Windows ask for the administrator. `arguments` never
    /// come from outside as they are: see `taskbar::apps::profile`.
    pub fn start(target: &Target, verb: &str, arguments: &str) -> Result<()> {
        let (verb, arguments) = (HSTRING::from(verb), HSTRING::from(arguments));
        let mut info = SHELLEXECUTEINFOW {
            cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
            // The thread ends right after the call. Errors come back instead of a Windows message.
            fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
            nShow: SW_SHOWNORMAL.0,
            ..Default::default()
        };
        if !verb.is_empty() {
            info.lpVerb = PCWSTR(verb.as_ptr());
        }
        if !arguments.is_empty() {
            info.lpParameters = PCWSTR(arguments.as_ptr());
        }
        if let Target::Link(link) = target {
            let link = HSTRING::from(link);
            info.lpFile = PCWSTR(link.as_ptr());
            return unsafe { ShellExecuteExW(&mut info) };
        }
        if let Target::Path(p) = target
            && Target::path(p.clone(), p.is_dir()).is_none()
        {
            // The folder is gone, and a file that must not run took its name.
            return Err(ERROR_FILE_NOT_FOUND.to_hresult().into());
        }
        let name = HSTRING::from(shell_name(target).unwrap_or_default().as_path());
        // Apps expect to start from their own folder. A shortcut says where by itself.
        let folder = match target {
            Target::Path(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) => {
                p.parent().map(HSTRING::from).unwrap_or_default()
            }
            _ => HSTRING::new(),
        };
        let mut id: *mut ITEMIDLIST = std::ptr::null_mut();
        unsafe {
            // An item, not a text to interpret: exactly this file or this app, or an error.
            SHParseDisplayName(&name, None, &mut id, 0, None)?;
            info.fMask |= SEE_MASK_IDLIST;
            info.lpIDList = id.cast();
            if !folder.is_empty() {
                info.lpDirectory = PCWSTR(folder.as_ptr());
            }
            let result = ShellExecuteExW(&mut info);
            ILFree(Some(id));
            match result {
                // The user said no to the administrator prompt: nothing to report.
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => Ok(()),
                result => result,
            }
        }
    }

    /// Asks for a .exe, a .lnk or a folder in the dialog of Windows. `done` gets `None` when the
    /// user gives up, and runs on a thread that then ends.
    pub fn browse(folder: bool, french: bool, done: impl FnOnce(Option<Slot>) + Send + 'static) {
        let what = if folder { Pick::Folder } else { Pick::App };
        pick(what, french, move |path| {
            done(
                path.and_then(|p| Target::path(p, folder))
                    .map(|t| Slot::new(t, None)),
            );
        });
    }

    #[derive(Clone, Copy, PartialEq)]
    pub enum Pick {
        App,
        Folder,
        Video,
    }

    /// The Windows dialog, on a thread of its own.
    pub fn pick(what: Pick, french: bool, done: impl FnOnce(Option<PathBuf>) + Send + 'static) {
        on_shell_thread(move || {
            done(ask(what, french).unwrap_or_else(|e| {
                crate::log(&format!("launcher: no dialog: {e}"));
                None
            }));
        });
    }

    fn ask(what: Pick, french: bool) -> Result<Option<PathBuf>> {
        unsafe {
            let dialog: IFileOpenDialog =
                CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
            // Keeps a shortcut as it is, with its icon and its options.
            let mut options = dialog.GetOptions()?
                | FOS_NODEREFERENCELINKS
                | FOS_FORCEFILESYSTEM
                | FOS_NOCHANGEDIR;
            let title = match (what, french) {
                (Pick::Folder, true) => w!("Choisir un dossier"),
                (Pick::Folder, false) => w!("Choose a folder"),
                (Pick::Video, true) => w!("Choisir une vidéo"),
                (Pick::Video, false) => w!("Choose a video"),
                (Pick::App, true) => w!("Choisir une application"),
                (Pick::App, false) => w!("Choose an app"),
            };
            let videos = HSTRING::from(crate::wallpaper::TYPES.map(|t| format!("*.{t}")).join(";"));
            let (name, kinds) = match what {
                Pick::Video => (
                    if french { w!("Vidéos") } else { w!("Videos") },
                    PCWSTR(videos.as_ptr()),
                ),
                _ => (w!("Applications"), w!("*.exe;*.lnk")),
            };
            if what == Pick::Folder {
                options |= FOS_PICKFOLDERS;
            } else {
                dialog.SetFileTypes(&[COMDLG_FILTERSPEC {
                    pszName: name,
                    pszSpec: kinds,
                }])?;
            }
            dialog.SetOptions(options)?;
            dialog.SetTitle(title)?;
            match dialog.Show(None) {
                Err(e) if e.code() == ERROR_CANCELLED.to_hresult() => return Ok(None),
                other => other?,
            }
            let name = take(dialog.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?);
            Ok(Some(name.into()))
        }
    }

    /// Copies a text that Windows allocated, and frees it.
    unsafe fn take(text: PWSTR) -> String {
        unsafe {
            let copy = text.to_string().unwrap_or_default();
            CoTaskMemFree(Some(text.0 as _));
            copy
        }
    }

    /// The apps of the Start menu by name, those of the Store included. Their icons come once in a
    /// place. `done` runs on a thread that then ends.
    pub fn list_apps(done: impl FnOnce(Result<Vec<Slot>>) + Send + 'static) {
        on_shell_thread(move || done(apps()));
    }

    fn apps() -> Result<Vec<Slot>> {
        let mut apps = Vec::new();
        unsafe {
            let folder: IShellItem =
                SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut item = [None];
                let _ = items.Next(&mut item, None);
                let [Some(item)] = item else { break };
                // In this folder, the parsing name of an app is its AppUserModelID.
                let id = item
                    .GetDisplayName(SIGDN_PARENTRELATIVEPARSING)
                    .map(|t| take(t));
                let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).map(|t| take(t));
                if let (Ok(id), Ok(name)) = (id, name)
                    && let Some(target) = Target::app(&id)
                {
                    apps.push(Slot::new(target, Some(&name)));
                }
            }
        }
        apps.sort_by_cached_key(|a| a.name.to_lowercase());
        Ok(apps)
    }

    /// `--probe-launcher`: counts the apps found and the icons read. Starts nothing, saves
    /// nothing, and logs no name.
    pub fn probe() -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        let start = std::time::Instant::now();
        let apps = apps()?;
        let ms = start.elapsed().as_millis();
        let icons = apps.iter().take(20).filter(|a| {
            shell_name(&a.target).is_some_and(|n| picture::of_item(&n, 64, true).is_ok())
        });
        crate::log(&format!(
            "launcher: {} apps in {ms} ms, icons for {} of the first 20",
            apps.len(),
            icons.count()
        ));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn root(rest: &str) -> PathBuf {
        PathBuf::from(if cfg!(windows) { r"C:\" } else { "/" }).join(rest)
    }

    #[test]
    fn only_apps_shortcuts_and_folders_are_paths() {
        for name in ["a.exe", "A B.EXE", "x.y.lnk"] {
            assert!(Target::path(root(name), false).is_some(), "{name}");
        }
        for name in [
            "a.bat",
            "a.cmd",
            "a.ps1",
            "a.js",
            "a.exe.txt",
            "a",
            "a.url",
            "a\n.exe",
        ] {
            assert_eq!(Target::path(root(name), false), None, "{name}");
        }
        assert!(Target::path(root("v1.2"), true).is_some());
        assert_eq!(Target::path("a.exe".into(), false), None, "relative");
        assert_eq!(Target::path("".into(), true), None);
    }

    #[test]
    fn only_https_links() {
        for text in ["https://a.fr", " HTTPS://a.fr/x?y=1#z \n", "https://é.fr/"] {
            assert!(Target::link(text).is_some(), "{text}");
        }
        for text in [
            "",
            "https://",
            "https:///x",
            "http://a.fr",
            "file:///c:/a.exe",
            "ms-settings:",
            "https://a.fr/ b",
            "https://a.fr/\"x",
            "https:/é",
            "https://u@",
            "javascript:1",
        ] {
            assert_eq!(Target::link(text), None, "{text}");
        }
        let long = format!("https://a.fr/{}", "x".repeat(3000));
        assert_eq!(Target::link(&long), None);
    }

    #[test]
    fn names() {
        let name = |t: Option<Target>| Slot::new(t.unwrap(), Some(" ")).name;
        assert_eq!(name(Target::path(root("My App.lnk"), false)), "My App");
        assert_eq!(name(Target::path(root("v1.2"), true)), "v1.2");
        assert_eq!(name(Target::link("https://www.a.fr:81/x")), "a.fr:81");
        assert_eq!(name(Target::link("https://bank.fr@evil.fr/")), "evil.fr");
        assert_eq!(
            Slot::new(Target::app("x!App").unwrap(), Some("X")).name,
            "X"
        );
    }

    #[test]
    fn slots_read_back_and_damaged_ones_are_empty() {
        let mut slots = Slots::default();
        slots[0] = Target::path(root("é \"q\".exe"), false).map(|t| Slot::new(t, None));
        slots[2] = Target::path(root("docs"), true).map(|t| Slot::new(t, Some("Docs")));
        slots[3] = Target::app(r"{6D809377}\7-Zip\7zFM.exe").map(|t| Slot::new(t, None));
        slots[5] = Target::link("https://a.fr/").map(|t| Slot::new(t, None));
        assert_eq!(read(write(&slots).as_bytes()), slots);

        let bad = br#"{"slots":[{"file":"evil.bat"},{"link":"file:///x"},7,{"app":""},{"app":"ok"},
            null,{"app":"seventh"}]}"#;
        let slots = read(bad);
        assert_eq!(slots.iter().filter(|s| s.is_some()).count(), 1);
        assert_eq!(slots[4].as_ref().unwrap().name, "ok");
        assert_eq!(read(b"nonsense"), Slots::default());
    }
}
