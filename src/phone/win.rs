//! The Windows side: which network to listen on, what a command does, and the panel.

use super::server::{
    Ask, Button, CODE_LIFE, Command, Event, Hash, MAX_DEVICES, Network, Pc, Power, Server,
};
use crate::clipboard::crypt;
use crate::json::{Json, object};
use crate::logic::Rect;
use crate::panel::{self, Align, Canvas, Input, Options, Panel, Text, Waker, color};
use crate::store;
use std::ffi::c_void;
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::*;
use windows::Win32::Globalization::GetUserDefaultUILanguage;
use windows::Win32::NetworkManagement::IpHelper::*;
use windows::Win32::NetworkManagement::Ndis::IfOperStatusUp;
use windows::Win32::Networking::NetworkListManager::*;
use windows::Win32::Networking::WinSock::{AF_INET, SOCKADDR_IN};
use windows::Win32::Security::*;
use windows::Win32::Storage::FileSystem::GetDiskFreeSpaceExW;
use windows::Win32::System::Com::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::Shutdown::*;
use windows::Win32::System::SystemInformation::*;
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Input::KeyboardAndMouse::*;
use windows::Win32::UI::Shell::*;
use windows::Win32::UI::WindowsAndMessaging::*;
use windows::core::{Error, GUID, HSTRING, Interface, Result, implement};

const FILE: &str = "phone.dat";

enum Msg {
    Open,
    Send(PathBuf),
    Quit,
}

/// The server and its panel. Exists only while the user wants it: dropping it ends everything.
pub struct Phone {
    names: Arc<Mutex<Vec<String>>>,
    tx: Sender<Msg>,
    waker: Option<Waker>,
    thread: Option<JoinHandle<()>>,
}

impl Phone {
    /// `notify` runs on the threads of the module.
    pub fn start(notify: impl Fn(Event) + Send + Sync + 'static) -> Phone {
        Phone::new(false, notify)
    }

    fn new(probe: bool, notify: impl Fn(Event) + Send + Sync + 'static) -> Phone {
        let (tx, rx) = channel();
        let (ready, waker) = channel();
        let names: Arc<Mutex<Vec<String>>> = Arc::default();
        let known = names.clone();
        let thread = Builder::new().spawn(move || {
            if let Err(e) = run(probe, &rx, &ready, &known, notify) {
                crate::log(&format!("phone stopped: {e}"));
            }
        });
        Phone {
            names,
            tx,
            waker: waker.recv().ok(),
            thread: thread.ok(),
        }
    }

    /// Shows the panel: the code for a new phone, and the phones already known.
    pub fn open(&self) {
        self.tell(Msg::Open);
    }

    /// Names of the phones the user accepted, for the tab of the island.
    #[allow(dead_code)]
    pub fn devices(&self) -> Vec<String> {
        self.names.lock().unwrap().clone()
    }

    /// Offers a file to the paired phones, until the server stops.
    pub fn send_file(&self, path: PathBuf) {
        self.tell(Msg::Send(path));
    }

    fn tell(&self, msg: Msg) {
        let _ = self.tx.send(msg);
        if let Some(waker) = self.waker {
            waker.wake();
        }
    }
}

impl Drop for Phone {
    /// Returns once nothing listens any more.
    fn drop(&mut self) {
        self.tell(Msg::Quit);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(
    probe: bool,
    rx: &Receiver<Msg>,
    ready: &Sender<Waker>,
    names: &Mutex<Vec<String>>,
    notify: impl Fn(Event) + Send + Sync + 'static,
) -> Result<()> {
    // Multithreaded: the network events come on threads of Windows.
    unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
    let waker = Waker::here();
    let _ = ready.send(waker);
    let pc = Arc::new(Windows {
        probe,
        waker,
        notify: Box::new(notify),
        times: Mutex::default(),
    });
    let saved = store::path(FILE).filter(|_| !probe);
    let saved = saved
        .and_then(|p| std::fs::read(p).ok())
        .and_then(|b| crypt(&b, false).ok());
    let mut server = Server::new(saved.as_deref(), pc).ok_or(Error::from(E_FAIL))?;
    let watch = Watch::start(waker)?;
    let mut view: Option<View> = None;
    let mut place = Place::Nowhere;
    let t = texts();
    loop {
        *names.lock().unwrap() = server.devices().into_iter().map(|d| d.name).collect();
        if watch.moved.swap(false, Ordering::SeqCst) {
            // Without an answer from Windows, nothing says that the network is private.
            place = find_network().unwrap_or(Place::Nowhere);
            let network = match place {
                Place::Private(n) => Some(n),
                _ => None,
            };
            if let Err(e) = server.listen(network) {
                crate::log(&format!("phone cannot listen: {e}"));
            }
            if let Some(v) = &mut view {
                v.code = None;
            }
        }
        while let Ok(msg) = rx.try_recv() {
            match msg {
                Msg::Open => {
                    if view.is_none() {
                        view = Some(View::new()?);
                    }
                    if server.devices().is_empty()
                        && let Some(v) = &mut view
                    {
                        v.new_code(&server);
                    }
                }
                Msg::Send(path) => {
                    if !server.offer(path) {
                        crate::log("phone: this file cannot be offered");
                    }
                }
                Msg::Quit => {
                    // First of all: closing the windows can take a moment.
                    return server.listen(None).map_err(Error::from);
                }
            }
        }
        if let Some(v) = &mut view {
            v.show(&server, &place, &t)?;
        }
        // Until the code expires, if one is shown.
        let left = view.as_ref().and_then(|v| v.code.as_ref()).and_then(|c| {
            let left = c.until.saturating_duration_since(Instant::now());
            (!left.is_zero()).then_some(left)
        });
        let events = loop {
            let Some(events) = panel::wait(left) else {
                return Ok(());
            };
            // The pointer going by changes nothing: no need to draw again.
            let idle = |(_, i): &(HWND, Input)| matches!(i, Input::Move(..) | Input::Leave);
            if events.is_empty() || !events.iter().all(idle) {
                break events;
            }
        };
        for (window, input) in events {
            let Some(v) = view.as_mut().filter(|v| v.panel.window == window) else {
                continue;
            };
            if v.input(input, &server) {
                server.cancel_pairing();
                view = None;
                if probe {
                    return Ok(());
                }
            }
        }
    }
}

// The network.

#[derive(Clone, Copy, PartialEq)]
enum Place {
    Private(Network),
    /// Windows calls public the only networks there are.
    Public,
    Nowhere,
}

/// The best address on a network the user, or a domain, declared private.
// shortcut: one IPv4 address, listen on several when a PC is on two private networks at once
fn find_network() -> Result<Place> {
    let (mut private, mut public) = (Vec::new(), Vec::new());
    unsafe {
        let manager: INetworkListManager = CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
        let connections = manager.GetNetworkConnections()?;
        loop {
            let mut next = [None];
            connections.Next(&mut next, None)?;
            let [Some(connection)] = next else {
                break;
            };
            if !connection.IsConnected()?.as_bool() {
                continue;
            }
            let category = connection.GetNetwork()?.GetCategory()?;
            let list = match category {
                NLM_NETWORK_CATEGORY_PRIVATE | NLM_NETWORK_CATEGORY_DOMAIN_AUTHENTICATED => {
                    &mut private
                }
                _ => &mut public,
            };
            list.push(format!("{{{:?}}}", connection.GetAdapterId()?));
        }
    }
    let found = addresses()?
        .into_iter()
        .filter(|(adapter, ..)| {
            let is = |list: &[String]| list.iter().any(|a| a.eq_ignore_ascii_case(adapter));
            is(&private) && !is(&public)
        })
        .min_by_key(|(_, metric, _)| *metric);
    Ok(match found {
        Some((.., network)) => Place::Private(network),
        None if !public.is_empty() => Place::Public,
        None => Place::Nowhere,
    })
}

/// Adapter, metric and address of each cable or Wi-Fi with an address of a home or an office.
fn addresses() -> Result<Vec<(String, u32, Network)>> {
    const CABLE: u32 = 6;
    const WIFI: u32 = 71;
    let flags = GAA_FLAG_SKIP_ANYCAST | GAA_FLAG_SKIP_MULTICAST | GAA_FLAG_SKIP_DNS_SERVER;
    let mut size = 16 << 10;
    // Of u64, for the alignment of the structures.
    let mut buffer: Vec<u64> = Vec::new();
    let mut found = Vec::new();
    unsafe {
        // The list may grow between two calls.
        for _ in 0..4 {
            buffer = vec![0; (size as usize).div_ceil(8)];
            let list = buffer.as_mut_ptr().cast();
            let status = GetAdaptersAddresses(AF_INET.0 as u32, flags, None, Some(list), &mut size);
            match WIN32_ERROR(status) {
                ERROR_SUCCESS => break,
                ERROR_BUFFER_OVERFLOW => buffer.clear(),
                ERROR_NO_DATA => return Ok(found),
                e => return Err(e.into()),
            }
        }
        if buffer.is_empty() {
            return Err(ERROR_BUFFER_OVERFLOW.into());
        }
        // SAFETY: Windows filled `buffer` with a list whose links stay inside it.
        let mut next = buffer.as_ptr().cast::<IP_ADAPTER_ADDRESSES_LH>();
        while let Some(adapter) = next.as_ref() {
            next = adapter.Next;
            if adapter.OperStatus != IfOperStatusUp || ![CABLE, WIFI].contains(&adapter.IfType) {
                continue;
            }
            let mut address = adapter.FirstUnicastAddress;
            while let Some(a) = address.as_ref() {
                address = a.Next;
                let socket = a.Address.lpSockaddr.cast::<SOCKADDR_IN>();
                let Some(socket) = socket.as_ref().filter(|s| s.sin_family == AF_INET) else {
                    continue;
                };
                let ip = Ipv4Addr::from(socket.sin_addr.S_un.S_addr.to_ne_bytes());
                if !ip.is_private() {
                    continue;
                }
                let mut mac = [0; 6];
                mac.copy_from_slice(&adapter.PhysicalAddress[..6]);
                let network = Network {
                    ip,
                    prefix: a.OnLinkPrefixLength,
                    mac,
                };
                let name = adapter.AdapterName.to_string().unwrap_or_default();
                found.push((name, adapter.Ipv4Metric, network));
            }
        }
    }
    Ok(found)
}

/// Told by Windows when a network comes, leaves, changes its category or its address.
struct Watch {
    moved: Arc<AtomicBool>,
    point: IConnectionPoint,
    cookie: u32,
    address: HANDLE,
    /// Read by the callback of `address`.
    signal: Box<Signal>,
}

#[derive(Clone)]
struct Signal {
    moved: Arc<AtomicBool>,
    waker: Waker,
}

impl Signal {
    fn send(&self) {
        self.moved.store(true, Ordering::SeqCst);
        self.waker.wake();
    }
}

impl Watch {
    fn start(waker: Waker) -> Result<Watch> {
        // True at first: the current network is still to be read.
        let moved = Arc::new(AtomicBool::new(true));
        let signal = Box::new(Signal {
            moved: moved.clone(),
            waker,
        });
        let mut address = HANDLE::default();
        unsafe {
            let manager: INetworkListManager =
                CoCreateInstance(&NetworkListManager, None, CLSCTX_ALL)?;
            let points: IConnectionPointContainer = manager.cast()?;
            let point = points.FindConnectionPoint(&INetworkEvents::IID)?;
            let sink: INetworkEvents = Sink((*signal).clone()).into();
            let cookie = point.Advise(&sink)?;
            let context = (&raw const *signal).cast();
            let status = NotifyUnicastIpAddressChange(
                AF_INET,
                Some(address_changed),
                Some(context),
                0,
                &mut address,
            );
            if status != ERROR_SUCCESS {
                let _ = point.Unadvise(cookie);
                return Err(status.into());
            }
            Ok(Watch {
                moved,
                point,
                cookie,
                address,
                signal,
            })
        }
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        unsafe {
            // Waits for a callback in progress: `signal` is free to go after it.
            let _ = CancelMibChangeNotify2(self.address);
            let _ = self.point.Unadvise(self.cookie);
        }
        self.signal.moved.store(false, Ordering::SeqCst);
    }
}

unsafe extern "system" fn address_changed(
    context: *const c_void,
    _: *const MIB_UNICASTIPADDRESS_ROW,
    _: MIB_NOTIFICATION_TYPE,
) {
    // SAFETY: the box of `Watch`, which outlives the registration.
    unsafe { &*context.cast::<Signal>() }.send();
}

#[implement(INetworkEvents)]
struct Sink(Signal);

impl INetworkEvents_Impl for Sink_Impl {
    fn NetworkAdded(&self, _: &GUID) -> Result<()> {
        self.0.send();
        Ok(())
    }
    fn NetworkDeleted(&self, _: &GUID) -> Result<()> {
        self.0.send();
        Ok(())
    }
    fn NetworkConnectivityChanged(&self, _: &GUID, _: NLM_CONNECTIVITY) -> Result<()> {
        self.0.send();
        Ok(())
    }
    fn NetworkPropertyChanged(&self, _: &GUID, _: NLM_NETWORK_PROPERTY_CHANGE) -> Result<()> {
        self.0.send();
        Ok(())
    }
}

// The PC.

struct Windows {
    /// Neither stops the PC nor writes the phones on the disk.
    probe: bool,
    waker: Waker,
    notify: Box<dyn Fn(Event) + Send + Sync>,
    /// Idle and total time of the processor at the last question.
    times: Mutex<(u64, u64)>,
}

impl Pc for Windows {
    fn run(&self, command: Command) {
        match command {
            Command::Move(x, y) => send(&[mouse(MOUSEEVENTF_MOVE, x, y, 0)]),
            Command::Scroll(y) => send(&[mouse(MOUSEEVENTF_WHEEL, 0, 0, y)]),
            Command::Button(button, down) => {
                let flag = match (button, down) {
                    (Button::Left, true) => MOUSEEVENTF_LEFTDOWN,
                    (Button::Left, false) => MOUSEEVENTF_LEFTUP,
                    (Button::Right, true) => MOUSEEVENTF_RIGHTDOWN,
                    (Button::Right, false) => MOUSEEVENTF_RIGHTUP,
                };
                send(&[mouse(flag, 0, 0, 0)]);
            }
            Command::Keys(keys) => {
                let down = keys.iter().map(|k| virtual_key(*k, false));
                let up = keys.iter().rev().map(|k| virtual_key(*k, true));
                send(&down.chain(up).collect::<Vec<_>>());
            }
            Command::Type(text) => {
                let inputs = text.encode_utf16().flat_map(|unit| match unit {
                    0x0a => [
                        virtual_key(VK_RETURN.0, false),
                        virtual_key(VK_RETURN.0, true),
                    ],
                    _ => [character(unit, false), character(unit, true)],
                });
                send(&inputs.collect::<Vec<_>>());
            }
            Command::Power(power) if self.probe => {
                crate::log(&format!("phone: {power:?} asked, not done by the probe"));
            }
            Command::Power(power) => {
                // Later and elsewhere, so that the phone first gets its reply.
                let _ = Builder::new().spawn(move || {
                    std::thread::sleep(Duration::from_millis(300));
                    if let Err(e) = stop_pc(power) {
                        crate::log(&format!("phone: {power:?} failed: {e}"));
                    }
                });
            }
        }
    }

    fn status(&self) -> Json {
        let mut memory = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let mut power = SYSTEM_POWER_STATUS::default();
        let number = |known: bool, n: f64| if known { Json::Number(n) } else { Json::Null };
        let mut disk = std::env::var_os("SystemDrive").unwrap_or("C:".into());
        disk.push("\\");
        let free = free_space(Path::new(&disk));
        unsafe {
            let memory_known = GlobalMemoryStatusEx(&mut memory).is_ok();
            let _ = GetSystemPowerStatus(&mut power);
            let battery = power.BatteryLifePercent <= 100 && power.BatteryFlag & 128 == 0;
            let cpu = self.processor();
            object([
                ("cpu", number(cpu.is_some(), cpu.unwrap_or(0.0))),
                ("memory", number(memory_known, memory.dwMemoryLoad.into())),
                ("free", number(free > 0, free as f64)),
                ("battery", number(battery, power.BatteryLifePercent.into())),
                ("plugged", Json::Bool(power.ACLineStatus == 1)),
                ("uptime", Json::Number((GetTickCount64() / 1000) as f64)),
            ])
        }
    }

    fn name(&self) -> String {
        std::env::var("COMPUTERNAME").unwrap_or("PC".into())
    }

    fn folder(&self) -> Option<PathBuf> {
        unsafe {
            let path = SHGetKnownFolderPath(&FOLDERID_Downloads, KF_FLAG_DEFAULT, None).ok()?;
            let folder = path.to_string();
            CoTaskMemFree(Some(path.0.cast()));
            Some(Path::new(&folder.ok()?).join("ORBIT"))
        }
    }

    fn room(&self, folder: &Path) -> u64 {
        free_space(folder)
    }

    fn save(&self, secret: &[u8]) {
        if self.probe {
            return;
        }
        let Some(path) = store::path(FILE) else {
            return;
        };
        let saved = crypt(secret, true)
            .map_err(|e| e.to_string())
            .and_then(|b| store::replace_file(&path, &b).map_err(|e| e.to_string()));
        if let Err(e) = saved {
            crate::log(&format!("phone: not saved: {e}"));
            // A phone removed now must not come back at the next start.
            let _ = std::fs::remove_file(path);
        }
    }

    fn event(&self, event: Event) {
        (self.notify)(event);
    }

    fn changed(&self) {
        self.waker.wake();
    }
}

impl Windows {
    /// Percent since the last question, `None` for the first.
    fn processor(&self) -> Option<f64> {
        let (mut idle, mut kernel, mut user) = Default::default();
        unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)).ok()? };
        let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
        // The kernel time counts the idle time.
        let now = (ticks(idle), ticks(kernel) + ticks(user));
        let before = std::mem::replace(&mut *self.times.lock().unwrap(), now);
        let total = now.1.saturating_sub(before.1);
        let idle = now.0.saturating_sub(before.0).min(total);
        (before.1 > 0 && total > 0).then(|| (100.0 * (total - idle) as f64 / total as f64).round())
    }
}

fn free_space(folder: &Path) -> u64 {
    let mut free = 0;
    let _ = unsafe { GetDiskFreeSpaceExW(&HSTRING::from(folder), Some(&mut free), None, None) };
    free
}

/// Windows ignores it over an app of an administrator, and on the locked screen.
fn send(inputs: &[INPUT]) {
    unsafe { SendInput(inputs, size_of::<INPUT>() as i32) };
}

fn mouse(flags: MOUSE_EVENT_FLAGS, dx: i32, dy: i32, wheel: i32) -> INPUT {
    INPUT {
        r#type: INPUT_MOUSE,
        Anonymous: INPUT_0 {
            mi: MOUSEINPUT {
                dx,
                dy,
                mouseData: wheel as u32,
                dwFlags: flags,
                ..Default::default()
            },
        },
    }
}

fn virtual_key(key: u16, up: bool) -> INPUT {
    // Arrows, media keys and the like: without it, they are those of the number pad.
    let extended = matches!(key, 0x21..=0x28 | 0x2e | 0x5b | 0xad..=0xb3);
    let mut flags = KEYBD_EVENT_FLAGS(0);
    if extended {
        flags |= KEYEVENTF_EXTENDEDKEY;
    }
    if up {
        flags |= KEYEVENTF_KEYUP;
    }
    keyboard(KEYBDINPUT {
        wVk: VIRTUAL_KEY(key),
        wScan: unsafe { MapVirtualKeyW(key.into(), MAPVK_VK_TO_VSC) } as u16,
        dwFlags: flags,
        ..Default::default()
    })
}

fn character(unit: u16, up: bool) -> INPUT {
    keyboard(KEYBDINPUT {
        wScan: unit,
        dwFlags: match up {
            true => KEYEVENTF_UNICODE | KEYEVENTF_KEYUP,
            false => KEYEVENTF_UNICODE,
        },
        ..Default::default()
    })
}

fn keyboard(ki: KEYBDINPUT) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki },
    }
}

fn stop_pc(power: Power) -> Result<()> {
    unsafe {
        if power == Power::Lock {
            return LockWorkStation();
        }
        // The user has this right, but Windows wants it turned on in the process.
        let mut token = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_ADJUST_PRIVILEGES, &mut token)?;
        let token = windows::core::Owned::new(token);
        let mut wanted = TOKEN_PRIVILEGES {
            PrivilegeCount: 1,
            ..Default::default()
        };
        wanted.Privileges[0].Attributes = SE_PRIVILEGE_ENABLED;
        LookupPrivilegeValueW(None, SE_SHUTDOWN_NAME, &mut wanted.Privileges[0].Luid)?;
        AdjustTokenPrivileges(*token, false, Some(&wanted), 0, None, None)?;
        if power == Power::Sleep {
            return match SetSuspendState(0, 0, 0) {
                0 => Err(Error::from_thread()),
                _ => Ok(()),
            };
        }
        // Not forced: an app with unsaved work can still say no.
        ExitWindowsEx(
            EWX_POWEROFF,
            SHTDN_REASON_MAJOR_OTHER | SHTDN_REASON_FLAG_PLANNED,
        )
    }
}

// The panel.

struct Texts {
    title: &'static str,
    scan: &'static str,
    warning: &'static str,
    print: &'static str,
    firewall: &'static str,
    expired: &'static str,
    new: &'static str,
    add: &'static str,
    ask: &'static str,
    ask_note: &'static str,
    yes: &'static str,
    no: &'static str,
    phones: &'static str,
    remove: &'static str,
    full: &'static str,
    public: &'static str,
    nowhere: &'static str,
    busy: &'static str,
    close: &'static str,
}

fn texts() -> Texts {
    // The low ten bits hold the language; 0x0c is French.
    if unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x0c {
        Texts {
            title: "Téléphone",
            scan: "Scanne ce code avec l'appareil photo du téléphone, sur le même Wi-Fi. Il sert une fois, pendant 2 minutes.",
            warning: "Le navigateur va avertir que la connexion n'est pas privée : c'est normal, le certificat vient de ton PC et non d'une autorité. Son empreinte SHA-256 commence par :",
            print: "Si l'avertissement montre une autre empreinte, n'entre pas.",
            firewall: "Si Windows demande d'autoriser ORBIT, coche « Réseaux privés » seulement. Sans cet accord, le téléphone ne trouve pas la page.",
            expired: "Le code n'est plus valable.",
            new: "Nouveau code",
            add: "Relier un téléphone",
            ask: "Relier ce téléphone ?",
            ask_note: "Il pourra utiliser la souris et le clavier, échanger des fichiers et éteindre le PC. Accepte seulement si tu viens de scanner le code avec lui.",
            yes: "Accepter",
            no: "Refuser",
            phones: "Téléphones reliés",
            remove: "Retirer",
            full: "Huit téléphones sont déjà reliés : retires-en un d'abord.",
            public: "Windows traite ce réseau comme public : ORBIT n'y ouvre rien. Si c'est ton réseau, choisis « Privé » dans Paramètres > Réseau et Internet > propriétés du réseau.",
            nowhere: "Aucun réseau local privé. Connecte le PC au Wi-Fi ou au câble de la maison.",
            busy: "Le réseau est privé, mais l'adresse n'est pas disponible. Désactive puis réactive cette fonction.",
            close: "Fermer",
        }
    } else {
        Texts {
            title: "Phone",
            scan: "Scan this code with the camera of the phone, on the same Wi-Fi. It works once, for 2 minutes.",
            warning: "The browser will warn that the connection is not private. That is expected: the certificate comes from your PC, not from an authority. Its SHA-256 fingerprint starts with:",
            print: "If the warning shows another fingerprint, do not go on.",
            firewall: "If Windows asks to allow ORBIT, tick “Private networks” only. Without it, the phone cannot find the page.",
            expired: "The code no longer works.",
            new: "New code",
            add: "Connect a phone",
            ask: "Connect this phone?",
            ask_note: "It will be able to use the mouse and the keyboard, exchange files and shut down the PC. Accept only if you have just scanned the code with it.",
            yes: "Accept",
            no: "Refuse",
            phones: "Connected phones",
            remove: "Remove",
            full: "Eight phones are already connected: remove one first.",
            public: "Windows treats this network as public, so ORBIT opens nothing on it. If it is yours, choose “Private” in Settings > Network & internet > network properties.",
            nowhere: "No private local network. Connect the PC to the Wi-Fi or the cable of your home.",
            busy: "The network is private, but the address is not available. Turn this feature off and on again.",
            close: "Close",
        }
    }
}

struct Code {
    /// Dark squares, row after row.
    dark: Vec<bool>,
    side: usize,
    until: Instant,
}

#[derive(Clone, Copy, PartialEq)]
enum Do {
    Close,
    NewCode,
    Answer(u64, bool),
    Remove(Hash),
}

enum Row {
    Title(String),
    Note(String),
    Strong(String),
    Code,
    /// The last one stands out.
    Buttons(Vec<(&'static str, Do)>),
    Phone(String, &'static str, Hash),
}

const WIDTH: f32 = 360.0;
const EDGE: f32 = 20.0;
const CODE: f32 = 208.0;

impl Row {
    fn height(&self) -> f32 {
        match self {
            Row::Title(_) => 34.0,
            // The font fits about 52 characters in a line: 44 leaves room for a wide text.
            Row::Note(s) => s.chars().count().div_ceil(44) as f32 * 18.0 + 8.0,
            Row::Strong(_) => 28.0,
            Row::Code => CODE + 12.0,
            Row::Buttons(_) => 46.0,
            Row::Phone(..) => 42.0,
        }
    }
}

struct View {
    panel: Panel,
    code: Option<Code>,
    asked: Option<Ask>,
    /// What can be pressed, as drawn last.
    buttons: Vec<(Rect, Do)>,
    pressed: Option<Do>,
    focus: Option<Do>,
}

impl View {
    fn new() -> Result<View> {
        // Private: a shared screen must not give the code away.
        let panel = Panel::new(Options {
            keyboard: true,
            private: true,
            ..Default::default()
        })?;
        Ok(View {
            panel,
            code: None,
            asked: None,
            buttons: Vec::new(),
            pressed: None,
            focus: None,
        })
    }

    fn new_code(&mut self, server: &Server) {
        let until = Instant::now() + CODE_LIFE;
        let url = server.pair();
        let code = url.and_then(|u| qrcode::QrCode::new(u).ok());
        self.code = code.map(|c| Code {
            side: c.width(),
            dark: c
                .to_colors()
                .iter()
                .map(|c| *c == qrcode::Color::Dark)
                .collect(),
            until,
        });
    }

    fn rows(&self, server: &Server, place: &Place, t: &Texts) -> Vec<Row> {
        if let Some(ask) = &self.asked {
            return vec![
                Row::Title(t.ask.into()),
                Row::Strong(ask.name.clone()),
                Row::Note(ask.ip.to_string()),
                Row::Note(t.ask_note.into()),
                Row::Buttons(vec![
                    (t.no, Do::Answer(ask.id, false)),
                    (t.yes, Do::Answer(ask.id, true)),
                ]),
            ];
        }
        let devices = server.devices();
        let mut rows = vec![Row::Title(t.title.into())];
        let mut buttons = vec![(t.close, Do::Close)];
        let note = |s: &str| Row::Note(s.into());
        match (place, &self.code) {
            (Place::Public, _) => rows.push(note(t.public)),
            (Place::Nowhere, _) => rows.push(note(t.nowhere)),
            _ if server.host().is_none() => rows.push(note(t.busy)),
            (_, Some(code)) if code.until > Instant::now() => rows.extend([
                Row::Code,
                note(t.scan),
                note(t.warning),
                Row::Strong(server.fingerprint()),
                note(t.print),
                note(t.firewall),
            ]),
            _ if devices.len() >= MAX_DEVICES => rows.push(note(t.full)),
            (_, code) => {
                if code.is_some() {
                    rows.push(note(t.expired));
                }
                let label = if code.is_some() { t.new } else { t.add };
                buttons.push((label, Do::NewCode));
            }
        }
        // Not under the code: both together are too tall for a small screen.
        if !devices.is_empty() && !rows.iter().any(|r| matches!(r, Row::Code)) {
            rows.push(Row::Strong(t.phones.into()));
            let phone = devices.into_iter();
            rows.extend(phone.map(|d| Row::Phone(d.name, t.remove, d.hash)));
        }
        rows.push(Row::Buttons(buttons));
        rows
    }

    fn show(&mut self, server: &Server, place: &Place, t: &Texts) -> Result<()> {
        let asked = server.asking();
        if asked.is_some() && self.asked != asked {
            // The code has served.
            self.code = None;
        }
        self.asked = asked;
        let rows = self.rows(server, place, t);
        let height = rows.iter().map(Row::height).sum::<f32>() + 2.0 * EDGE;
        let mut work = RECT::default();
        unsafe {
            SystemParametersInfoW(
                SPI_GETWORKAREA,
                0,
                Some((&raw mut work).cast()),
                SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
            )?;
        }
        let scale = self.panel.scale();
        let corner = |a: i32, b: i32, size: f32| a + ((b - a - (size * scale) as i32) / 2).max(0);
        let (x, y) = (
            corner(work.left, work.right, WIDTH),
            corner(work.top, work.bottom, height),
        );
        self.panel.place(x, y, WIDTH, height)?;
        let mut buttons = Vec::new();
        let (code, focus) = (&self.code, self.focus);
        self.panel
            .draw(|c| draw(c, scale, &rows, code.as_ref(), focus, &mut buttons))?;
        self.buttons = buttons;
        Ok(())
    }

    /// True once the panel must close.
    fn input(&mut self, input: Input, server: &Server) -> bool {
        let at = |x: f32, y: f32| {
            let inside = |r: &Rect| x >= r.x && x < r.x + r.w && y >= r.y && y < r.y + r.h;
            self.buttons.iter().find(|(r, _)| inside(r)).map(|b| b.1)
        };
        let done = match input {
            Input::Down(x, y) => {
                self.pressed = at(x, y);
                None
            }
            // Only where the press began: the content may have changed in between.
            Input::Up(x, y) => at(x, y).filter(|b| self.pressed.take() == Some(*b)),
            Input::Key(VK_ESCAPE) => Some(Do::Close),
            Input::Key(VK_TAB) => {
                let now = self.buttons.iter().position(|b| Some(b.1) == self.focus);
                let next = now.map_or(0, |i| (i + 1) % self.buttons.len());
                self.focus = self.buttons.get(next).map(|b| b.1);
                None
            }
            Input::Key(VK_RETURN | VK_SPACE) => {
                let shown = |f: &Do| self.buttons.iter().any(|b| b.1 == *f);
                self.focus.filter(shown)
            }
            Input::Close => Some(Do::Close),
            _ => None,
        };
        match done {
            Some(Do::Close) => return true,
            Some(Do::NewCode) => self.new_code(server),
            Some(Do::Answer(id, yes)) => server.answer(id, yes),
            Some(Do::Remove(hash)) => server.revoke(&hash),
            None => {}
        }
        false
    }
}

fn draw(
    c: &Canvas,
    scale: f32,
    rows: &[Row],
    code: Option<&Code>,
    focus: Option<Do>,
    buttons: &mut Vec<(Rect, Do)>,
) {
    let all = Rect {
        x: 0.0,
        y: 0.0,
        w: c.w,
        h: c.h,
    };
    let (mint, soft) = (color(0x5ad6b4, 1.0), color(0xffffff, 0.72));
    let mut button = |r: Rect, label: &str, act: Do, main: bool| {
        c.fill(r, 12.0, if main { mint } else { color(0xffffff, 0.12) });
        if focus == Some(act) {
            c.outline(r, 12.0, 2.0, panel::WHITE);
        }
        let style = Text {
            align: Align::Center,
            bold: main,
            color: if main {
                color(0x06231c, 1.0)
            } else {
                panel::WHITE
            },
            ..Default::default()
        };
        c.text(label, r, &style);
        buttons.push((r, act));
    };
    c.fill(all, 24.0, color(0x101014, 0.98));
    let mut y = EDGE;
    for row in rows {
        let r = Rect {
            x: EDGE,
            y,
            w: c.w - 2.0 * EDGE,
            h: row.height(),
        };
        y += r.h;
        let strong = |size| Text {
            size,
            bold: true,
            ..Default::default()
        };
        match row {
            Row::Title(s) => c.text(s, Rect { h: 26.0, ..r }, &strong(18.0)),
            Row::Strong(s) => c.text(s, Rect { h: 22.0, ..r }, &strong(14.0)),
            Row::Note(s) => {
                let style = Text {
                    wrap: true,
                    color: soft,
                    ..Default::default()
                };
                c.text(s, r, &style);
            }
            Row::Code => {
                let Some(code) = code else {
                    continue;
                };
                let paper = Rect {
                    x: (c.w - CODE) / 2.0,
                    w: CODE,
                    h: CODE,
                    ..r
                };
                c.fill(paper, 12.0, panel::WHITE);
                // Four squares of margin on each side, and whole pixels: cameras need both.
                let square = (CODE * scale / (code.side + 8) as f32).floor() / scale;
                let margin = (CODE - square * code.side as f32) / 2.0;
                let snap = |v: f32| (v * scale).round() / scale;
                let (left, top) = (snap(paper.x + margin), snap(paper.y + margin));
                for (i, _) in code.dark.iter().enumerate().filter(|(_, dark)| **dark) {
                    let (column, line) = (i % code.side, i / code.side);
                    let r = Rect {
                        x: left + column as f32 * square,
                        y: top + line as f32 * square,
                        w: square,
                        h: square,
                    };
                    c.fill(r, 0.0, panel::BLACK);
                }
            }
            Row::Buttons(list) => {
                let w = (r.w - 10.0 * (list.len() - 1) as f32) / list.len() as f32;
                for (i, (label, act)) in list.iter().enumerate() {
                    let r = Rect {
                        x: r.x + i as f32 * (w + 10.0),
                        y: r.y + 8.0,
                        w,
                        h: 38.0,
                    };
                    button(r, label, *act, i > 0 && i + 1 == list.len());
                }
            }
            Row::Phone(name, remove, hash) => {
                const REMOVE: f32 = 84.0;
                let name_place = Rect {
                    w: r.w - REMOVE - 10.0,
                    h: 34.0,
                    ..r
                };
                c.text(name, name_place, &Text::default());
                let place = Rect {
                    x: r.x + r.w - REMOVE,
                    w: REMOVE,
                    h: 34.0,
                    ..r
                };
                button(place, remove, Do::Remove(*hash), false);
            }
        }
    }
}

/// `--probe-phone`: the real server and panel, until the panel closes. The mouse, the keyboard and
/// the files are real; stopping the PC is only logged, and no phone is remembered afterwards.
pub fn probe() {
    let phone = Phone::new(true, |event| {
        crate::log(match event {
            Event::File { .. } => "phone: file received",
            Event::Text { .. } => "phone: text received",
            Event::Sent { .. } => "phone: file sent",
        });
    });
    let sample = std::env::temp_dir().join("orbit-essai.txt");
    if std::fs::write(&sample, "ORBIT").is_ok() {
        phone.send_file(sample.clone());
    }
    phone.open();
    let mut phone = phone;
    if let Some(thread) = phone.thread.take() {
        let _ = thread.join();
    }
    let _ = std::fs::remove_file(sample);
}
