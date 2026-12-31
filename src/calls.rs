//! Microphone cut for every app at once, call timer, and tests of the microphone and speakers.
//!
//! No sound goes through this code: levels come from the meters of Windows, and nothing is kept.
//! The camera preview is in `camera`.

use crate::privacy::{Sensor, Use};
use std::time::{Duration, Instant};

#[derive(Clone, Debug, PartialEq)]
pub struct Call {
    pub app: String,
    pub since: Instant,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alert {
    /// Someone talks near the microphone while it is off.
    Speaking,
    /// An app listens while the microphone is off.
    Listening,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    /// Whether every microphone is off, `None` without any microphone.
    pub muted: Option<bool>,
    /// Apps that use the microphone, the oldest first, without the ignored ones.
    pub calls: Vec<Call>,
    /// Only while muted and in a call.
    pub alert: Option<Alert>,
    /// During the microphone test, 0 to 1.
    pub level: Option<f32>,
    /// The last microphone test could not start: no microphone, or Windows refuses it.
    pub test_failed: bool,
}

pub struct Texts {
    pub muted: &'static str,
    pub live: &'static str,
    pub speaking: &'static str,
    pub listening: &'static str,
    pub ignore: &'static str,
}

pub fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            muted: "Micro coupé",
            live: "Micro actif",
            speaking: "Tu parles, mais le micro est coupé",
            listening: "Une app écoute, mais le micro est coupé",
            ignore: "Ignorer cette app",
        }
    } else {
        &Texts {
            muted: "Microphone muted",
            live: "Microphone on",
            speaking: "You are talking, but the microphone is muted",
            listening: "An app is listening, but the microphone is muted",
            ignore: "Ignore this app",
        }
    }
}

/// "12:05", or "1:02:05" from one hour on.
pub fn clock(time: Duration) -> String {
    let s = time.as_secs();
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// Which microphones this app turned off, so that only these are turned on again.
#[derive(Clone, Debug, Default, PartialEq)]
struct Held {
    /// The user wants silence: new microphones are turned off too.
    silent: bool,
    /// Turned off by this app. Kept on disk, and while unplugged, until turned on again.
    ids: Vec<String>,
    /// Those already seen since the silence began.
    seen: Vec<String>,
}

/// An active microphone: its id, and whether it is off.
type Mic = (String, bool);

impl Held {
    /// Ids to turn off now, after `ids` is saved.
    fn silence(&mut self, mics: &[Mic]) -> Vec<String> {
        self.silent = true;
        let mut off = Vec::new();
        for (id, muted) in mics {
            if !self.seen.contains(id) {
                self.seen.push(id.clone());
            }
            if !muted {
                off.push(id.clone());
                if !self.ids.contains(id) {
                    self.ids.push(id.clone());
                }
            }
        }
        off
    }

    /// Ids to turn on now. Each leaves `ids` once it is done.
    fn release(&mut self, mics: &[Mic]) -> Vec<String> {
        self.silent = false;
        self.seen.clear();
        mics.iter()
            .filter(|(id, _)| self.ids.contains(id))
            .map(|(id, _)| id.clone())
            .collect()
    }

    /// Someone turned a microphone on elsewhere: the silence is over.
    fn broken(&self, mics: &[Mic]) -> bool {
        self.silent && mics.iter().any(|(id, m)| !m && self.seen.contains(id))
    }
}

/// Keeps the start of the calls that go on.
fn follow(calls: &mut Vec<Call>, apps: &[String], now: Instant) {
    calls.retain(|c| apps.contains(&c.app));
    for app in apps {
        if !calls.iter().any(|c| c.app == *app) {
            calls.push(Call {
                app: app.clone(),
                since: now,
            });
        }
    }
}

/// Tells speech from a click or a knock on the desk.
// shortcut: a fixed level, learn the background noise of the room if it gives false alerts
#[derive(Default)]
struct Voice {
    /// The last readings, one bit each.
    loud: u8,
    until: Option<Instant>,
}

/// Time between two readings of the meters.
const TALK: Duration = Duration::from_millis(200);
const TEST: Duration = Duration::from_millis(50);
/// A forgotten test must not keep the microphone open.
const TEST_END: Duration = Duration::from_secs(60);

impl Voice {
    fn hear(&mut self, peak: f32, now: Instant) -> bool {
        self.loud = self.loud << 1 | u8::from(peak > 0.05);
        if (self.loud & 0b11111).count_ones() >= 3 {
            self.until = Some(now + Duration::from_secs(3));
        }
        self.until.is_some_and(|end| now < end)
    }
}

/// Two short notes, as a WAV file.
fn chime() -> Vec<u8> {
    const RATE: u32 = 48_000;
    const NOTE: u32 = RATE / 4;
    let size = NOTE * 2 * 2;
    let mut wav = Vec::with_capacity(44 + size as usize);
    wav.extend(b"RIFF");
    wav.extend((36 + size).to_le_bytes());
    wav.extend(b"WAVEfmt ");
    wav.extend(16u32.to_le_bytes());
    // PCM, one channel.
    wav.extend([1, 0, 1, 0]);
    wav.extend(RATE.to_le_bytes());
    wav.extend((RATE * 2).to_le_bytes());
    // Two bytes a sample, 16 bits.
    wav.extend([2, 0, 16, 0]);
    wav.extend(b"data");
    wav.extend(size.to_le_bytes());
    for pitch in [523.25, 783.99] {
        for i in 0..NOTE {
            let t = i as f32 / RATE as f32;
            // Rises and falls to zero: a sudden edge would click.
            let shape = (std::f32::consts::PI * i as f32 / NOTE as f32).sin();
            let sample = (std::f32::consts::TAU * pitch * t).sin() * shape * 0.25;
            wav.extend(((sample * i16::MAX as f32) as i16).to_le_bytes());
        }
    }
    wav
}

/// One item a line. The file is the app's own, yet may hold anything.
fn lines(text: &str) -> Vec<String> {
    let lines = text.lines().map(str::trim);
    lines
        .filter(|l| !l.is_empty() && l.len() <= 1024)
        .take(256)
        .map(String::from)
        .collect()
}

fn same_app(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

#[cfg(windows)]
pub use win::{Calls, load, play_chime, probe, save};

#[cfg(windows)]
mod win {
    use super::*;
    use crate::{devices, store};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex, OnceLock};
    use windows::Win32::Media::Audio::Endpoints::*;
    use windows::Win32::Media::Audio::*;
    use windows::Win32::System::Com::*;
    use windows::core::{PCWSTR, Result, implement};

    /// Microphones to turn on again, for the next start if this one ends badly.
    const HELD: &str = "muted-microphones.txt";
    const IGNORED: &str = "ignored-call-apps.txt";

    enum Msg {
        /// A microphone came, left, or was turned on or off.
        Devices,
        Volume,
        Toggle,
        Uses(Vec<String>),
        Ignore(String, bool),
        Test(bool),
        /// Answers once the microphones are as they were.
        Stop(Sender<()>),
    }

    pub struct Calls {
        state: Arc<Mutex<State>>,
        ignored: Arc<Mutex<Vec<String>>>,
        tx: Sender<Msg>,
    }

    impl Calls {
        /// `notify` runs on the calls thread after each change, 20 times a second during a test.
        /// Turns on again what a previous run left off by accident.
        pub fn start(notify: impl Fn() + Send + 'static) -> Calls {
            let state = Arc::new(Mutex::new(State::default()));
            let ignored = Arc::new(Mutex::new(load(IGNORED)));
            let (tx, rx) = channel();
            let (shared, list, events) = (state.clone(), ignored.clone(), tx.clone());
            std::thread::spawn(move || run(&shared, &list, &events, &rx, notify));
            Calls { state, ignored, tx }
        }

        pub fn state(&self) -> State {
            self.state.lock().unwrap().clone()
        }

        /// Turns every microphone off, or puts each back as it was.
        pub fn toggle_mic(&self) {
            self.send(Msg::Toggle);
        }

        /// To be called with `Privacy::uses` each time it changes.
        pub fn set_uses(&self, uses: &[Use]) {
            let apps = uses.iter().filter(|u| u.sensor == Sensor::Microphone);
            self.send(Msg::Uses(apps.map(|u| u.app.clone()).collect()));
        }

        /// Apps that never count as a call.
        pub fn ignored(&self) -> Vec<String> {
            self.ignored.lock().unwrap().clone()
        }

        pub fn ignore(&self, app: &str, ignored: bool) {
            self.send(Msg::Ignore(app.into(), ignored));
        }

        /// Opens the microphone and shows its level in `State::level`, for a minute at most.
        pub fn test_mic(&self, on: bool) {
            self.send(Msg::Test(on));
        }

        fn send(&self, msg: Msg) {
            let _ = self.tx.send(msg);
        }
    }

    impl Drop for Calls {
        /// Waits until the microphones are back, before the process ends.
        fn drop(&mut self) {
            let (done, wait) = channel();
            self.send(Msg::Stop(done));
            let _ = wait.recv_timeout(Duration::from_secs(2));
        }
    }

    /// A short sound on the default output.
    pub fn play_chime() {
        // Windows reads it while it plays: it has to stay.
        static CHIME: OnceLock<Vec<u8>> = OnceLock::new();
        let wav = CHIME.get_or_init(chime);
        let _ = unsafe { PlaySoundW(PCWSTR(wav.as_ptr().cast()), None, SND_MEMORY | SND_ASYNC) };
    }

    pub fn load(name: &str) -> Vec<String> {
        store::path(name)
            .and_then(|p| std::fs::read(p).ok())
            .map_or(Vec::new(), |b| lines(&String::from_utf8_lossy(&b)))
    }

    pub fn save(name: &str, list: &[String]) {
        if let Some(path) = store::path(name)
            && let Err(e) = store::replace_file(&path, list.join("\n").as_bytes())
        {
            crate::log(&format!("{name} not saved: {e}"));
        }
    }

    /// Runs on a Windows audio thread: it only passes the news on.
    #[implement(IAudioEndpointVolumeCallback)]
    struct Callback(Sender<Msg>);

    impl IAudioEndpointVolumeCallback_Impl for Callback_Impl {
        fn OnNotify(&self, _: *mut AUDIO_VOLUME_NOTIFICATION_DATA) -> Result<()> {
            let _ = self.0.send(Msg::Volume);
            Ok(())
        }
    }

    struct Microphone {
        id: String,
        endpoint: IAudioEndpointVolume,
        /// Reads the sound before the mute, so it still moves while the microphone is off.
        meter: IAudioMeterInformation,
        callback: IAudioEndpointVolumeCallback,
    }

    impl Microphone {
        fn open(device: &IMMDevice, tx: &Sender<Msg>) -> Result<Microphone> {
            unsafe {
                let endpoint: IAudioEndpointVolume = device.Activate(CLSCTX_ALL, None)?;
                let meter = device.Activate(CLSCTX_ALL, None)?;
                let callback: IAudioEndpointVolumeCallback = Callback(tx.clone()).into();
                endpoint.RegisterControlChangeNotify(&callback)?;
                Ok(Microphone {
                    id: devices::id(device)?,
                    endpoint,
                    meter,
                    callback,
                })
            }
        }

        fn mute(&self, off: bool) -> bool {
            unsafe { self.endpoint.SetMute(off, std::ptr::null()) }
                .inspect_err(|e| crate::log(&format!("microphone not changed: {e}")))
                .is_ok()
        }

        fn peak(&self) -> f32 {
            unsafe { self.meter.GetPeakValue() }.unwrap_or(0.0)
        }
    }

    impl Drop for Microphone {
        fn drop(&mut self) {
            let _ = unsafe { self.endpoint.UnregisterControlChangeNotify(&self.callback) };
        }
    }

    fn open_all(all: Option<&devices::Devices>, tx: &Sender<Msg>) -> Vec<Microphone> {
        all.and_then(|a| a.active(eCapture).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(|d| Microphone::open(d, tx).ok())
            .collect()
    }

    fn read(mics: &[Microphone]) -> Vec<Mic> {
        mics.iter()
            .filter_map(|m| {
                let muted = unsafe { m.endpoint.GetMute() }.ok()?;
                Some((m.id.clone(), muted.as_bool()))
            })
            .collect()
    }

    fn silence(held: &mut Held, mics: &[Microphone]) {
        let before = held.ids.clone();
        let off = held.silence(&read(mics));
        // On disk first: a crash in between must not leave a microphone off for good.
        if held.ids != before {
            save(HELD, &held.ids);
        }
        for m in mics.iter().filter(|m| off.contains(&m.id)) {
            m.mute(true);
        }
    }

    fn release(held: &mut Held, mics: &[Microphone]) {
        let on = held.release(&read(mics));
        let before = held.ids.len();
        for m in mics.iter().filter(|m| on.contains(&m.id)) {
            if m.mute(false) {
                held.ids.retain(|id| *id != m.id);
            }
        }
        if held.ids.len() != before {
            save(HELD, &held.ids);
        }
    }

    /// A running capture makes the meter move. The sound itself is never read.
    struct Test {
        client: IAudioClient,
        id: String,
        end: Instant,
    }

    impl Test {
        fn start(all: &devices::Devices) -> Result<Test> {
            unsafe {
                let device = all.all.GetDefaultAudioEndpoint(eCapture, eConsole)?;
                let client: IAudioClient = device.Activate(CLSCTX_ALL, None)?;
                let format = client.GetMixFormat()?;
                let ready =
                    client.Initialize(AUDCLNT_SHAREMODE_SHARED, 0, 10_000_000, 0, format, None);
                CoTaskMemFree(Some(format as *const _));
                ready?;
                client.Start()?;
                Ok(Test {
                    client,
                    id: devices::id(&device)?,
                    end: Instant::now() + TEST_END,
                })
            }
        }
    }

    impl Drop for Test {
        fn drop(&mut self) {
            let _ = unsafe { self.client.Stop() };
        }
    }

    fn run(
        shared: &Mutex<State>,
        ignored: &Mutex<Vec<String>>,
        tx: &Sender<Msg>,
        rx: &Receiver<Msg>,
        notify: impl Fn(),
    ) {
        // Fails only if the thread already has COM, and this thread is ours.
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let news = tx.clone();
        let all = devices::Devices::watch(move || _ = news.send(Msg::Devices))
            .inspect_err(|e| crate::log(&format!("no microphones: {e}")))
            .ok();
        // This app opens the microphone for its test: that is not a call.
        let me = std::env::current_exe()
            .ok()
            .and_then(|p| Some(p.file_stem()?.to_string_lossy().into_owned()))
            .unwrap_or_default();
        let mut mics = open_all(all.as_ref(), tx);
        let mut held = Held {
            ids: load(HELD),
            ..Default::default()
        };
        release(&mut held, &mics);
        let mut apps: Vec<String> = Vec::new();
        let mut calls = Vec::new();
        let mut test: Option<Test> = None;
        let mut test_failed = false;
        let mut voice = Voice::default();

        loop {
            let muted = {
                let read = read(&mics);
                (!read.is_empty()).then(|| read.iter().all(|(_, off)| *off))
            };
            // The meters give no event: they are read only while someone needs them.
            let listening = muted == Some(true) && !calls.is_empty();
            let mut new = State {
                muted,
                calls: calls.clone(),
                alert: None,
                level: None,
                test_failed,
            };
            if listening {
                let peak = mics.iter().map(Microphone::peak).fold(0.0, f32::max);
                new.alert = Some(if voice.hear(peak, Instant::now()) {
                    Alert::Speaking
                } else {
                    Alert::Listening
                });
            } else {
                voice = Voice::default();
            }
            if let Some(t) = &test {
                let mic = mics.iter().find(|m| m.id == t.id);
                new.level = Some(mic.map_or(0.0, Microphone::peak).clamp(0.0, 1.0));
            }
            let changed = {
                let mut state = shared.lock().unwrap();
                let changed = *state != new;
                *state = new;
                changed
            };
            if changed {
                notify();
            }

            let msg = if test.is_some() || listening {
                match rx.recv_timeout(if test.is_some() { TEST } else { TALK }) {
                    Ok(msg) => msg,
                    Err(RecvTimeoutError::Timeout) => {
                        test = test.filter(|t| Instant::now() < t.end);
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            } else {
                match rx.recv() {
                    Ok(msg) => msg,
                    Err(_) => return,
                }
            };
            match msg {
                Msg::Devices => {
                    // The old ones first, or their callbacks would come twice.
                    mics.clear();
                    mics = open_all(all.as_ref(), tx);
                    if held.silent && !held.broken(&read(&mics)) {
                        silence(&mut held, &mics);
                    } else {
                        // One that was unplugged while off gets its sound back here.
                        release(&mut held, &mics);
                    }
                }
                Msg::Volume => {
                    if held.broken(&read(&mics)) {
                        release(&mut held, &mics);
                    }
                }
                Msg::Toggle => {
                    let now = read(&mics);
                    if held.silent {
                        release(&mut held, &mics);
                    } else if now.iter().any(|(_, off)| !off) {
                        silence(&mut held, &mics);
                    } else {
                        // All off, and not by this app: the user asks for the one in use.
                        let id = all.as_ref().and_then(|a| a.default_id(eCapture));
                        for m in mics.iter().filter(|m| Some(&m.id) == id.as_ref()) {
                            m.mute(false);
                        }
                    }
                }
                Msg::Uses(new) => apps = new,
                Msg::Ignore(app, on) => {
                    let mut list = ignored.lock().unwrap();
                    list.retain(|a| !same_app(a, &app));
                    if on {
                        list.push(app);
                    }
                    save(IGNORED, &list);
                }
                Msg::Test(on) => {
                    test = None;
                    test_failed = false;
                    if on {
                        test = all.as_ref().and_then(|a| {
                            Test::start(a)
                                .inspect_err(|e| crate::log(&format!("microphone test: {e}")))
                                .ok()
                        });
                        test_failed = test.is_none();
                    }
                }
                Msg::Stop(done) => {
                    release(&mut held, &mics);
                    drop(test);
                    let _ = done.send(());
                    return;
                }
            }
            let counted: Vec<String> = {
                let ignored = ignored.lock().unwrap();
                let skip = |a: &String| same_app(a, &me) || ignored.iter().any(|i| same_app(i, a));
                apps.iter().filter(|a| !skip(a)).cloned().collect()
            };
            follow(&mut calls, &counted, Instant::now());
        }
    }

    /// `--probe-calls`: mutes for a few seconds, then checks that all is as before. Plays a sound,
    /// tests the microphone and shows the camera. Records and names nothing.
    pub fn probe() {
        let log = |line: String| crate::log(&format!("calls probe: {line}"));
        let pause = |ms| std::thread::sleep(Duration::from_millis(ms));
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let look = || {
            let all = devices::Devices::watch(|| ()).ok();
            read(&open_all(all.as_ref(), &channel().0))
        };
        let count = |mics: &[Mic]| {
            let off = mics.iter().filter(|m| m.1).count();
            format!("{} microphones, {off} off", mics.len())
        };
        let c = Calls::start(|| ());
        pause(1000);
        let before = look();
        log(count(&before));
        if before.iter().any(|m| !m.1) {
            c.toggle_mic();
            // Keeps the microphone open, so that its meter moves, as an app in a call does.
            c.test_mic(true);
            pause(500);
            log(format!("muted: {}, {:?}", count(&look()), c.state().muted));
            let mut top = 0f32;
            for _ in 0..80 {
                pause(50);
                top = top.max(c.state().level.unwrap_or(0.0));
            }
            // Above 0.05 if someone talked: the "you are talking" alert then works on this PC.
            log(format!("highest level while muted, 4 s: {top:.3}"));
            c.test_mic(false);
            c.toggle_mic();
            pause(500);
            log(format!("exactly as before: {}", look() == before));
            // Muted again, then the end of the app must do the same.
            c.toggle_mic();
            pause(500);
        }
        log(format!("muted before the end: {}", count(&look())));
        c.test_mic(true);
        pause(3000);
        let s = c.state();
        log(format!(
            "test level {:?}, failed {}",
            s.level, s.test_failed
        ));
        drop(c);
        log(format!("as before after the end: {}", look() == before));
        play_chime();
        pause(800);
        let camera = crate::camera::Camera::open(200, 200, true);
        pause(5000);
        log(format!("camera: {}", camera.report()));
        drop(camera);
        log("done".into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mics(list: &[(&str, bool)]) -> Vec<Mic> {
        list.iter()
            .map(|(id, off)| (id.to_string(), *off))
            .collect()
    }

    #[test]
    fn only_what_was_on_comes_back() {
        let mut h = Held::default();
        let before = mics(&[("a", false), ("b", true)]);
        assert_eq!(h.silence(&before), ["a"]);
        let during = mics(&[("a", true), ("b", true)]);
        assert!(!h.broken(&during));
        assert_eq!(h.release(&during), ["a"], "b was off before");
        assert!(!h.silent);
    }

    #[test]
    fn a_microphone_plugged_in_later_is_silenced_too() {
        let mut h = Held::default();
        h.silence(&mics(&[("a", false)]));
        let later = mics(&[("a", true), ("c", false)]);
        assert!(!h.broken(&later), "new, not turned on by someone");
        assert_eq!(h.silence(&later), ["c"]);
        assert_eq!(h.release(&mics(&[("a", true), ("c", true)])), ["a", "c"]);
    }

    #[test]
    fn turning_one_on_elsewhere_ends_the_silence() {
        let mut h = Held::default();
        h.silence(&mics(&[("a", false), ("b", true)]));
        assert!(h.broken(&mics(&[("a", false), ("b", true)])));
        assert!(h.broken(&mics(&[("a", true), ("b", false)])));
        h.release(&[]);
        assert!(!h.broken(&mics(&[("a", false)])), "no silence any more");
    }

    #[test]
    fn an_unplugged_microphone_is_remembered() {
        let mut h = Held::default();
        h.silence(&mics(&[("a", false), ("usb", false)]));
        assert_eq!(h.release(&mics(&[("a", true)])), ["a"]);
        h.ids.retain(|id| id != "a");
        assert_eq!(h.ids, ["usb"], "still to be turned on");
        assert_eq!(h.release(&mics(&[("a", false), ("usb", true)])), ["usb"]);
    }

    #[test]
    fn a_call_keeps_its_start() {
        let start = Instant::now();
        let later = start + Duration::from_secs(60);
        let (zoom, teams) = ("Zoom".to_string(), "Teams".to_string());
        let mut calls = Vec::new();
        follow(&mut calls, std::slice::from_ref(&zoom), start);
        follow(&mut calls, &[teams.clone(), zoom.clone()], later);
        assert_eq!((calls[0].app.as_str(), calls[0].since), ("Zoom", start));
        assert_eq!(calls[1].since, later);
        follow(&mut calls, &[teams], later);
        assert_eq!(calls.len(), 1);
        follow(&mut calls, &[], later);
        assert!(calls.is_empty());
    }

    #[test]
    fn speech_is_not_a_click() {
        let mut v = Voice::default();
        let start = Instant::now();
        let at = |n: u32| start + TALK * n;
        assert!(!v.hear(0.9, at(0)));
        for n in 1..8 {
            assert!(!v.hear(0.0, at(n)), "one click");
        }
        assert!(!v.hear(0.2, at(8)));
        assert!(!v.hear(0.0, at(9)));
        assert!(!v.hear(0.2, at(10)));
        assert!(v.hear(0.2, at(11)), "speech has short silences");
        assert!(v.hear(0.0, at(20)), "stays a moment");
        assert!(!v.hear(0.0, at(40)));
        assert!(!v.hear(f32::NAN, at(41)));
    }

    #[test]
    fn times_are_short() {
        for (seconds, shown) in [
            (0, "0:00"),
            (65, "1:05"),
            (3599, "59:59"),
            (3725, "1:02:05"),
        ] {
            assert_eq!(clock(Duration::from_secs(seconds)), shown);
        }
    }

    #[test]
    fn the_chime_is_a_whole_wav() {
        let wav = chime();
        let number = |at: usize| u32::from_le_bytes(wav[at..at + 4].try_into().unwrap()) as usize;
        assert_eq!(
            (&wav[..4], &wav[8..16], &wav[36..40]),
            (&b"RIFF"[..], &b"WAVEfmt "[..], &b"data"[..])
        );
        assert_eq!(number(4), wav.len() - 8);
        assert_eq!(number(40), wav.len() - 44);
        let samples = wav[44..]
            .chunks(2)
            .map(|s| i16::from_le_bytes([s[0], s[1]]));
        let top = samples.map(|s| s.unsigned_abs()).max().unwrap();
        assert!((7000..8300).contains(&top), "audible, not loud: {top}");
    }

    #[test]
    fn files_are_read_with_care() {
        assert_eq!(lines("a\r\n\n  b \n"), ["a", "b"]);
        assert_eq!(lines(&"x\n".repeat(1000)).len(), 256);
        assert!(lines(&"y".repeat(5000)).is_empty());
    }

    #[test]
    fn app_names_ignore_case() {
        assert!(same_app("ÉCOLE", "école"));
        assert!(!same_app("zoom", "zoomus"));
    }
}
