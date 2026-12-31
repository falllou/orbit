//! Quick settings: Wi-Fi, Bluetooth, night light, do not disturb, power mode, audio devices.
//!
//! Volume and brightness are not here: `levels` already reads and sets them.
//! Made to live as long as its tab is open: everything is read once at `Controls::open`, then
//! again only when Windows tells of a change, and dropping it ends every watch.

use crate::nightlight::NightLight;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Efficiency,
    Balanced,
    Performance,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Network {
    /// Name of the saved profile, to give to `Controls::connect`.
    pub name: String,
    pub connected: bool,
    /// 0 to 100, `None` when Windows does not let the app know what is around.
    pub signal: Option<u8>,
}

/// The connection last asked for.
#[derive(Clone, Debug, PartialEq)]
pub struct Attempt {
    pub name: String,
    pub failed: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Paired {
    pub name: String,
    pub connected: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Audio {
    pub id: String,
    pub name: String,
    pub default: bool,
}

/// `None`, or an empty list: the PC has no such thing, or Windows does not give it. Do not show it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub wifi: Option<bool>,
    /// Saved networks: those around when Windows tells, all of them otherwise.
    pub networks: Vec<Network>,
    /// `networks` holds only what is around. Otherwise offer `find_networks`.
    pub nearby: bool,
    /// `find_networks` was refused: the user has to allow location in the Windows settings.
    pub location_refused: bool,
    pub attempt: Option<Attempt>,
    pub bluetooth: Option<bool>,
    pub paired: Vec<Paired>,
    pub night: Option<NightLight>,
    /// Do not disturb.
    pub quiet: Option<bool>,
    pub power: Option<Power>,
    pub outputs: Vec<Audio>,
    pub inputs: Vec<Audio>,
}

pub struct Texts {
    pub wifi: &'static str,
    pub bluetooth: &'static str,
    pub night: &'static str,
    pub strength: &'static str,
    pub quiet: &'static str,
    pub efficiency: &'static str,
    pub balanced: &'static str,
    pub performance: &'static str,
    pub networks: &'static str,
    pub connecting: &'static str,
    pub failed: &'static str,
    pub find: &'static str,
    pub location: &'static str,
}

pub fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            wifi: "Wi-Fi",
            bluetooth: "Bluetooth",
            night: "Mode nuit",
            strength: "Intensité",
            quiet: "Au calme",
            efficiency: "Économie",
            balanced: "Équilibré",
            performance: "Performances",
            networks: "Réseaux enregistrés",
            connecting: "Connexion…",
            failed: "Échec de la connexion",
            find: "Chercher autour de moi",
            location: "Autorise la localisation dans Windows pour voir les réseaux proches",
        }
    } else {
        &Texts {
            wifi: "Wi-Fi",
            bluetooth: "Bluetooth",
            night: "Night light",
            strength: "Strength",
            quiet: "Quiet mode",
            efficiency: "Efficiency",
            balanced: "Balanced",
            performance: "Performance",
            networks: "Saved networks",
            connecting: "Connecting…",
            failed: "Could not connect",
            find: "Look around me",
            location: "Allow location in Windows to see the networks around",
        }
    }
}

/// Connected first, then the strongest. Windows lists a network once per profile and per band.
fn tidy(mut networks: Vec<Network>) -> Vec<Network> {
    networks.sort_by(|a, b| {
        (b.connected, b.signal)
            .cmp(&(a.connected, a.signal))
            .then_with(|| a.name.cmp(&b.name))
    });
    let mut kept: Vec<Network> = Vec::new();
    for n in networks {
        if !n.name.is_empty() && !kept.iter().any(|k| k.name == n.name) {
            kept.push(n);
        }
    }
    kept
}

/// A Bluetooth address, as Windows reports it.
#[derive(Clone, Debug)]
struct Endpoint {
    id: String,
    /// The physical device: a headset often has two endpoints, classic and low energy.
    container: u128,
    name: String,
    connected: bool,
}

fn paired(endpoints: &[Endpoint]) -> Vec<Paired> {
    let mut seen: Vec<(u128, Paired)> = Vec::new();
    for e in endpoints.iter().filter(|e| !e.name.is_empty()) {
        match seen
            .iter_mut()
            .find(|(c, _)| *c == e.container && e.container != 0)
        {
            Some((_, p)) => p.connected |= e.connected,
            None => seen.push((
                e.container,
                Paired {
                    name: e.name.clone(),
                    connected: e.connected,
                },
            )),
        }
    }
    let mut list: Vec<Paired> = seen.into_iter().map(|(_, p)| p).collect();
    list.sort_by(|a, b| (!a.connected, &a.name).cmp(&(!b.connected, &b.name)));
    list
}

/// Text from a fixed array that ends at its first zero.
fn text(units: &[u16]) -> String {
    let end = units.iter().position(|&u| u == 0).unwrap_or(units.len());
    String::from_utf16_lossy(&units[..end])
}

#[cfg(windows)]
pub use win::{Controls, probe};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::{devices, nightlight};
    use std::ffi::c_void;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Devices::Enumeration::*;
    use windows::Devices::Radios::*;
    use windows::Foundation::{IReference, TypedEventHandler};
    use windows::Security::Authorization::AppCapabilityAccess::*;
    use windows::UI::Notifications::*;
    use windows::Win32::Foundation::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::NetworkManagement::WiFi::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
    use windows::Win32::System::Power::*;
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::*;
    use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
    use windows::core::{
        GUID, HRESULT, HSTRING, IInspectable, IUnknown, Interface, Owned, PCWSTR, PWSTR, Result, h,
        interface, s, w,
    };
    use windows_collections::{IIterable, IMapView};

    #[derive(Clone, Copy, Debug, PartialEq)]
    enum Part {
        Radios,
        Networks,
        Paired,
        Night,
        Quiet,
        Power,
        Audio,
    }

    enum Msg {
        /// Something changed there.
        Read(Part),
        WifiFailed,
        WifiDone,
        Endpoint(Endpoint),
        Connected(String, bool),
        Unpaired(String),
        Wifi(bool),
        Bluetooth(bool),
        Connect(String),
        FindNetworks,
        Night(bool),
        Strength(u8),
        Quiet(bool),
        Power(Power),
        Default(String),
        Stop,
    }

    pub struct Controls {
        state: Arc<Mutex<State>>,
        tx: Sender<Msg>,
    }

    impl Controls {
        /// `notify` runs on the controls thread after each change, and as each part is first read.
        pub fn open(notify: impl Fn() + Send + 'static) -> Controls {
            let state = Arc::new(Mutex::new(State::default()));
            let (tx, rx) = channel();
            let (shared, events) = (state.clone(), tx.clone());
            std::thread::spawn(move || run(&shared, &events, &rx, notify));
            Controls { state, tx }
        }

        pub fn state(&self) -> State {
            self.state.lock().unwrap().clone()
        }

        pub fn set_wifi(&self, on: bool) {
            self.send(Msg::Wifi(on));
        }

        pub fn set_bluetooth(&self, on: bool) {
            self.send(Msg::Bluetooth(on));
        }

        /// Only to a network of `State::networks`: the result comes in `State::attempt`.
        pub fn connect(&self, name: &str) {
            self.send(Msg::Connect(name.into()));
        }

        /// Windows may ask the user for location the first time: call it on a click only.
        pub fn find_networks(&self) {
            self.send(Msg::FindNetworks);
        }

        pub fn set_night(&self, on: bool) {
            self.send(Msg::Night(on));
        }

        /// 0 to 100. Can be called for each move of a slider.
        pub fn set_night_strength(&self, percent: u8) {
            self.send(Msg::Strength(percent));
        }

        pub fn set_quiet(&self, on: bool) {
            self.send(Msg::Quiet(on));
        }

        pub fn set_power(&self, mode: Power) {
            self.send(Msg::Power(mode));
        }

        /// Makes an audio device of `State::outputs` or `State::inputs` the default one.
        pub fn set_default(&self, id: &str) {
            self.send(Msg::Default(id.into()));
        }

        fn send(&self, msg: Msg) {
            let _ = self.tx.send(msg);
        }
    }

    impl Drop for Controls {
        fn drop(&mut self) {
            self.send(Msg::Stop);
        }
    }

    fn told<T>(what: &str, result: Result<T>) -> Option<T> {
        result
            .inspect_err(|e| crate::log(&format!("{what}: {e}")))
            .ok()
    }

    // shortcut: one thread for all, so a slow radio delays the next command; split if it shows
    fn run(shared: &Mutex<State>, tx: &Sender<Msg>, rx: &Receiver<Msg>, notify: impl Fn()) {
        // Fails only if the thread already has COM, and this thread is ours.
        let _ = unsafe { RoInitialize(RO_INIT_MULTITHREADED) };
        let news = |part| {
            let tx = tx.clone();
            move || _ = tx.send(Msg::Read(part))
        };
        // The watches start before the first readings, so that no change falls in between.
        let _night = [nightlight::STATE, nightlight::SETTINGS]
            .map(|key| KeyWatch::start(key, news(Part::Night)).ok());
        let audio = told("audio", devices::Devices::watch(news(Part::Audio)));
        let quiet = QuietWatch::start(news(Part::Quiet)).ok();
        let power = PowerMode::load();
        let _power = power
            .as_ref()
            .and_then(|_| PowerWatch::start(news(Part::Power)).ok());
        let wlan = Wlan::open(tx);
        let _location = wlan.as_ref().and_then(|_| LocationWatch::start(tx).ok());
        // What `find_networks` got, `None` before.
        let mut found = None;
        let mut radios = Vec::new();
        let mut endpoints: Vec<Endpoint> = Vec::new();
        let mut bluetooth = None;
        for part in [
            Part::Audio,
            Part::Night,
            Part::Power,
            Part::Quiet,
            Part::Networks,
            Part::Radios,
        ] {
            let _ = tx.send(Msg::Read(part));
        }

        while let Ok(first) = rx.recv() {
            let mut batch = vec![first];
            batch.extend(rx.try_iter());
            let mut again: Vec<Part> = Vec::new();
            let strength = batch.iter().rposition(|m| matches!(m, Msg::Strength(_)));
            for (i, msg) in batch.into_iter().enumerate() {
                let mut read = |part| {
                    if !again.contains(&part) {
                        again.push(part);
                    }
                };
                match msg {
                    Msg::Stop => return,
                    Msg::Read(part) => {
                        read(part);
                        if part == Part::Radios {
                            read(Part::Networks);
                        }
                    }
                    Msg::WifiFailed => {
                        if let Some(a) = &mut shared.lock().unwrap().attempt {
                            a.failed = true;
                        }
                        read(Part::Networks);
                    }
                    Msg::WifiDone => {
                        shared.lock().unwrap().attempt = None;
                        read(Part::Networks);
                    }
                    Msg::Endpoint(new) => {
                        endpoints.retain(|e| e.id != new.id);
                        endpoints.push(new);
                        read(Part::Paired);
                    }
                    Msg::Connected(id, connected) => {
                        if let Some(e) = endpoints.iter_mut().find(|e| e.id == id) {
                            e.connected = connected;
                        }
                        read(Part::Paired);
                    }
                    Msg::Unpaired(id) => {
                        endpoints.retain(|e| e.id != id);
                        read(Part::Paired);
                    }
                    Msg::Wifi(on) => {
                        set_radio(&radios, RadioKind::WiFi, on);
                        read(Part::Radios);
                    }
                    Msg::Bluetooth(on) => {
                        set_radio(&radios, RadioKind::Bluetooth, on);
                        read(Part::Radios);
                    }
                    Msg::Connect(name) => {
                        let known = shared
                            .lock()
                            .unwrap()
                            .networks
                            .iter()
                            .any(|n| n.name == name);
                        if let Some(wlan) = wlan.as_ref().filter(|_| known) {
                            let failed = !wlan.connect(&name);
                            shared.lock().unwrap().attempt = Some(Attempt { name, failed });
                            notify();
                        }
                    }
                    Msg::FindNetworks => {
                        if let Some(wlan) = &wlan {
                            found = Some(wlan.scan());
                            read(Part::Networks);
                        }
                    }
                    Msg::Night(on) => {
                        nightlight::turn(on);
                        read(Part::Night);
                    }
                    // Only the last place of a dragged slider matters.
                    Msg::Strength(percent) if strength == Some(i) => {
                        nightlight::set_strength(percent);
                        read(Part::Night);
                    }
                    Msg::Strength(_) => {}
                    Msg::Quiet(on) => {
                        told("do not disturb", set_quiet(on));
                        read(Part::Quiet);
                    }
                    Msg::Power(mode) => {
                        if let Some(p) = &power {
                            p.set(mode);
                        }
                        read(Part::Power);
                    }
                    Msg::Default(id) => {
                        let known = {
                            let s = shared.lock().unwrap();
                            s.outputs.iter().chain(&s.inputs).any(|a| a.id == id)
                        };
                        if known {
                            told("default audio device", set_default(&id));
                        }
                        read(Part::Audio);
                    }
                }
            }
            for part in again {
                let mut new = shared.lock().unwrap().clone();
                match part {
                    Part::Radios => {
                        if radios.is_empty() {
                            radios = told("radios", find_radios(tx)).unwrap_or_default();
                        }
                        new.wifi = radio(&radios, RadioKind::WiFi);
                        new.bluetooth = radio(&radios, RadioKind::Bluetooth);
                        if new.bluetooth.is_some() && bluetooth.is_none() {
                            bluetooth = told("bluetooth devices", BluetoothWatch::start(tx));
                        }
                    }
                    Part::Networks => {
                        if let Some(wlan) = &wlan {
                            let allowed = location_allowed();
                            new.location_refused = found == Some(false) && !allowed;
                            (new.networks, new.nearby) =
                                wlan.networks(allowed || found == Some(true));
                        }
                    }
                    Part::Paired => new.paired = paired(&endpoints),
                    Part::Night => new.night = nightlight::read(),
                    Part::Quiet => new.quiet = read_quiet(quiet.as_ref()),
                    Part::Power => new.power = power.as_ref().and_then(PowerMode::get),
                    Part::Audio => {
                        let list = |flow| audio.as_ref().map(|a| list_audio(a, flow));
                        new.outputs = list(eRender).unwrap_or_default();
                        new.inputs = list(eCapture).unwrap_or_default();
                    }
                }
                let mut state = shared.lock().unwrap();
                if *state != new {
                    *state = new;
                    drop(state);
                    notify();
                }
            }
        }
    }

    // Radios: Windows.Devices.Radios.

    /// A radio and its watch.
    struct Watched(Radio, i64);

    impl Drop for Watched {
        fn drop(&mut self) {
            let _ = self.0.RemoveStateChanged(self.1);
        }
    }

    // shortcut: an adapter plugged in while the tab is open shows up at the next opening
    fn find_radios(tx: &Sender<Msg>) -> Result<Vec<Watched>> {
        Radio::RequestAccessAsync()?.join()?;
        let mut found = Vec::new();
        for radio in Radio::GetRadiosAsync()?.join()? {
            let tx = tx.clone();
            let token = radio.StateChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx.send(Msg::Read(Part::Radios));
                Ok(())
            }))?;
            found.push(Watched(radio, token));
        }
        Ok(found)
    }

    fn radio(radios: &[Watched], kind: RadioKind) -> Option<bool> {
        let mut states = radios
            .iter()
            .filter(|r| r.0.Kind() == Ok(kind))
            .filter_map(|r| r.0.State().ok())
            // Turned off by a switch or a policy: the app cannot turn it on.
            .filter(|s| [RadioState::On, RadioState::Off].contains(s))
            .peekable();
        states.peek()?;
        Some(states.any(|s| s == RadioState::On))
    }

    fn set_radio(radios: &[Watched], kind: RadioKind, on: bool) {
        let state = if on { RadioState::On } else { RadioState::Off };
        for r in radios.iter().filter(|r| r.0.Kind() == Ok(kind)) {
            told("radio", r.0.SetStateAsync(state).and_then(|a| a.join()));
        }
    }

    // Bluetooth devices: Windows.Devices.Enumeration.

    const CONNECTED: &str = "System.Devices.Aep.IsConnected";
    const CONTAINER: &str = "System.Devices.Aep.ContainerId";
    /// Classic, then low energy.
    const PAIRED: &HSTRING = h!(
        "(System.Devices.Aep.ProtocolId:=\"{e0cbf06c-cd8b-4647-bb8a-263b43f0f974}\" OR System.Devices.Aep.ProtocolId:=\"{bb7bb05e-5972-42b5-94fc-76eaa7084d49}\") AND System.Devices.Aep.IsPaired:=System.StructuredQueryType.Boolean#True"
    );

    struct BluetoothWatch(DeviceWatcher);

    impl BluetoothWatch {
        fn start(tx: &Sender<Msg>) -> Result<BluetoothWatch> {
            let wanted = IIterable::<HSTRING>::from(vec![CONNECTED.into(), CONTAINER.into()]);
            let watcher = DeviceInformation::CreateWatcherWithKindAqsFilterAndAdditionalProperties(
                PAIRED,
                &wanted,
                DeviceInformationKind::AssociationEndpoint,
            )?;
            let (added, updated, removed) = (tx.clone(), tx.clone(), tx.clone());
            watcher.Added(&TypedEventHandler::new(
                move |_, found: windows::core::Ref<DeviceInformation>| {
                    let found = found.ok()?;
                    let more = found.Properties()?;
                    let _ = added.send(Msg::Endpoint(Endpoint {
                        id: found.Id()?.to_string_lossy(),
                        container: property::<GUID>(&more, CONTAINER).map_or(0, |g| g.to_u128()),
                        name: found.Name()?.to_string_lossy(),
                        connected: property(&more, CONNECTED).unwrap_or(false),
                    }));
                    Ok(())
                },
            ))?;
            watcher.Updated(&TypedEventHandler::new(
                move |_, change: windows::core::Ref<DeviceInformationUpdate>| {
                    let change = change.ok()?;
                    if let Some(connected) = property(&change.Properties()?, CONNECTED) {
                        let id = change.Id()?.to_string_lossy();
                        let _ = updated.send(Msg::Connected(id, connected));
                    }
                    Ok(())
                },
            ))?;
            watcher.Removed(&TypedEventHandler::new(
                move |_, gone: windows::core::Ref<DeviceInformationUpdate>| {
                    let _ = removed.send(Msg::Unpaired(gone.ok()?.Id()?.to_string_lossy()));
                    Ok(())
                },
            ))?;
            watcher.Start()?;
            Ok(BluetoothWatch(watcher))
        }
    }

    impl Drop for BluetoothWatch {
        fn drop(&mut self) {
            let _ = self.0.Stop();
        }
    }

    fn property<T: windows::core::RuntimeType<Default = T> + 'static>(
        all: &IMapView<HSTRING, IInspectable>,
        name: &str,
    ) -> Option<T> {
        let value = all.Lookup(&HSTRING::from(name)).ok()?;
        value.cast::<IReference<T>>().ok()?.Value().ok()
    }

    // Networks: the WLAN API.

    struct Wlan {
        client: HANDLE,
        /// Used by `on_wlan` until the client is closed.
        context: *mut Sender<Msg>,
        // shortcut: the first adapter only, list them all if someone uses two
        adapter: GUID,
    }

    unsafe extern "system" fn on_wlan(data: *mut L2_NOTIFICATION_DATA, context: *mut c_void) {
        let (data, tx) = unsafe { (&*data, &*(context as *const Sender<Msg>)) };
        // The names come from Windows.
        #[allow(non_upper_case_globals)]
        let msg = match WLAN_NOTIFICATION_ACM(data.NotificationCode as i32) {
            wlan_notification_acm_connection_attempt_fail => Msg::WifiFailed,
            wlan_notification_acm_connection_complete => {
                let known =
                    data.dwDataSize as usize >= size_of::<WLAN_CONNECTION_NOTIFICATION_DATA>();
                let result = data.pData as *const WLAN_CONNECTION_NOTIFICATION_DATA;
                // It also comes after a failure, with the reason. 0 is success.
                if known && unsafe { (*result).wlanReasonCode } != 0 {
                    Msg::WifiFailed
                } else {
                    Msg::WifiDone
                }
            }
            wlan_notification_acm_disconnected
            | wlan_notification_acm_scan_complete
            | wlan_notification_acm_profile_change => Msg::Read(Part::Networks),
            _ => return,
        };
        let _ = tx.send(msg);
    }

    /// Memory given by the WLAN service.
    struct Given<T>(*mut T);

    impl<T> Drop for Given<T> {
        fn drop(&mut self) {
            unsafe { WlanFreeMemory(self.0 as *const c_void) };
        }
    }

    impl Wlan {
        /// `None` on a PC without Wi-Fi.
        fn open(tx: &Sender<Msg>) -> Option<Wlan> {
            unsafe {
                let (mut version, mut client) = (0, HANDLE::default());
                if WlanOpenHandle(2, None, &mut version, &mut client) != 0 {
                    return None;
                }
                let mut wlan = Wlan {
                    client,
                    context: Box::into_raw(Box::new(tx.clone())),
                    adapter: GUID::zeroed(),
                };
                let mut list = std::ptr::null_mut();
                if WlanEnumInterfaces(client, None, &mut list) != 0 {
                    return None;
                }
                let list = Given(list);
                if (*list.0).dwNumberOfItems == 0 {
                    return None;
                }
                wlan.adapter = (*list.0).InterfaceInfo[0].InterfaceGuid;
                WlanRegisterNotification(
                    client,
                    WLAN_NOTIFICATION_SOURCE_ACM,
                    true,
                    Some(on_wlan),
                    Some(wlan.context as *const c_void),
                    None,
                    None,
                );
                Some(wlan)
            }
        }

        /// The saved networks, and whether they are only those around.
        fn networks(&self, allowed: bool) -> (Vec<Network>, bool) {
            if allowed && let Some(around) = self.around() {
                return (tidy(around), true);
            }
            (tidy(self.saved()), false)
        }

        fn around(&self) -> Option<Vec<Network>> {
            unsafe {
                let mut list = std::ptr::null_mut();
                if WlanGetAvailableNetworkList(self.client, &self.adapter, 0, None, &mut list) != 0
                {
                    return None;
                }
                let list = Given(list);
                let count = (*list.0).dwNumberOfItems as usize;
                let first = (&raw const (*list.0).Network).cast::<WLAN_AVAILABLE_NETWORK>();
                Some(
                    std::slice::from_raw_parts(first, count)
                        .iter()
                        .filter(|n| n.dwFlags & WLAN_AVAILABLE_NETWORK_HAS_PROFILE != 0)
                        .map(|n| Network {
                            name: text(&n.strProfileName),
                            connected: n.dwFlags & WLAN_AVAILABLE_NETWORK_CONNECTED != 0,
                            signal: Some(n.wlanSignalQuality.min(100) as u8),
                        })
                        .collect(),
                )
            }
        }

        fn saved(&self) -> Vec<Network> {
            unsafe {
                let mut list = std::ptr::null_mut();
                if WlanGetProfileList(self.client, &self.adapter, None, &mut list) != 0 {
                    return Vec::new();
                }
                let list = Given(list);
                let count = (*list.0).dwNumberOfItems as usize;
                let first = (&raw const (*list.0).ProfileInfo).cast::<WLAN_PROFILE_INFO>();
                std::slice::from_raw_parts(first, count)
                    .iter()
                    .map(|p| Network {
                        name: text(&p.strProfileName),
                        connected: false,
                        signal: None,
                    })
                    .collect()
            }
        }

        /// False when Windows refuses, for lack of the location permission.
        fn scan(&self) -> bool {
            let status = unsafe { WlanScan(self.client, &self.adapter, None, None, None) };
            status != ERROR_ACCESS_DENIED.0
        }

        fn connect(&self, name: &str) -> bool {
            let name = HSTRING::from(name);
            let how = WLAN_CONNECTION_PARAMETERS {
                wlanConnectionMode: wlan_connection_mode_profile,
                strProfile: PCWSTR(name.as_ptr()),
                dot11BssType: dot11_BSS_type_any,
                ..Default::default()
            };
            unsafe { WlanConnect(self.client, &self.adapter, &how, None) == 0 }
        }
    }

    impl Drop for Wlan {
        fn drop(&mut self) {
            unsafe {
                // Waits for a notification under way: the context is free after that.
                WlanCloseHandle(self.client, None);
                drop(Box::from_raw(self.context));
            }
        }
    }

    const AROUND: &HSTRING = h!("wiFiControl");

    /// Since Windows 11 24H2, asking what is around without this shows a question to the user.
    fn location_allowed() -> bool {
        AppCapability::Create(AROUND).and_then(|c| c.CheckAccess())
            == Ok(AppCapabilityAccessStatus::Allowed)
    }

    /// Tells when the user answers that question, or changes the setting.
    struct LocationWatch(AppCapability, i64);

    impl LocationWatch {
        fn start(tx: &Sender<Msg>) -> Result<LocationWatch> {
            let capability = AppCapability::Create(AROUND)?;
            let tx = tx.clone();
            let token = capability.AccessChanged(&TypedEventHandler::new(move |_, _| {
                let _ = tx.send(Msg::Read(Part::Networks));
                Ok(())
            }))?;
            Ok(LocationWatch(capability, token))
        }
    }

    impl Drop for LocationWatch {
        fn drop(&mut self) {
            let _ = self.0.RemoveAccessChanged(self.1);
        }
    }

    // Night light: `nightlight` reads the registry, this tells when it changes.

    struct KeyWatch {
        wait: HANDLE,
        /// Used by `on_key` until the wait is unregistered.
        context: *mut KeyContext,
    }

    struct KeyContext {
        key: Owned<HKEY>,
        changed: Owned<HANDLE>,
        news: Box<dyn Fn() + Send>,
    }

    impl KeyContext {
        /// A key tells of one change only: ask again each time.
        fn arm(&self) -> Result<()> {
            let filter = REG_NOTIFY_CHANGE_LAST_SET | REG_NOTIFY_THREAD_AGNOSTIC;
            unsafe { RegNotifyChangeKeyValue(*self.key, false, filter, Some(*self.changed), true) }
                .ok()
        }
    }

    unsafe extern "system" fn on_key(context: *mut c_void, _: u8) {
        let context = unsafe { &*(context as *const KeyContext) };
        let _ = context.arm();
        (context.news)();
    }

    impl KeyWatch {
        fn start(path: &str, news: impl Fn() + Send + 'static) -> Result<KeyWatch> {
            unsafe {
                let mut key = HKEY::default();
                let path = HSTRING::from(path);
                RegOpenKeyExW(HKEY_CURRENT_USER, &path, None, KEY_NOTIFY, &mut key).ok()?;
                let context = Box::new(KeyContext {
                    key: Owned::new(key),
                    changed: Owned::new(CreateEventW(None, false, false, None)?),
                    news: Box::new(news),
                });
                context.arm()?;
                let event = *context.changed;
                let context = Box::into_raw(context);
                let mut wait = HANDLE::default();
                let started = RegisterWaitForSingleObject(
                    &mut wait,
                    event,
                    Some(on_key),
                    Some(context as *const c_void),
                    INFINITE,
                    WT_EXECUTEDEFAULT,
                );
                if let Err(e) = started {
                    drop(Box::from_raw(context));
                    return Err(e);
                }
                Ok(KeyWatch { wait, context })
            }
        }
    }

    impl Drop for KeyWatch {
        fn drop(&mut self) {
            unsafe {
                // This value makes it wait for a callback under way.
                if UnregisterWaitEx(self.wait, Some(INVALID_HANDLE_VALUE)).is_ok() {
                    drop(Box::from_raw(self.context));
                }
            }
        }
    }

    // Do not disturb.
    // shortcut: Windows has a public way to read it, none to set it. This is the undocumented
    // object behind its own switch: the control disappears where it is missing. It does not end a
    // quiet period started by a Windows rule, such as a full-screen game.

    #[interface("6bff4732-81ec-4ffb-ae67-b6c1bc29631f")]
    unsafe trait IQuietHoursSettings: IUnknown {
        unsafe fn profile(&self, id: *mut PWSTR) -> HRESULT;
        unsafe fn set_profile(&self, id: PCWSTR) -> HRESULT;
    }

    const QUIET_HOURS: GUID = GUID::from_u128(0xf53321fa_34f8_4b7f_b9a3_361877cb94cf);
    const LOUD: PCWSTR = w!("Microsoft.QuietHoursProfile.Unrestricted");
    const PRIORITY: PCWSTR = w!("Microsoft.QuietHoursProfile.PriorityOnly");

    fn quiet_settings() -> Result<IQuietHoursSettings> {
        unsafe { CoCreateInstance(&QUIET_HOURS, None, CLSCTX_LOCAL_SERVER) }
    }

    fn set_quiet(on: bool) -> Result<()> {
        let profile = if on { PRIORITY } else { LOUD };
        unsafe { quiet_settings()?.set_profile(profile).ok() }
    }

    fn read_quiet(watch: Option<&QuietWatch>) -> Option<bool> {
        // Read even when the public way works: without this object there is nothing to offer.
        let chosen = unsafe {
            let mut id = PWSTR::null();
            quiet_settings().ok()?.profile(&mut id).ok().ok()?;
            if id.is_null() {
                return None;
            }
            let quiet = id.to_string().ok()? != LOUD.to_string().ok()?;
            CoTaskMemFree(Some(id.0 as *const c_void));
            quiet
        };
        match watch.map(|w| w.0.NotificationMode()) {
            Some(Ok(mode)) => Some(mode != ToastNotificationMode::Unrestricted),
            _ => Some(chosen),
        }
    }

    struct QuietWatch(ToastNotificationManagerForUser, i64);

    impl QuietWatch {
        fn start(news: impl Fn() + Send + Sync + 'static) -> Result<QuietWatch> {
            let manager = ToastNotificationManager::GetDefault()?;
            let token = manager.NotificationModeChanged(&TypedEventHandler::new(move |_, _| {
                news();
                Ok(())
            }))?;
            Ok(QuietWatch(manager, token))
        }
    }

    impl Drop for QuietWatch {
        fn drop(&mut self) {
            let _ = self.0.RemoveNotificationModeChanged(self.1);
        }
    }

    // Power mode: documented, but only since Windows 11, so looked up while running.

    const MODES: [(GUID, Power); 3] = [
        (
            GUID::from_u128(0x961cc777_2547_4f9d_8174_7d86181b8a7a),
            Power::Efficiency,
        ),
        (GUID::zeroed(), Power::Balanced),
        (
            GUID::from_u128(0xded574b5_45a0_4f42_8737_46345c09c238),
            Power::Performance,
        ),
    ];

    type Function = unsafe extern "system" fn() -> isize;
    type GetMode = unsafe extern "system" fn(*mut GUID) -> u32;
    type SetMode = unsafe extern "system" fn(*const GUID) -> u32;

    /// Plugged in, then on battery: Windows keeps one choice for each.
    struct PowerMode([(GetMode, SetMode); 2]);

    impl PowerMode {
        fn load() -> Option<PowerMode> {
            unsafe {
                let dll = LoadLibraryW(w!("powrprof.dll")).ok()?;
                let pair = |get, set| {
                    // SAFETY: the documented signatures of these four functions.
                    Some((
                        std::mem::transmute::<Function, GetMode>(GetProcAddress(dll, get)?),
                        std::mem::transmute::<Function, SetMode>(GetProcAddress(dll, set)?),
                    ))
                };
                Some(PowerMode([
                    pair(
                        s!("PowerGetUserConfiguredACPowerMode"),
                        s!("PowerSetUserConfiguredACPowerMode"),
                    )?,
                    pair(
                        s!("PowerGetUserConfiguredDCPowerMode"),
                        s!("PowerSetUserConfiguredDCPowerMode"),
                    )?,
                ]))
            }
        }

        fn current(&self) -> &(GetMode, SetMode) {
            let mut s = SYSTEM_POWER_STATUS::default();
            let _ = unsafe { GetSystemPowerStatus(&mut s) };
            &self.0[usize::from(s.ACLineStatus == 0)]
        }

        fn get(&self) -> Option<Power> {
            let mut id = GUID::zeroed();
            if unsafe { (self.current().0)(&mut id) } != 0 {
                return None;
            }
            MODES.iter().find(|(g, _)| *g == id).map(|m| m.1)
        }

        fn set(&self, mode: Power) {
            if let Some((id, _)) = MODES.iter().find(|m| m.1 == mode) {
                let status = unsafe { (self.current().1)(id) };
                if status != 0 {
                    crate::log(&format!("power mode not set: {status}"));
                }
            }
        }
    }

    struct PowerWatch(*mut c_void);

    type News = Box<dyn Fn() + Send + Sync>;

    unsafe extern "system" fn on_mode(_: EFFECTIVE_POWER_MODE, context: *const c_void) {
        unsafe { (*(context as *const News))() };
    }

    impl PowerWatch {
        fn start(news: impl Fn() + Send + Sync + 'static) -> Result<PowerWatch> {
            // Leaked at each opening, a few bytes: Windows does not say when it is done with it.
            let news: News = Box::new(news);
            let context: *const News = Box::into_raw(Box::new(news));
            let mut handle = std::ptr::null_mut();
            unsafe {
                PowerRegisterForEffectivePowerModeNotifications(
                    EFFECTIVE_POWER_MODE_V2,
                    Some(on_mode),
                    Some(context.cast()),
                    &mut handle,
                )?;
            }
            Ok(PowerWatch(handle))
        }
    }

    impl Drop for PowerWatch {
        fn drop(&mut self) {
            let _ = unsafe { PowerUnregisterFromEffectivePowerModeNotifications(self.0) };
        }
    }

    // Default audio device.
    // shortcut: Windows has no public way to choose it. This is the undocumented object that its
    // sound settings use, unchanged since Windows 7: where it is missing, a choice does nothing.

    /// Only `set_default` is called: the others keep its place in the table.
    #[interface("f8679f50-850a-41cf-9c72-430f290290c8")]
    unsafe trait IPolicyConfig: IUnknown {
        unsafe fn get_mix_format(&self) -> HRESULT;
        unsafe fn get_device_format(&self) -> HRESULT;
        unsafe fn reset_device_format(&self) -> HRESULT;
        unsafe fn set_device_format(&self) -> HRESULT;
        unsafe fn get_processing_period(&self) -> HRESULT;
        unsafe fn set_processing_period(&self) -> HRESULT;
        unsafe fn get_share_mode(&self) -> HRESULT;
        unsafe fn set_share_mode(&self) -> HRESULT;
        unsafe fn get_property(&self) -> HRESULT;
        unsafe fn set_property(&self) -> HRESULT;
        unsafe fn set_default(&self, id: PCWSTR, role: ERole) -> HRESULT;
    }

    const POLICY_CONFIG: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

    fn policy() -> Result<IPolicyConfig> {
        unsafe { CoCreateInstance(&POLICY_CONFIG, None, CLSCTX_ALL) }
    }

    fn set_default(id: &str) -> Result<()> {
        let id = HSTRING::from(id);
        let policy = policy()?;
        for role in [eConsole, eMultimedia, eCommunications] {
            unsafe { policy.set_default(PCWSTR(id.as_ptr()), role).ok()? };
        }
        Ok(())
    }

    /// Empty when the default cannot be changed: there is then nothing to choose.
    fn list_audio(devices: &devices::Devices, flow: EDataFlow) -> Vec<Audio> {
        if policy().is_err() {
            return Vec::new();
        }
        let default = devices.default_id(flow);
        devices
            .active(flow)
            .unwrap_or_default()
            .iter()
            .filter_map(|d| {
                let id = devices::id(d).ok()?;
                Some(Audio {
                    default: default.as_ref() == Some(&id),
                    name: devices::name(d),
                    id,
                })
            })
            .collect()
    }

    /// `--probe-controls`: what each control finds, then sets each one that can be put back.
    /// Names of networks and devices are only counted.
    pub fn probe() {
        use std::time::Duration;
        let log = |line: String| crate::log(&format!("controls probe: {line}"));
        let (told, news) = channel();
        let c = Controls::open(move || _ = told.send(()));
        // Quiet for this long: every answer is in.
        let settle = || {
            while news.recv_timeout(Duration::from_secs(4)).is_ok() {}
            c.state()
        };
        let s = settle();
        log(format!(
            "wifi {:?}, saved networks {}, around {}, connected {}",
            s.wifi,
            s.networks.len(),
            s.nearby,
            s.networks.iter().any(|n| n.connected)
        ));
        log(format!(
            "bluetooth {:?}, paired {}, connected {}",
            s.bluetooth,
            s.paired.len(),
            s.paired.iter().filter(|p| p.connected).count()
        ));
        log(format!(
            "night {:?}, quiet {:?}, power {:?}",
            s.night, s.quiet, s.power
        ));
        for (what, list) in [("outputs", &s.outputs), ("inputs", &s.inputs)] {
            let default = list.iter().position(|a| a.default);
            log(format!("{what} {}, default {default:?}", list.len()));
        }
        if let Some(night) = s.night {
            c.set_night(!night.on);
            log(format!("night turned {:?}", settle().night));
            c.set_night(night.on);
            log(format!("night back {:?}", settle().night));
        }
        // When it is on, it may be in a mode that `set_quiet` cannot put back.
        if let Some(quiet @ false) = s.quiet {
            c.set_quiet(!quiet);
            log(format!("quiet turned {:?}", settle().quiet));
            c.set_quiet(quiet);
            log(format!("quiet back {:?}", settle().quiet));
        }
        if let Some(power) = s.power {
            let other = if power == Power::Balanced {
                Power::Efficiency
            } else {
                Power::Balanced
            };
            c.set_power(other);
            log(format!("power turned {:?}", settle().power));
            c.set_power(power);
            log(format!("power back {:?}", settle().power));
        }
        log("done".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn network(name: &str, connected: bool, signal: Option<u8>) -> Network {
        Network {
            name: name.into(),
            connected,
            signal,
        }
    }

    #[test]
    fn networks_are_listed_once_and_sorted() {
        let list = tidy(vec![
            network("far", false, Some(20)),
            network("home", false, Some(90)),
            network("home", true, Some(60)),
            network("", false, Some(99)),
            network("near", false, Some(80)),
        ]);
        let names: Vec<&str> = list.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["home", "near", "far"]);
        assert!(list[0].connected);
        let saved = tidy(vec![network("b", false, None), network("a", false, None)]);
        assert_eq!(saved[0].name, "a");
    }

    #[test]
    fn two_endpoints_make_one_device() {
        let e = |id: &str, container, name: &str, connected| Endpoint {
            id: id.into(),
            container,
            name: name.into(),
            connected,
        };
        let list = paired(&[
            e("1", 7, "Headset", false),
            e("2", 7, "Headset LE", true),
            e("3", 0, "A mouse", false),
            e("4", 0, "Keyboard", false),
            e("5", 9, "", true),
        ]);
        let seen: Vec<_> = list
            .iter()
            .map(|p| (p.name.as_str(), p.connected))
            .collect();
        assert_eq!(
            seen,
            [("Headset", true), ("A mouse", false), ("Keyboard", false)]
        );
    }

    #[test]
    fn fixed_text_ends_at_zero() {
        assert_eq!(text(&[0x43, 0xe9, 0, 0x41]), "Cé");
        assert_eq!(text(&[0x43; 4]), "CCCC", "no zero at all");
        assert_eq!(text(&[]), "");
    }
}
