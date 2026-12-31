//! Volume, brightness, battery, default audio output and lock keys, reported as they change.

/// What just changed: the new value is in `State`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Volume,
    Output,
    Brightness,
    Battery,
    Caps,
    Num,
    Scroll,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Volume {
    pub percent: u8,
    pub muted: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Battery {
    pub percent: u8,
    pub plugged: bool,
    pub charging: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Locks {
    pub caps: bool,
    pub num: bool,
    pub scroll: bool,
}

/// Each field is `None` until it is known, or when the PC has no such device.
#[derive(Clone, Debug, Default)]
pub struct State {
    pub volume: Option<Volume>,
    /// Friendly name of the default audio output.
    pub output: Option<String>,
    pub brightness: Option<u8>,
    pub battery: Option<Battery>,
    pub locks: Option<Locks>,
}

impl State {
    fn set_locks(&mut self, new: Locks) -> Vec<Change> {
        let old = self.locks.replace(new).unwrap_or(new);
        [
            (old.caps != new.caps, Change::Caps),
            (old.num != new.num, Change::Num),
            (old.scroll != new.scroll, Change::Scroll),
        ]
        .into_iter()
        .filter_map(|(changed, change)| changed.then_some(change))
        .collect()
    }
}

/// Stores a value and tells whether it changed. The first reading is not a change.
fn update<T: PartialEq>(slot: &mut Option<T>, new: Option<T>) -> bool {
    let changed = slot.is_some() && *slot != new;
    *slot = new;
    changed
}

/// Drivers report levels like 0.4999: only a visible difference counts as a change.
fn volume(level: f32, muted: bool) -> Volume {
    Volume {
        percent: (level.clamp(0.0, 1.0) * 100.0).round() as u8,
        muted,
    }
}

/// Decodes the bytes of SYSTEM_POWER_STATUS. `None`: no battery, or its level is unknown.
fn battery(ac_line: u8, flag: u8, percent: u8) -> Option<Battery> {
    const CHARGING: u8 = 8;
    const NO_BATTERY: u8 = 128;
    // 255 means "unknown": its bits have no meaning.
    let flag = if flag == 255 { 0 } else { flag };
    (flag & NO_BATTERY == 0 && percent <= 100).then_some(Battery {
        percent,
        plugged: ac_line == 1,
        charging: flag & CHARGING != 0,
    })
}

#[cfg(windows)]
pub use win::{Levels, SHARED, friendly_name};

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
    use windows::Win32::Foundation::{HANDLE, LPARAM, LRESULT, PROPERTYKEY, WPARAM};
    use windows::Win32::Media::Audio::Endpoints::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::Power::*;
    use windows::Win32::System::Rpc::{RPC_C_AUTHN_WINNT, RPC_C_AUTHZ_NONE};
    use windows::Win32::System::SystemServices::*;
    use windows::Win32::System::Threading::GetCurrentThreadId;
    use windows::Win32::System::Variant::VARIANT;
    use windows::Win32::System::Wmi::*;
    use windows::Win32::UI::Input::KeyboardAndMouse::*;
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{BSTR, PCWSTR, Result, implement, w};

    enum Msg {
        Volume,
        Output,
        Brightness(u8),
        Battery,
        Locks(Locks),
        SetVolume(u8),
        SetMuted(bool),
    }

    /// The ones of the app, for the threads that are not told of them.
    pub static SHARED: OnceLock<Levels> = OnceLock::new();

    #[derive(Clone)]
    pub struct Levels {
        pub state: Arc<Mutex<State>>,
        tx: Sender<Msg>,
        brightness: Sender<u8>,
    }

    impl Levels {
        /// `notify` runs on the levels thread after each change, never for the first readings.
        pub fn start(notify: impl Fn(Change) + Send + 'static) -> Levels {
            let (tx, rx) = channel();
            let (brightness, wanted) = channel();
            let state = Arc::new(Mutex::new(State::default()));
            let (shared, events) = (state.clone(), tx.clone());
            std::thread::spawn(move || run(&shared, &events, rx, notify));
            let events = tx.clone();
            std::thread::spawn(move || watch_brightness(&events));
            // WMI is slow: on its own thread it never delays the volume.
            std::thread::spawn(move || write_brightness(&wanted));
            let events = tx.clone();
            std::thread::spawn(move || {
                if let Err(e) = watch_locks(&events) {
                    crate::log(&format!("lock keys stopped: {e}"));
                }
            });
            let levels = Levels {
                state,
                tx,
                brightness,
            };
            let _ = SHARED.set(levels.clone());
            levels
        }

        pub fn set_volume(&self, percent: u8) {
            let _ = self.tx.send(Msg::SetVolume(percent));
        }

        pub fn set_muted(&self, muted: bool) {
            let _ = self.tx.send(Msg::SetMuted(muted));
        }

        /// Laptop panel only: does nothing on other screens.
        pub fn set_brightness(&self, percent: u8) {
            let _ = self.brightness.send(percent);
        }
    }

    fn init_com() {
        // Fails only if the thread already has COM, and these threads are ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    }

    fn run(shared: &Mutex<State>, tx: &Sender<Msg>, rx: Receiver<Msg>, notify: impl Fn(Change)) {
        init_com();
        let devices = watch_devices(tx)
            .inspect_err(|e| crate::log(&format!("no audio devices: {e}")))
            .ok();
        let open = || devices.as_ref().and_then(|d| Speaker::open(d, tx).ok());
        let mut speaker = open();
        {
            let mut state = shared.lock().unwrap();
            state.volume = speaker.as_ref().and_then(|s| s.volume().ok());
            state.output = speaker.as_ref().map(|s| s.name.clone());
            state.battery = read_battery();
        }
        if let Err(e) = watch_battery(tx) {
            crate::log(&format!("battery changes unavailable: {e}"));
        }

        while let Ok(msg) = rx.recv() {
            let mut changes = Vec::new();
            match msg {
                Msg::Volume => {
                    // The reading fails while a device goes away: Msg::Output follows.
                    if let Some(v) = speaker.as_ref().and_then(|s| s.volume().ok())
                        && update(&mut shared.lock().unwrap().volume, Some(v))
                    {
                        changes.push(Change::Volume);
                    }
                }
                Msg::Output => {
                    let new = open();
                    if new.as_ref().map(|s| &s.id) != speaker.as_ref().map(|s| &s.id) {
                        changes.push(Change::Output);
                    }
                    speaker = new;
                    let mut state = shared.lock().unwrap();
                    // Another device has its own level: nobody turned the volume.
                    state.volume = speaker.as_ref().and_then(|s| s.volume().ok());
                    state.output = speaker.as_ref().map(|s| s.name.clone());
                }
                Msg::Brightness(percent) => {
                    if update(&mut shared.lock().unwrap().brightness, Some(percent)) {
                        changes.push(Change::Brightness);
                    }
                }
                Msg::Battery => {
                    if update(&mut shared.lock().unwrap().battery, read_battery()) {
                        changes.push(Change::Battery);
                    }
                }
                Msg::Locks(locks) => changes = shared.lock().unwrap().set_locks(locks),
                // A device may refuse a command: it then simply does nothing.
                Msg::SetVolume(percent) => {
                    if let Some(s) = &speaker {
                        let level = percent.min(100) as f32 / 100.0;
                        let _ = unsafe {
                            s.endpoint
                                .SetMasterVolumeLevelScalar(level, std::ptr::null())
                        };
                    }
                }
                Msg::SetMuted(muted) => {
                    if let Some(s) = &speaker {
                        let _ = unsafe { s.endpoint.SetMute(muted, std::ptr::null()) };
                    }
                }
            }
            changes.into_iter().for_each(&notify);
        }
    }

    // Both callbacks run on a Windows audio thread, where calling the audio API back can deadlock:
    // they only post a message, and the levels thread does the reading.

    #[implement(IAudioEndpointVolumeCallback)]
    struct VolumeCallback(Sender<Msg>);

    impl IAudioEndpointVolumeCallback_Impl for VolumeCallback_Impl {
        fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
            let _ = self.0.send(Msg::Volume);
            Ok(())
        }
    }

    #[implement(IMMNotificationClient)]
    struct DeviceCallback(Sender<Msg>);

    impl IMMNotificationClient_Impl for DeviceCallback_Impl {
        fn OnDefaultDeviceChanged(&self, flow: EDataFlow, role: ERole, _: &PCWSTR) -> Result<()> {
            // Windows calls once per role: one of them is enough.
            if flow == eRender && role == eConsole {
                let _ = self.0.send(Msg::Output);
            }
            Ok(())
        }
        fn OnDeviceStateChanged(&self, _: &PCWSTR, _: DEVICE_STATE) -> Result<()> {
            Ok(())
        }
        fn OnDeviceAdded(&self, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn OnDeviceRemoved(&self, _: &PCWSTR) -> Result<()> {
            Ok(())
        }
        fn OnPropertyValueChanged(&self, _: &PCWSTR, _: &PROPERTYKEY) -> Result<()> {
            Ok(())
        }
    }

    fn watch_devices(tx: &Sender<Msg>) -> Result<IMMDeviceEnumerator> {
        unsafe {
            let devices: IMMDeviceEnumerator =
                CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)?;
            let callback: IMMNotificationClient = DeviceCallback(tx.clone()).into();
            devices.RegisterEndpointNotificationCallback(&callback)?;
            // Windows does not promise to hold a reference, and the watch lasts as long as the app.
            std::mem::forget(callback);
            Ok(devices)
        }
    }

    struct Speaker {
        id: String,
        name: String,
        endpoint: IAudioEndpointVolume,
        callback: IAudioEndpointVolumeCallback,
    }

    impl Speaker {
        fn open(devices: &IMMDeviceEnumerator, tx: &Sender<Msg>) -> Result<Speaker> {
            unsafe {
                let device = devices.GetDefaultAudioEndpoint(eRender, eConsole)?;
                let raw = device.GetId()?;
                let id = raw.to_string().unwrap_or_default();
                CoTaskMemFree(Some(raw.0 as *const c_void));
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                let callback: IAudioEndpointVolumeCallback = VolumeCallback(tx.clone()).into();
                endpoint.RegisterControlChangeNotify(&callback)?;
                let name = friendly_name(&device).unwrap_or_default();
                Ok(Speaker {
                    id,
                    name,
                    endpoint,
                    callback,
                })
            }
        }

        fn volume(&self) -> Result<Volume> {
            unsafe {
                let level = self.endpoint.GetMasterVolumeLevelScalar()?;
                Ok(volume(level, self.endpoint.GetMute()?.as_bool()))
            }
        }
    }

    impl Drop for Speaker {
        fn drop(&mut self) {
            let _ = unsafe { self.endpoint.UnregisterControlChangeNotify(&self.callback) };
        }
    }

    pub fn friendly_name(device: &IMMDevice) -> Result<String> {
        let name = unsafe {
            device
                .OpenPropertyStore(STGM_READ)?
                .GetValue(&PKEY_Device_FriendlyName)?
        };
        Ok(String::from_utf16_lossy(&BSTR::try_from(&name)?))
    }

    fn read_battery() -> Option<Battery> {
        let mut s = SYSTEM_POWER_STATUS::default();
        unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
        battery(s.ACLineStatus, s.BatteryFlag, s.BatteryLifePercent)
    }

    unsafe extern "system" fn on_power(context: *const c_void, _: u32, _: *const c_void) -> u32 {
        let tx = unsafe { &*(context as *const Sender<Msg>) };
        let _ = tx.send(Msg::Battery);
        0
    }

    fn watch_battery(tx: &Sender<Msg>) -> Result<()> {
        // Leaked on purpose: Windows uses both until the app ends.
        let context: *mut Sender<Msg> = Box::leak(Box::new(tx.clone()));
        let subscription = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_power),
            Context: context.cast(),
        }));
        let recipient = HANDLE((&raw mut *subscription).cast());
        for setting in [&GUID_ACDC_POWER_SOURCE, &GUID_BATTERY_PERCENTAGE_REMAINING] {
            let mut registration = std::ptr::null_mut();
            unsafe {
                PowerSettingRegisterNotification(
                    setting,
                    DEVICE_NOTIFY_CALLBACK,
                    recipient,
                    &mut registration,
                )
                .ok()?;
            }
        }
        Ok(())
    }

    fn connect_wmi() -> Result<IWbemServices> {
        unsafe {
            let locator: IWbemLocator = CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER)?;
            let none = BSTR::new();
            let services = locator.ConnectServer(
                &BSTR::from(r"ROOT\WMI"),
                &none,
                &none,
                &none,
                WBEM_FLAG_CONNECT_USE_MAX_WAIT.0,
                &none,
                None,
            )?;
            // The WMI service must act as the user, or it refuses the calls.
            CoSetProxyBlanket(
                &services,
                RPC_C_AUTHN_WINNT,
                RPC_C_AUTHZ_NONE,
                None,
                RPC_C_AUTHN_LEVEL_CALL,
                RPC_C_IMP_LEVEL_IMPERSONATE,
                None,
                EOAC_NONE,
            )?;
            Ok(services)
        }
    }

    /// Waits for the next object. `None`: there are no more.
    fn next(results: &IEnumWbemClassObject) -> Result<Option<IWbemClassObject>> {
        let (mut found, mut count) = ([None], 0);
        unsafe { results.Next(WBEM_INFINITE, &mut found, &mut count) }.ok()?;
        let [object] = found;
        Ok(object)
    }

    fn first(services: &IWbemServices, query: &str) -> Result<Option<IWbemClassObject>> {
        let flags = WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY;
        next(&unsafe { services.ExecQuery(&BSTR::from("WQL"), &BSTR::from(query), flags, None)? })
    }

    fn get(object: &IWbemClassObject, name: PCWSTR) -> Result<VARIANT> {
        let mut value = VARIANT::default();
        unsafe { object.Get(name, 0, &mut value, None, None)? };
        Ok(value)
    }

    fn percent(object: &IWbemClassObject, name: PCWSTR) -> Result<u8> {
        Ok(u32::try_from(&get(object, name)?)?.min(100) as u8)
    }

    // shortcut: ends if the WMI service restarts, reconnect if that proves to happen in practice
    fn watch_brightness(tx: &Sender<Msg>) {
        init_com();
        let mut has_panel = false;
        if let Err(e) = brightness_events(tx, &mut has_panel)
            && has_panel
        {
            crate::log(&format!("brightness stopped: {e}"));
        }
    }

    fn brightness_events(tx: &Sender<Msg>, has_panel: &mut bool) -> Result<()> {
        let services = connect_wmi()?;
        // Subscribe before the first reading, so that no change falls in between.
        let events = unsafe {
            services.ExecNotificationQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT * FROM WmiMonitorBrightnessEvent"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
        };
        // An error here only means that there is no built-in panel.
        let query = "SELECT * FROM WmiMonitorBrightness WHERE Active = TRUE";
        if let Ok(Some(panel)) = first(&services, query) {
            *has_panel = true;
            let _ = tx.send(Msg::Brightness(percent(&panel, w!("CurrentBrightness"))?));
        }
        let events = events?;
        while let Some(event) = next(&events)? {
            let _ = tx.send(Msg::Brightness(percent(&event, w!("Brightness"))?));
        }
        Ok(())
    }

    fn write_brightness(wanted: &Receiver<u8>) {
        init_com();
        let mut services = None;
        while let Ok(percent) = wanted.recv() {
            // A dragged slider sends faster than WMI follows: only the latest value matters.
            let percent = wanted.try_iter().last().unwrap_or(percent).min(100);
            if services.is_none() {
                services = connect_wmi().ok();
            }
            if let Some(s) = &services
                && let Err(e) = apply_brightness(s, percent)
            {
                crate::log(&format!("brightness not set: {e}"));
                services = None;
            }
        }
    }

    fn apply_brightness(services: &IWbemServices, percent: u8) -> Result<()> {
        let query = "SELECT * FROM WmiMonitorBrightnessMethods WHERE Active = TRUE";
        let Some(panel) = first(services, query)? else {
            return Ok(());
        };
        let path = BSTR::try_from(&get(&panel, w!("__PATH"))?)?;
        unsafe {
            let mut class: Option<IWbemClassObject> = None;
            let mut signature = None;
            services.GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                Some(&mut class),
                None,
            )?;
            if let Some(class) = &class {
                class.GetMethod(
                    w!("WmiSetBrightness"),
                    0,
                    &mut signature,
                    std::ptr::null_mut(),
                )?;
            }
            let Some(signature) = signature else {
                return Ok(());
            };
            let input = signature.SpawnInstance(0)?;
            // WMI carries a uint32 as a VT_I4. The timeout is in seconds.
            input.Put(w!("Timeout"), 0, &VARIANT::from(1i32), 0)?;
            input.Put(w!("Brightness"), 0, &VARIANT::from(percent), 0)?;
            services.ExecMethod(
                &path,
                &BSTR::from("WmiSetBrightness"),
                WBEM_GENERIC_FLAG_TYPE(0),
                None,
                &input,
                None,
                None,
            )
        }
    }

    fn read_locks() -> Locks {
        let on = |key: VIRTUAL_KEY| unsafe { GetKeyState(key.0 as i32) } & 1 != 0;
        Locks {
            caps: on(VK_CAPITAL),
            num: on(VK_NUMLOCK),
            scroll: on(VK_SCROLL),
        }
    }

    /// A hook, not raw input: in a process registered for raw keys, Windows calls no keyboard hook
    /// while a window of that process has the keyboard, and the Windows key and Alt + Tab need theirs.
    fn watch_locks(tx: &Sender<Msg>) -> Result<()> {
        unsafe {
            let hook = SetWindowsHookExW(WH_KEYBOARD_LL, Some(on_key), None, 0)?;
            let _ = tx.send(Msg::Locks(read_locks()));
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                if msg.message == LOCKS {
                    let _ = tx.send(Msg::Locks(read_locks()));
                }
            }
            UnhookWindowsHookEx(hook)
        }
    }

    const LOCKS: u32 = WM_APP;

    /// Windows sends every key here: all go on at once, never kept nor logged.
    /// Only the release counts, because the press arrives before its toggle is applied.
    /// Shift is included: a Windows setting makes it turn Caps Lock off.
    extern "system" fn on_key(code: i32, wp: WPARAM, lp: LPARAM) -> LRESULT {
        if code == HC_ACTION as i32 {
            // SAFETY: Windows gives a KBDLLHOOKSTRUCT with this code.
            let info = unsafe { &*(lp.0 as *const KBDLLHOOKSTRUCT) };
            let locks = [VK_CAPITAL, VK_NUMLOCK, VK_SCROLL, VK_LSHIFT, VK_RSHIFT];
            if info.flags.contains(LLKHF_UP) && locks.contains(&VIRTUAL_KEY(info.vkCode as u16)) {
                // Read from the loop, once this key has passed.
                let _ = unsafe {
                    PostThreadMessageW(GetCurrentThreadId(), LOCKS, WPARAM(0), LPARAM(0))
                };
            }
        }
        unsafe { CallNextHookEx(None, code, wp, lp) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn volume_changes_only_when_visible() {
        let mut slot = None;
        assert!(
            !update(&mut slot, Some(volume(0.5, false))),
            "first reading"
        );
        assert!(
            !update(&mut slot, Some(volume(0.4999, false))),
            "rounding noise"
        );
        assert!(update(&mut slot, Some(volume(0.51, false))));
        assert!(update(&mut slot, Some(volume(0.51, true))), "mute alone");
        assert!(!update(&mut slot, Some(volume(0.51, true))));
        assert_eq!(volume(1.2, false).percent, 100);
        assert_eq!(volume(f32::NAN, false).percent, 0);
    }

    #[test]
    fn battery_decoding() {
        let some = |percent, plugged, charging| {
            Some(Battery {
                percent,
                plugged,
                charging,
            })
        };
        assert_eq!(battery(0, 0, 57), some(57, false, false));
        assert_eq!(battery(1, 8 | 1, 80), some(80, true, true));
        assert_eq!(battery(1, 1, 100), some(100, true, false));
        assert_eq!(battery(1, 128, 255), None, "desktop PC");
        assert_eq!(battery(0, 0, 255), None, "level unknown");
        assert_eq!(
            battery(255, 255, 40),
            some(40, false, false),
            "flags unknown"
        );
    }

    #[test]
    fn each_lock_key_is_reported_alone() {
        let mut s = State::default();
        let mut locks = Locks {
            caps: false,
            num: true,
            scroll: false,
        };
        assert!(s.set_locks(locks).is_empty(), "first reading");
        locks.caps = true;
        assert_eq!(s.set_locks(locks), [Change::Caps]);
        assert!(s.set_locks(locks).is_empty());
        locks = Locks {
            caps: true,
            num: false,
            scroll: true,
        };
        assert_eq!(s.set_locks(locks), [Change::Num, Change::Scroll]);
    }

    #[test]
    fn volume_stays_in_range() {
        for (level, percent) in [(-0.2, 0), (0.0, 0), (1.0, 100), (f32::INFINITY, 100)] {
            assert_eq!(volume(level, false).percent, percent);
        }
    }

    #[test]
    fn battery_edge_values() {
        assert!(battery(0, 4, 3).is_some_and(|b| b.percent == 3 && !b.charging));
        assert!(battery(1, 8 | 2, 9).is_some_and(|b| b.charging && b.plugged));
        assert_eq!(battery(1, 0, 180), None, "level out of range");
    }

    #[test]
    fn a_device_that_goes_away_is_a_change() {
        let mut slot = Some(5);
        assert!(update(&mut slot, None));
        assert_eq!(slot, None);
        assert!(!update(&mut slot, None));
    }
}
