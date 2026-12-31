//! Reads what is playing from the Windows media sessions, on its own thread.

use crate::logic::{self, Action};
use crate::music::{self, Asked, Filter};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows::Foundation::{IAsyncOperation, TypedEventHandler};
use windows::Media::Control::*;
use windows::Storage::Streams::DataReader;
use windows::Win32::Foundation::{CloseHandle, RPC_E_CALL_CANCELED};
use windows::Win32::System::Com::CoTaskMemFree;
use windows::Win32::System::Services::*;
use windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime;
use windows::Win32::System::Threading::{OpenProcess, PROCESS_TERMINATE, TerminateProcess};
use windows::Win32::System::WinRT::{RO_INIT_MULTITHREADED, RoInitialize};
use windows::Win32::UI::Shell::{IShellItem, SHCreateItemFromParsingName, SIGDN_NORMALDISPLAY};
use windows::core::{Error, HSTRING, Result};

const TICKS: f64 = 10_000_000.0;
/// Before asking Windows again after it failed to answer.
const RETRY: Duration = Duration::from_secs(30);

/// The one of the island, for the bar.
static MAIN: Mutex<Option<Media>> = Mutex::new(None);

#[derive(Clone, Default)]
pub struct Track {
    pub title: String,
    pub artist: String,
    /// How Windows calls the app that plays it.
    pub app: String,
    pub playing: bool,
    pub duration: f64,
    pub cover: Arc<Vec<u8>>,
    /// Changes with each new cover, so the renderer knows when to decode again.
    pub cover_id: u64,
    pub reported: f64,
    reported_at: i64,
    rate: f64,
    asked: Option<Asked>,
}

impl Track {
    pub fn position(&self) -> f64 {
        let age = (now() - self.reported_at) as f64 / TICKS;
        logic::position(self.reported, age, self.rate, self.playing, self.duration)
    }

    /// When to ask Windows again if it says nothing more: its media service hangs when a player
    /// does, and the music shown would then stay for ever.
    fn overdue(&self) -> Option<Instant> {
        let age = (now() - self.reported_at) as f64 / TICKS;
        let left = logic::overdue(self.reported, age, self.rate, self.playing, self.duration)?;
        Instant::now().checked_add(Duration::try_from_secs_f64(left).ok()?)
    }

    /// Shows a click at once: players take up to a second to tell that they paused.
    fn toggle(&mut self) {
        (self.reported, self.reported_at) = (self.position(), now());
        self.playing = !self.playing;
        self.asked = Some(Asked::now(self.playing));
    }
}

fn now() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    ((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64
}

enum Msg {
    Session,
    /// Another app than the one shown came, left, played or paused.
    Others,
    Filter(Filter),
    Properties,
    State,
    Do(Action),
}

#[derive(Clone)]
pub struct Media {
    pub track: Arc<Mutex<Option<Track>>>,
    tx: Sender<Msg>,
    notify: Arc<dyn Fn() + Send + Sync>,
}

/// Of what the island shows. False when it shows nothing.
pub fn play_pause() -> bool {
    press(Action::PlayPause)
}

/// The same with any of its buttons.
pub fn press(action: Action) -> bool {
    let media = MAIN.lock().unwrap().clone();
    let Some(media) = media.filter(|m| m.track.lock().unwrap().is_some()) else {
        return false;
    };
    media.send(action);
    true
}

impl Media {
    /// `notify` runs after each change, on the media thread or on the one that calls `send`.
    pub fn start(filter: Filter, notify: impl Fn() + Send + Sync + 'static) -> Media {
        let notify: Arc<dyn Fn() + Send + Sync> = Arc::new(notify);
        let tell = Arc::clone(&notify);
        let (tx, rx) = channel();
        let track = Arc::new(Mutex::new(None));
        let (shared, events) = (track.clone(), tx.clone());
        std::thread::spawn(move || {
            unsafe {
                let _ = RoInitialize(RO_INIT_MULTITHREADED);
            }
            let mut filter = filter;
            let mut told = false;
            loop {
                let mut connected = false;
                if let Err(e) = run(&shared, &events, &rx, &mut filter, &*tell, &mut connected)
                    && !std::mem::replace(&mut told, true)
                {
                    crate::log(&format!("media: Windows does not answer: {e}"));
                    // What a hung service ends with, after ten seconds. Once: `told` is set.
                    if !connected && e.code() == RPC_E_CALL_CANCELED {
                        let ended = end_service();
                        crate::log(&format!("media: service ended: {ended:?}"));
                    }
                }
                if connected {
                    told = false;
                } else {
                    *shared.lock().unwrap() = None;
                    tell();
                }
                let wait = if connected {
                    Duration::from_secs(1)
                } else {
                    RETRY
                };
                let until = Instant::now() + wait;
                // The clicks of that time are for a session that is gone.
                while let Ok(msg) = rx.recv_timeout(until.saturating_duration_since(Instant::now()))
                {
                    if let Msg::Filter(new) = msg {
                        filter = new;
                    }
                }
            }
        });
        let media = Media { track, tx, notify };
        *MAIN.lock().unwrap() = Some(media.clone());
        media
    }

    pub fn set_filter(&self, filter: Filter) {
        let _ = self.tx.send(Msg::Filter(filter));
    }

    pub fn send(&self, action: Action) {
        if let Action::PlayPause = action {
            if let Some(t) = self.track.lock().unwrap().as_mut() {
                t.toggle();
            }
            (self.notify)();
        }
        let _ = self.tx.send(Msg::Do(action));
    }
}

type Session = GlobalSystemMediaTransportControlsSession;

/// Ends the media service of Windows, which only tells what plays: Windows starts it again when
/// it is asked. It runs as the user, so this takes no administrator. True if it was ended.
fn end_service() -> Result<bool> {
    unsafe {
        let manager = OpenSCManagerW(None, None, SC_MANAGER_ENUMERATE_SERVICE)?;
        let list = |buffer: Option<&mut [u8]>, needed: &mut u32, count: &mut u32| {
            EnumServicesStatusExW(
                manager,
                SC_ENUM_PROCESS_INFO,
                // All types: those of a user are in none of the usual groups.
                ENUM_SERVICE_TYPE(0x3FF),
                SERVICE_ACTIVE,
                buffer,
                needed,
                count,
                None,
                None,
            )
        };
        let (mut needed, mut count) = (0, 0);
        let _ = list(None, &mut needed, &mut count);
        // Room for services started in between. `u64` for the alignment of the entries.
        let mut room = vec![0u64; needed as usize / 8 + 512];
        let bytes = std::slice::from_raw_parts_mut(room.as_mut_ptr().cast(), room.len() * 8);
        let listed = list(Some(bytes), &mut needed, &mut count);
        let _ = CloseServiceHandle(manager);
        listed?;
        let all: &[ENUM_SERVICE_STATUS_PROCESSW] =
            std::slice::from_raw_parts(room.as_ptr().cast(), count as usize);
        let pid = |s: &ENUM_SERVICE_STATUS_PROCESSW| s.ServiceStatusProcess.dwProcessId;
        let mut ended = false;
        for s in all {
            let name = s.lpServiceName.to_string().unwrap_or_default();
            // Its name ends with a number that changes with each sign-in. A process that also holds
            // another service is left alone.
            if name.starts_with("NPSMSvc_")
                && pid(s) != 0
                && all.iter().filter(|o| pid(o) == pid(s)).count() == 1
                && let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, pid(s))
            {
                ended |= TerminateProcess(process, 0).is_ok();
                let _ = CloseHandle(process);
            }
        }
        Ok(ended)
    }
}

/// Follows the sessions until Windows has to be asked again from the start.
fn run(
    shared: &Mutex<Option<Track>>,
    tx: &Sender<Msg>,
    rx: &Receiver<Msg>,
    filter: &mut Filter,
    notify: &dyn Fn(),
    connected: &mut bool,
) -> Result<()> {
    let manager = GlobalSystemMediaTransportControlsSessionManager::RequestAsync()?.join()?;
    let on_session = tx.clone();
    let _registration = manager.CurrentSessionChanged(&TypedEventHandler::new(move |_, _| {
        let _ = on_session.send(Msg::Session);
        Ok(())
    }))?;

    let on_others = tx.clone();
    let _others = manager.SessionsChanged(&TypedEventHandler::new(move |_, _| {
        let _ = on_others.send(Msg::Others);
        Ok(())
    }))?;

    *connected = true;

    let mut session: Option<Session> = None;
    // Those of the other sessions, while one may have to take the place of a hidden one.
    let mut plays = vec![];
    // Dropping these registrations unsubscribes from the previous session.
    let mut registrations = None;
    let mut cover_id = 0;
    let mut _doing = None;
    let _ = tx.send(Msg::Session);
    loop {
        let (asked, overdue) = shared
            .lock()
            .unwrap()
            .as_ref()
            .map_or((None, None), |t| (t.asked, t.overdue()));
        let msg = match asked.map(|a| a.until).or(overdue) {
            Some(until) => match rx.recv_timeout(until.saturating_duration_since(Instant::now())) {
                Err(RecvTimeoutError::Timeout) if asked.is_none() => return Ok(()),
                Err(RecvTimeoutError::Timeout) => {
                    if let Some(t) = shared.lock().unwrap().as_mut() {
                        t.asked = None;
                    }
                    Msg::State
                }
                Err(RecvTimeoutError::Disconnected) => break,
                Ok(msg) => msg,
            },
            None => match rx.recv() {
                Ok(msg) => msg,
                Err(_) => break,
            },
        };
        match msg {
            Msg::Others if filter.is_open() => continue,
            Msg::Session | Msg::Others | Msg::Filter(_) => {
                if let Msg::Filter(new) = msg {
                    *filter = new;
                }
                drop(registrations.take());
                plays.clear();
                session = match manager.GetCurrentSession() {
                    Ok(s) => Some(s),
                    // Nothing plays: an empty answer, which is no failure.
                    Err(e) if e.code().is_ok() => None,
                    Err(e) => return Err(e),
                };
                if !filter.is_open() && !session.as_ref().is_some_and(|s| allowed(filter, s)) {
                    let all = sessions(&manager);
                    plays.extend(all.iter().filter_map(|s| on_play(s, tx).ok()));
                    session = choose(filter, all);
                }
                if let Some(s) = &session {
                    registrations = subscribe(s, tx).ok();
                }
                refresh(session.as_ref(), shared, &mut cover_id);
            }
            Msg::Properties => refresh(session.as_ref(), shared, &mut cover_id),
            Msg::State => {
                // Read without the lock: a player that hangs would freeze the island with it.
                let shown = shared.lock().unwrap().clone();
                if let (Some(s), Some(mut t)) = (&session, shown) {
                    let clicked = t.asked.map(|a| a.at);
                    let read = read_state(s, &mut t);
                    if let Some(shown) = shared.lock().unwrap().as_mut()
                        // A click since then: its own answer comes.
                        && shown.asked.map(|a| a.at) == clicked
                    {
                        *shown = t;
                    }
                    read?;
                }
            }
            Msg::Do(action) => {
                let (duration, asked) = shared
                    .lock()
                    .unwrap()
                    .as_ref()
                    .map_or((0.0, None), |t| (t.duration, t.asked));
                if let Some(s) = &session {
                    // A player may refuse a command: it then simply does nothing. Its answer can
                    // take seconds, or say no to what it does: nobody waits for it.
                    _doing = act(s, action, duration, asked).ok();
                }
            }
        }
        notify();
    }
    Ok(())
}

fn sessions(manager: &GlobalSystemMediaTransportControlsSessionManager) -> Vec<Session> {
    let all = manager.GetSessions();
    all.map_or(vec![], |all| all.into_iter().collect())
}

fn on_play(s: &Session, tx: &Sender<Msg>) -> Result<impl Sized + use<>> {
    let tx = tx.clone();
    s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
        let _ = tx.send(Msg::Others);
        Ok(())
    }))
}

fn allowed(filter: &Filter, s: &Session) -> bool {
    let id = s.SourceAppUserModelId().unwrap_or_default();
    filter.allows(&id.to_string_lossy(), || app_name(&id).unwrap_or_default())
}

/// The name the Start menu gives to an app.
fn app_name(id: &HSTRING) -> Result<String> {
    unsafe {
        let path = HSTRING::from(format!("shell:AppsFolder\\{}", id.to_string_lossy()));
        let item: IShellItem = SHCreateItemFromParsingName(&path, None)?;
        let raw = item.GetDisplayName(SIGDN_NORMALDISPLAY)?;
        let name = raw.to_string().unwrap_or_default();
        CoTaskMemFree(Some(raw.0.cast()));
        Ok(name)
    }
}

/// The session to show when the filter hides the one Windows prefers.
fn choose(filter: &Filter, mut all: Vec<Session>) -> Option<Session> {
    all.retain(|s| allowed(filter, s));
    let playing: Vec<_> = all.iter().map(|s| playing(s).unwrap_or(false)).collect();
    music::pick(&playing).map(|i| all.swap_remove(i))
}

fn playing(s: &Session) -> Result<bool> {
    let status = s.GetPlaybackInfo()?.PlaybackStatus()?;
    Ok(status == GlobalSystemMediaTransportControlsSessionPlaybackStatus::Playing)
}

fn subscribe(s: &Session, tx: &Sender<Msg>) -> Result<impl Sized + use<>> {
    let (a, b, c) = (tx.clone(), tx.clone(), tx.clone());
    Ok((
        s.MediaPropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = a.send(Msg::Properties);
            Ok(())
        }))?,
        s.PlaybackInfoChanged(&TypedEventHandler::new(move |_, _| {
            let _ = b.send(Msg::State);
            Ok(())
        }))?,
        s.TimelinePropertiesChanged(&TypedEventHandler::new(move |_, _| {
            let _ = c.send(Msg::State);
            Ok(())
        }))?,
    ))
}

fn refresh(session: Option<&Session>, shared: &Mutex<Option<Track>>, cover_id: &mut u64) {
    let mut track = session.and_then(|s| read_track(s, cover_id).ok());
    let mut shown = shared.lock().unwrap();
    // A click while this was read, of the same music.
    if let (Some(new), Some(old)) = (&mut track, &*shown)
        && (&new.app, &new.title) == (&old.app, &old.title)
        && let Some(mut asked) = old.asked
    {
        let held = asked.holds(new.playing, Instant::now());
        new.asked = Some(asked);
        if held {
            new.playing = asked.playing;
            (new.reported, new.reported_at) = (old.reported, old.reported_at);
        }
    }
    *shown = track;
}

fn read_track(s: &Session, cover_id: &mut u64) -> Result<Track> {
    let p = s.TryGetMediaPropertiesAsync()?.join()?;
    *cover_id += 1;
    let mut t = Track {
        title: p.Title()?.to_string_lossy(),
        artist: p.Artist()?.to_string_lossy(),
        app: s
            .SourceAppUserModelId()
            .unwrap_or_default()
            .to_string_lossy(),
        cover: Arc::new(read_cover(&p).unwrap_or_default()),
        cover_id: *cover_id,
        rate: 1.0,
        ..Default::default()
    };
    read_state(s, &mut t)?;
    Ok(t)
}

fn read_cover(p: &GlobalSystemMediaTransportControlsSessionMediaProperties) -> Result<Vec<u8>> {
    // The picture comes from another app: refuse an absurd size.
    const MAX: u64 = 16 << 20;
    let stream = p.Thumbnail()?.OpenReadAsync()?.join()?;
    let size = stream.Size()?;
    if size > MAX {
        return Ok(Vec::new());
    }
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    let loaded = reader.LoadAsync(size as u32)?.join()?;
    let mut bytes = vec![0; loaded as usize];
    reader.ReadBytes(&mut bytes)?;
    Ok(bytes)
}

fn read_state(s: &Session, t: &mut Track) -> Result<()> {
    let real = playing(s)?;
    if let Some(asked) = &mut t.asked {
        let status = s.GetPlaybackInfo()?.PlaybackStatus()?.0;
        let (want, late) = (asked.playing, asked.at.elapsed().as_millis());
        crate::log(&format!(
            "music: asked to play {want}, status {status} after {late} ms"
        ));
        if asked.holds(real, Instant::now()) {
            return Ok(());
        }
    }
    // A player that gives no position: what we counted goes on.
    let counted = t.position();
    let info = s.GetPlaybackInfo()?;
    t.playing = real;
    t.rate = info.PlaybackRate().and_then(|r| r.Value()).unwrap_or(1.0);
    let line = s.GetTimelineProperties()?;
    let start = line.StartTime()?.duration;
    t.duration = (line.EndTime()?.duration - start) as f64 / TICKS;
    t.reported = (line.Position()?.duration - start) as f64 / TICKS;
    t.reported_at = line.LastUpdatedTime()?.universal_time;
    if t.reported_at <= 0 {
        (t.reported, t.reported_at) = (counted, now());
    }
    Ok(())
}

fn act(
    s: &Session,
    action: Action,
    duration: f64,
    asked: Option<Asked>,
) -> Result<IAsyncOperation<bool>> {
    match action {
        Action::Previous => s.TrySkipPreviousAsync(),
        Action::PlayPause => {
            let controls = s.GetPlaybackInfo()?.Controls()?;
            // What the user saw, also when the player is late.
            match asked.map(|a| a.playing) {
                Some(true) if controls.IsPlayEnabled()? => s.TryPlayAsync(),
                Some(false) if controls.IsPauseEnabled()? => s.TryPauseAsync(),
                _ => s.TryTogglePlayPauseAsync(),
            }
        }
        Action::Next => s.TrySkipNextAsync(),
        // A click where the bar would be, of a track of unknown length.
        Action::Seek(_) if duration <= 0.0 => Err(Error::empty()),
        Action::Seek(f) => {
            let start = s.GetTimelineProperties()?.StartTime()?.duration;
            let ticks = start + (f as f64 * duration * TICKS) as i64;
            s.TryChangePlaybackPositionAsync(ticks)
        }
    }
}

/// `--probe-media`: logs for 90 seconds which app the island would show, without what it plays.
pub fn probe() {
    let (tx, rx) = channel();
    let media = Media::start(Filter::default(), move || {
        let _ = tx.send(());
    });
    let end = Instant::now() + Duration::from_secs(90);
    let mut last = None;
    while rx
        .recv_timeout(end.saturating_duration_since(Instant::now()))
        .is_ok()
    {
        let track = media.track.lock().unwrap();
        let seen = track.as_ref().map(|t| (t.app.clone(), t.playing));
        if last.as_ref() != Some(&seen) {
            crate::log(&format!("media: {seen:?}"));
            last = Some(seen);
        }
    }
}
