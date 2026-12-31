//! What the bar asks of Windows about the windows of other apps, and what it tells them.

use super::apps::{Identity, Pin, Window, profile_in};
use crate::launcher::{self, Target};
use std::collections::HashMap;
use std::path::PathBuf;
use windows::Networking::Connectivity::{NetworkInformation, NetworkStatusChangedEventHandler};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::*;
use windows::Win32::Graphics::Dwm::{
    DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
};
use windows::Win32::Storage::EnhancedStorage::*;
use windows::Win32::Storage::Packaging::Appx::GetApplicationUserModelId;
use windows::Win32::System::Com::StructuredStorage::PropVariantToStringAlloc;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
use windows::Win32::System::LibraryLoader::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::PropertiesSystem::{IPropertyStore, SHGetPropertyStoreForWindow};
use windows::Win32::UI::Shell::{IShellDispatch4, IShellItem2, SHCreateItemFromParsingName, Shell};
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{BOOL, HSTRING, PCSTR, PCWSTR, PWSTR, Result, w};

pub fn handle(window: isize) -> HWND {
    HWND(window as *mut _)
}

/// The programs of the windows seen, which do not change.
#[derive(Default)]
pub struct Programs(HashMap<(isize, u32), Option<String>>);

/// The windows a taskbar shows, on the current virtual desktop.
pub fn windows(programs: &mut Programs) -> Vec<Window> {
    extern "system" fn each(window: HWND, list: LPARAM) -> BOOL {
        // SAFETY: the list below, for the time of the call.
        let list = unsafe { &mut *(list.0 as *mut Vec<HWND>) };
        list.push(window);
        true.into()
    }
    let mut all: Vec<HWND> = Vec::new();
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut all as isize)) };
    let mut kept = HashMap::new();
    let mut found = Vec::new();
    for window in all.into_iter().filter(|w| belongs(*w)) {
        let title = title(window);
        if title.is_empty() {
            continue;
        }
        let mut process = 0;
        unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
        let key = (window.0 as isize, process);
        let known = programs.0.remove(&key);
        let exe = known.unwrap_or_else(|| program(process, false));
        kept.insert(key, exe.clone());
        // A browser names its windows a moment after it opens them: read each time.
        let id = property(window, &PKEY_AppUserModel_ID).or_else(|| program(process, true));
        found.push(Window {
            handle: window.0 as isize,
            title,
            app: Identity { id, exe },
            minimized: unsafe { IsIconic(window) }.as_bool(),
        });
    }
    programs.0 = kept;
    found
}

fn belongs(window: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(window).as_bool() {
            return false;
        }
        let style = WINDOW_EX_STYLE(GetWindowLongW(window, GWL_EXSTYLE) as u32);
        let owned = GetWindow(window, GW_OWNER).is_ok_and(|o| !o.is_invalid());
        let aside = style.contains(WS_EX_TOOLWINDOW) || style.contains(WS_EX_NOACTIVATE);
        if !style.contains(WS_EX_APPWINDOW) && (owned || aside) {
            return false;
        }
        // On another virtual desktop, or an app of the Store that Windows keeps ready.
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(
            window,
            DWMWA_CLOAKED,
            (&raw mut cloaked).cast(),
            size_of::<u32>() as u32,
        );
        cloaked == 0
    }
}

pub fn title(window: HWND) -> String {
    // Does not wait for an app that hangs, unlike WM_GETTEXT.
    let mut text = [0; 256];
    let n = unsafe { GetWindowTextW(window, &mut text) }.max(0) as usize;
    crate::logic::one_line(&String::from_utf16_lossy(&text[..n]))
}

/// The path of a program, or the name Windows gives to an app of the Store.
pub fn program(process: u32, name: bool) -> Option<String> {
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, process).ok()?;
        let mut text = [0u16; 1024];
        let mut n = text.len() as u32;
        let out = PWSTR(text.as_mut_ptr());
        let found = if name {
            GetApplicationUserModelId(handle, &mut n, Some(out)) == ERROR_SUCCESS
        } else {
            QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, out, &mut n).is_ok()
        };
        let _ = CloseHandle(handle);
        let text = found.then(|| String::from_utf16_lossy(&text[..n as usize]))?;
        let text = text.trim_end_matches('\0');
        (!text.is_empty()).then(|| text.into())
    }
}

fn property(window: HWND, key: &PROPERTYKEY) -> Option<String> {
    unsafe {
        let store: IPropertyStore = SHGetPropertyStoreForWindow(window).ok()?;
        let value = store.GetValue(key).ok()?;
        if value.is_empty() {
            return None;
        }
        text_of(PropVariantToStringAlloc(&value).ok()?)
    }
}

/// Copies a text that Windows allocated, and frees it.
unsafe fn text_of(text: PWSTR) -> Option<String> {
    let copy = unsafe { text.to_string() };
    unsafe { CoTaskMemFree(Some(text.0.cast())) };
    copy.ok()
        .filter(|t| !t.is_empty() && t.len() <= 1024 && !t.contains(char::is_control))
}

fn item(target: &Target) -> Result<IShellItem2> {
    let name = launcher::shell_name(target).unwrap_or_default();
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(name.as_path()), None) }
}

fn item_text(item: &IShellItem2, key: &PROPERTYKEY) -> Option<String> {
    unsafe { text_of(item.GetString(key).ok()?) }
}

/// The program behind an app, a shortcut or a file, when there is one.
pub fn program_of(target: &Target) -> Option<PathBuf> {
    let direct = match target {
        Target::Path(p) if p.extension().is_some_and(|e| e.eq_ignore_ascii_case("exe")) => {
            Some(p.clone())
        }
        _ => None,
    };
    let linked = || item_text(&item(target).ok()?, &PKEY_Link_TargetParsingPath).map(PathBuf::from);
    direct
        .or_else(linked)
        .filter(|p| p.is_absolute() && p.exists())
}

/// A pin for something dropped on the bar or chosen in the menu. Slow: asks the shell.
pub fn pin(target: Target, name: &str) -> Pin {
    let id = match &target {
        Target::App(id) => Some(id.clone()),
        _ => item(&target)
            .ok()
            .and_then(|i| item_text(&i, &PKEY_AppUserModel_ID)),
    };
    Pin {
        app: Identity {
            id,
            exe: program_of(&target).and_then(|p| Some(p.to_str()?.into())),
        },
        target,
        name: name.into(),
        profile: None,
    }
}

/// A pin that opens again the app of this window.
pub fn pin_of(window: &Window) -> Option<Pin> {
    let app = window.app.clone();
    if let Some(target) = app.id.as_deref().and_then(Target::app)
        && let Ok(item) = item(&target)
    {
        let name = item_text(&item, &PKEY_ItemNameDisplay);
        return Some(Pin {
            app,
            target,
            name: name.unwrap_or_else(|| window.title.clone()),
            profile: None,
        });
    }
    let target = Target::path(app.exe.as_deref()?.into(), false)?;
    let name = item(&target)
        .ok()
        .and_then(|i| item_text(&i, &PKEY_FileDescription));
    let command = property(handle(window.handle), &PKEY_AppUserModel_RelaunchCommand);
    Some(Pin {
        name: name.unwrap_or_else(|| window.title.clone()),
        app,
        target,
        profile: command.as_deref().and_then(profile_in),
    })
}

/// Opens a pin, or a new window of it. On a thread of its own: starting an app can be slow.
pub fn open(pin: &Pin, admin: bool) {
    let (target, profile) = (pin.target.clone(), pin.profile.clone());
    let arguments = profile.map_or(String::new(), |p| format!("--profile-directory=\"{p}\""));
    launcher::on_shell_thread(move || {
        let verb = if admin { "runas" } else { "" };
        if let Err(e) = launcher::start(&target, verb, &arguments) {
            // Without the name: the log holds nothing private.
            crate::log(&format!("taskbar, an app did not start: {}", e.code()));
        }
    });
}

/// Opens an address made here, such as a page of the settings of Windows.
pub fn open_page(address: &str) {
    let address = HSTRING::from(address);
    unsafe {
        windows::Win32::UI::Shell::ShellExecuteW(
            None,
            w!("open"),
            &address,
            None,
            None,
            SW_SHOWNORMAL,
        )
    };
}

/// The icons an app can have, the best first.
pub fn icon_names(app: &Identity, pin: Option<&Pin>) -> Vec<PathBuf> {
    let id = app.id.as_deref().and_then(Target::app);
    let pinned = pin.and_then(|p| launcher::shell_name(&p.target));
    pinned
        .into_iter()
        .chain(id.and_then(|t| launcher::shell_name(&t)))
        .chain(app.exe.as_ref().map(PathBuf::from))
        .collect()
}

/// Windows lets an app take the keyboard when it received the last input: this one means nothing.
pub fn take_foreground(window: HWND) {
    let nothing = INPUT {
        r#type: INPUT_MOUSE,
        ..Default::default()
    };
    unsafe {
        SendInput(&[nothing], size_of::<INPUT>() as i32);
        let _ = SetForegroundWindow(window);
    }
}

pub fn activate(window: isize) {
    let window = handle(window);
    unsafe {
        if IsIconic(window).as_bool() {
            restore(window);
        }
    }
    take_foreground(window);
}

/// Windows refuses the direct call for the window of an administrator, but lets this message by.
fn show(window: HWND, how: SHOW_WINDOW_CMD, command: u32) {
    unsafe {
        if !ShowWindowAsync(window, how).as_bool() {
            let command = WPARAM(command as usize);
            let _ = PostMessageW(Some(window), WM_SYSCOMMAND, command, LPARAM(0));
        }
    }
}

pub fn restore(window: HWND) {
    show(window, SW_RESTORE, SC_RESTORE);
}

pub fn minimize(window: isize) {
    show(handle(window), SW_MINIMIZE, SC_MINIMIZE);
}

/// As its own close button does: the app may ask to save first.
pub fn close(window: isize) {
    let close = WPARAM(SC_CLOSE as usize);
    let _ = unsafe { PostMessageW(Some(handle(window)), WM_SYSCOMMAND, close, LPARAM(0)) };
}

/// The Start menu of Windows.
pub fn is_start(window: HWND) -> bool {
    let mut process = 0;
    unsafe { GetWindowThreadProcessId(window, Some(&mut process)) };
    program(process, false).is_some_and(|p| p.ends_with(r"\StartMenuExperienceHost.exe"))
}

/// As the Windows key does. `false` without a taskbar to ask.
pub fn toggle_start() -> bool {
    let command = WPARAM(SC_TASKLIST as usize);
    super::guard::trays().first().is_some_and(|tray| unsafe {
        PostMessageW(Some(*tray), WM_SYSCOMMAND, command, LPARAM(0)).is_ok()
    })
}

pub fn class(window: HWND) -> String {
    let mut text = [0; 64];
    let n = unsafe { GetClassNameW(window, &mut text) }.max(0) as usize;
    String::from_utf16_lossy(&text[..n])
}

/// The place of the active window when it may fill a screen, with whether it has a title bar and
/// is maximized.
pub fn active_place() -> Option<([i32; 4], bool, bool)> {
    unsafe {
        let window = GetForegroundWindow();
        if window.is_invalid() || ["Progman", "WorkerW"].contains(&class(window).as_str()) {
            return None;
        }
        let mut r = RECT::default();
        DwmGetWindowAttribute(
            window,
            DWMWA_EXTENDED_FRAME_BOUNDS,
            (&raw mut r).cast(),
            size_of::<RECT>() as u32,
        )
        .or_else(|_| GetWindowRect(window, &mut r))
        .ok()?;
        let style = WINDOW_STYLE(GetWindowLongW(window, GWL_STYLE) as u32);
        let area = [r.left, r.top, r.right, r.bottom];
        Some((area, style.contains(WS_CAPTION), IsZoomed(window).as_bool()))
    }
}

/// The languages of the keyboard, and the one of the active window.
pub fn keyboards() -> (Vec<HKL>, HKL) {
    unsafe {
        let mut all = vec![HKL::default(); 32];
        let n = GetKeyboardLayoutList(Some(&mut all));
        all.truncate(n.max(0) as usize);
        let thread = GetWindowThreadProcessId(GetForegroundWindow(), None);
        (all, GetKeyboardLayout(thread))
    }
}

/// What Windows calls the language of a keyboard, whole or in short, or its country.
pub fn language(keyboard: HKL, what: u32) -> String {
    let mut name = [0; 85];
    let mut text = [0; 128];
    let n = unsafe {
        LCIDToLocaleName(keyboard.0 as usize as u32 & 0xffff, Some(&mut name), 0);
        GetLocaleInfoEx(PCWSTR(name.as_ptr()), what, Some(&mut text))
    };
    String::from_utf16_lossy(&text[..(n - 1).max(0) as usize])
}

pub fn set_language(keyboard: HKL) {
    unsafe {
        let window = GetForegroundWindow();
        let keyboard = LPARAM(keyboard.0 as isize);
        let _ = PostMessageW(Some(window), WM_INPUTLANGCHANGEREQUEST, WPARAM(0), keyboard);
    }
}

/// The time and the short date, as the user wrote them in the settings of Windows.
pub fn clock() -> (String, String) {
    let (mut time, mut date) = ([0; 80], [0; 80]);
    let none = PCWSTR::null();
    let text = |t: &[u16], n: i32| String::from_utf16_lossy(&t[..(n - 1).max(0) as usize]);
    unsafe {
        let n = GetTimeFormatEx(none, TIME_NOSECONDS, None, none, Some(&mut time));
        let m = GetDateFormatEx(none, DATE_SHORTDATE, None, none, Some(&mut date), none);
        (text(&time, n), text(&date, m))
    }
}

/// What this PC reaches the Internet with.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Network {
    #[default]
    Off,
    Wifi,
    Wired,
}

impl Network {
    fn now() -> Network {
        // The number of the IANA for Wi-Fi.
        const WIFI: u32 = 71;
        let kind = NetworkInformation::GetInternetConnectionProfile()
            .and_then(|p| p.NetworkAdapter())
            .and_then(|a| a.IanaInterfaceType());
        match kind {
            Err(_) => Network::Off,
            Ok(WIFI) => Network::Wifi,
            Ok(_) => Network::Wired,
        }
    }
}

/// Windows tells each change until this is dropped.
pub struct NetworkWatch(i64);

impl NetworkWatch {
    /// `tell` runs on other threads, a first time now.
    pub fn start(tell: impl Fn(Network) + Clone + Send + Sync + 'static) -> Result<NetworkWatch> {
        let first = tell.clone();
        launcher::on_shell_thread(move || first(Network::now()));
        let changed = NetworkStatusChangedEventHandler::new(move |_| {
            tell(Network::now());
            Ok(())
        });
        NetworkInformation::NetworkStatusChanged(&changed).map(NetworkWatch)
    }
}

impl Drop for NetworkWatch {
    fn drop(&mut self) {
        let _ = NetworkInformation::RemoveNetworkStatusChanged(self.0);
    }
}

/// Hides every window, or brings them back.
pub fn toggle_desktop() {
    launcher::on_shell_thread(|| {
        let shell: Result<IShellDispatch4> =
            unsafe { CoCreateInstance(&Shell, None, CLSCTX_INPROC_SERVER) };
        if let Err(e) = shell.and_then(|s| unsafe { s.ToggleDesktop() }) {
            crate::log(&format!("taskbar, desktop: {e}"));
        }
    });
}

/// The key of a keyboard: Windows gives it to the player it prefers.
pub fn play_pause() {
    let key = |flags| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: VK_MEDIA_PLAY_PAUSE,
                dwFlags: flags,
                ..Default::default()
            },
        },
    };
    let keys = [key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)];
    unsafe { SendInput(&keys, size_of::<INPUT>() as i32) };
}

/// Asks Windows to draw the menus of this program dark, as the bar is. Microsoft does not document
/// these two, that Explorer and browsers use: without them, the menus stay light.
pub fn dark_menus() {
    const FORCE_DARK: i32 = 2;
    unsafe {
        let Ok(themes) = LoadLibraryExW(w!("uxtheme.dll"), None, LOAD_LIBRARY_SEARCH_SYSTEM32)
        else {
            return;
        };
        let find = |n: usize| GetProcAddress(themes, PCSTR(n as *const u8));
        if let (Some(set), Some(flush)) = (find(135), find(136)) {
            // SAFETY: what these two take, the same since Windows 10 1903. Before, the first one
            // took a boolean, for which 2 is true.
            let set: extern "system" fn(i32) -> i32 = std::mem::transmute(set);
            let flush: extern "system" fn() = std::mem::transmute(flush);
            set(FORCE_DARK);
            flush();
        }
    }
}

/// The settings of Windows ask for no animation.
pub fn calm() -> bool {
    let mut on = BOOL(1);
    let _ = unsafe {
        SystemParametersInfoW(
            SPI_GETCLIENTAREAANIMATION,
            0,
            Some((&raw mut on).cast()),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    !on.as_bool()
}
