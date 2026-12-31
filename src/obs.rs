//! Follows and drives OBS Studio through its own WebSocket server (obs-websocket 5).

use crate::json::{Json, object, parse_json};
use crate::store;
use std::time::{Duration, Instant};

pub const PORT: u16 = 4455;
/// Scenes and outputs, among the kinds of events of OBS.
const EVENTS: f64 = (1 << 2 | 1 << 6) as f64;
const MAX_NAME: usize = 200;

#[derive(Clone, Debug, PartialEq)]
pub struct Settings {
    pub on: bool,
    pub port: u16,
    /// Another computer. Its link is not encrypted, but the password itself never travels.
    pub remote: Option<String>,
}

impl Default for Settings {
    fn default() -> Settings {
        Settings {
            on: false,
            port: PORT,
            remote: None,
        }
    }
}

impl Settings {
    pub fn load() -> Settings {
        let read = store::path("obs.json").and_then(|p| std::fs::read(p).ok());
        read.and_then(|b| parse_json(&b))
            .map_or_else(Settings::default, |j| Settings::from_json(&j))
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = store::path("obs.json").ok_or(std::io::ErrorKind::NotFound)?;
        store::replace_file(&path, self.to_json().to_string().as_bytes())
    }

    fn from_json(json: &Json) -> Settings {
        let port = json.number("port").map(|p| p as u16).filter(|p| *p > 0);
        let remote = json.str("remote").filter(|r| !r.is_empty());
        Settings {
            on: json.bool("on").unwrap_or(false),
            port: port.unwrap_or(PORT),
            remote: remote.map(Into::into),
        }
    }

    fn to_json(&self) -> Json {
        object([
            ("on", Json::Bool(self.on)),
            ("port", Json::Number(self.port.into())),
            (
                "remote",
                self.remote.as_deref().map_or(Json::Null, Into::into),
            ),
        ])
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Link {
    /// Or waiting before trying again: OBS may simply not be running.
    #[default]
    Connecting,
    Connected,
    /// OBS asks for a password and none is saved. Nothing is tried until `Obs::retry`.
    NoPassword,
    /// As above, with a wrong one.
    WrongPassword,
    /// OBS disconnected this app on purpose, or is too old. As above.
    Refused,
}

impl Link {
    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Link::Connecting, true) => "En attente d'OBS",
            (Link::Connecting, false) => "Waiting for OBS",
            (Link::Connected, true) => "Connecté à OBS",
            (Link::Connected, false) => "Connected to OBS",
            (Link::NoPassword, true) => "OBS demande un mot de passe",
            (Link::NoPassword, false) => "OBS asks for a password",
            (Link::WrongPassword, true) => "Mot de passe refusé par OBS",
            (Link::WrongPassword, false) => "OBS refused the password",
            (Link::Refused, true) => "OBS a refusé la connexion",
            (Link::Refused, false) => "OBS refused the connection",
        }
    }
}

/// The recording or the stream.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Output {
    pub active: bool,
    pub paused: bool,
    /// The stream lost its server and OBS tries again.
    pub reconnecting: bool,
    duration: Duration,
    /// When OBS said this duration.
    at: Option<Instant>,
}

impl Output {
    /// Counted here, so that OBS is not asked each second.
    pub fn duration(&self, now: Instant) -> Duration {
        match self.at {
            Some(at) if self.active && !self.paused => {
                self.duration + now.saturating_duration_since(at)
            }
            _ => self.duration,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Action {
    StartRecording,
    StopRecording,
    StartStreaming,
    StopStreaming,
}

impl Action {
    const ALL: [(Action, &str); 4] = [
        (Action::StartRecording, "StartRecord"),
        (Action::StopRecording, "StopRecord"),
        (Action::StartStreaming, "StartStream"),
        (Action::StopStreaming, "StopStream"),
    ];

    pub fn text(self, french: bool) -> &'static str {
        match (self, french) {
            (Action::StartRecording, true) => "Enregistrer",
            (Action::StartRecording, false) => "Record",
            (Action::StopRecording, true) => "Arrêter l'enregistrement",
            (Action::StopRecording, false) => "Stop recording",
            (Action::StartStreaming, true) => "Diffuser en direct",
            (Action::StartStreaming, false) => "Go live",
            (Action::StopStreaming, true) => "Arrêter la diffusion",
            (Action::StopStreaming, false) => "Stop streaming",
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct State {
    pub link: Link,
    pub recording: Output,
    pub stream: Output,
    pub scene: String,
    /// OBS refused the last command, for example a stream without an account.
    pub refused: Option<Action>,
}

impl State {
    /// "LIVE" or "REC", for the pill.
    pub fn badge(&self) -> Option<&'static str> {
        match (self.stream.active, self.recording.active) {
            (true, _) => Some("LIVE"),
            (_, true) => Some("REC"),
            _ => None,
        }
    }
}

fn request(name: &str) -> String {
    let data = object([("requestType", name.into()), ("requestId", name.into())]);
    object([("op", Json::Number(6.0)), ("d", data)]).to_string()
}

type Hash = dyn Fn(&[u8]) -> Option<[u8; 32]>;

/// Reads a message of OBS and gives the answers to send, or why to stop there.
fn receive(
    state: &mut State,
    message: &[u8],
    now: Instant,
    password: &dyn Fn() -> Option<String>,
    hash: &Hash,
) -> Result<Vec<String>, Link> {
    let Some(message) = parse_json(message) else {
        return Ok(Vec::new());
    };
    let (Some(op), Some(d)) = (message.number("op"), message.get("d")) else {
        return Ok(Vec::new());
    };
    Ok(match op as i64 {
        0 => {
            let mut fields = vec![
                ("rpcVersion".into(), Json::Number(1.0)),
                ("eventSubscriptions".into(), Json::Number(EVENTS)),
            ];
            if let Some(asked) = d.get("authentication") {
                let password = password().ok_or(Link::NoPassword)?;
                let (salt, challenge) = (asked.str("salt"), asked.str("challenge"));
                let answer = salt
                    .zip(challenge)
                    .and_then(|(s, c)| answer(&password, s, c, hash));
                let answer = answer.ok_or(Link::Refused)?;
                fields.push(("authentication".into(), Json::String(answer)));
            }
            let identify = [("op", Json::Number(1.0)), ("d", Json::Object(fields))];
            vec![object(identify).to_string()]
        }
        2 => {
            state.link = Link::Connected;
            [
                "GetRecordStatus",
                "GetStreamStatus",
                "GetCurrentProgramScene",
            ]
            .map(request)
            .into()
        }
        5 => match d.str("eventType") {
            // The events do not say the duration.
            Some("RecordStateChanged") => vec![request("GetRecordStatus")],
            Some("StreamStateChanged") => vec![request("GetStreamStatus")],
            Some("CurrentProgramSceneChanged") => {
                set_scene(state, d.get("eventData"));
                Vec::new()
            }
            _ => Vec::new(),
        },
        7 => {
            let kind = d.str("requestType").unwrap_or_default();
            let status = d.get("requestStatus");
            let done = status.and_then(|s| s.bool("result")) == Some(true);
            let data = d.get("responseData");
            match kind {
                _ if !done => {
                    let action = Action::ALL.iter().find(|(_, name)| *name == kind);
                    state.refused = action.map(|(a, _)| *a).or(state.refused);
                }
                "GetRecordStatus" => state.recording = output(data, now),
                "GetStreamStatus" => state.stream = output(data, now),
                "GetCurrentProgramScene" => set_scene(state, data),
                _ => {}
            }
            Vec::new()
        }
        _ => Vec::new(),
    })
}

fn set_scene(state: &mut State, data: Option<&Json>) {
    if let Some(name) = data.and_then(|d| d.str("sceneName").or(d.str("currentProgramSceneName"))) {
        state.scene = name.chars().take(MAX_NAME).collect();
    }
}

fn output(data: Option<&Json>, now: Instant) -> Output {
    let is = |key| data.and_then(|d| d.bool(key)) == Some(true);
    let ms = data.and_then(|d| d.number("outputDuration")).unwrap_or(0.0);
    Output {
        active: is("outputActive"),
        paused: is("outputPaused"),
        reconnecting: is("outputReconnecting"),
        // At most some thirty years: a sum of durations must not overflow.
        duration: Duration::from_secs_f64((ms / 1000.0).clamp(0.0, 1e9)),
        at: Some(now),
    }
}

/// The proof that the password is known, without sending it.
fn answer(password: &str, salt: &str, challenge: &str, hash: &Hash) -> Option<String> {
    let secret = base64(&hash(format!("{password}{salt}").as_bytes())?);
    Some(base64(&hash(format!("{secret}{challenge}").as_bytes())?))
}

fn base64(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let at = |i: usize| chunk.get(i).copied().unwrap_or(0) as usize;
        let bits = at(0) << 16 | at(1) << 8 | at(2);
        for i in 0..4 {
            out.push(match i <= chunk.len() {
                true => DIGITS[bits >> (18 - 6 * i) & 63] as char,
                false => '=',
            });
        }
    }
    out
}

/// 2, 4, 8… seconds, then every minute.
fn pause(failures: u32) -> Duration {
    Duration::from_secs((1 << failures.clamp(1, 6)).min(60))
}

/// "1:02:03", or "2:03" under one hour.
pub fn clock(duration: Duration) -> String {
    let s = duration.as_secs();
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::ptr::{null, null_mut};
    use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::*;
    use windows::Win32::Networking::WinHttp::*;
    use windows::Win32::Security::Credentials::*;
    use windows::Win32::Security::Cryptography::*;
    use windows::core::{Error, HSTRING, PCWSTR, Result, w};

    const LOCAL: &str = "127.0.0.1";
    const MAX_MESSAGE: usize = 1 << 20;
    const SWITCHING_PROTOCOLS: u32 = 101;
    const NORMAL_CLOSE: u16 = 1000;
    // Close codes of obs-websocket.
    const WRONG_PASSWORD: u16 = 4009;
    const OLD_PROTOCOL: u16 = 4010;
    const KICKED: u16 = 4011;

    #[derive(Default)]
    struct Shared {
        state: State,
        /// What to send. Dropping it closes the connection.
        outbox: Option<Sender<String>>,
        stop: bool,
    }

    pub struct Obs {
        shared: Arc<Mutex<Shared>>,
        /// Dropping it ends a wait.
        wake: Sender<()>,
    }

    impl Obs {
        /// Connects, and connects again when OBS restarts, until it is dropped. Only call it once
        /// the user turned OBS on. Changed settings need a new one. `notify` runs on another
        /// thread after each change.
        pub fn start(
            settings: Settings,
            notify: impl Fn() + Send + 'static,
        ) -> std::io::Result<Obs> {
            let shared = Arc::new(Mutex::new(Shared::default()));
            let (wake, woken) = channel();
            let theirs = shared.clone();
            std::thread::Builder::new().spawn(move || run(&settings, &theirs, &woken, &notify))?;
            Ok(Obs { shared, wake })
        }

        pub fn state(&self) -> State {
            self.shared.lock().unwrap().state.clone()
        }

        /// Does nothing while OBS is not connected. The result comes as a change of the state.
        pub fn send(&self, action: Action) {
            let mut shared = self.shared.lock().unwrap();
            shared.state.refused = None;
            let name = Action::ALL.iter().find(|(a, _)| *a == action);
            if shared.state.link == Link::Connected
                && let (Some(outbox), Some((_, name))) = (&shared.outbox, name)
            {
                let _ = outbox.send(request(name));
            }
        }

        /// Tries now, for example after `save_password`.
        pub fn retry(&self) {
            let _ = self.wake.send(());
        }
    }

    impl Drop for Obs {
        /// Does not wait: the thread ends once OBS has answered the close.
        fn drop(&mut self) {
            let mut shared = self.shared.lock().unwrap();
            shared.stop = true;
            shared.outbox = None;
        }
    }

    fn run(settings: &Settings, shared: &Mutex<Shared>, woken: &Receiver<()>, notify: &dyn Fn()) {
        let mut failures = 0;
        loop {
            let ended = connection(settings, shared, notify);
            let link = {
                let mut shared = shared.lock().unwrap();
                if shared.stop {
                    return;
                }
                shared.outbox = None;
                let was_connected = shared.state.link == Link::Connected;
                failures = if was_connected { 1 } else { failures + 1 };
                let link = ended.unwrap_or(Link::Connecting);
                let new = State {
                    link,
                    ..Default::default()
                };
                let changed = shared.state != new;
                shared.state = new;
                drop(shared);
                if changed {
                    notify();
                }
                link
            };
            let woke = match link {
                Link::Connecting | Link::Connected => woken.recv_timeout(pause(failures)),
                _ => woken.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match woke {
                Ok(()) => failures = 0,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
    }

    struct Handle(*mut c_void);
    // SAFETY: WinHTTP handles can be used from any thread, and a WebSocket can send on one while
    // it receives on another.
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Handle {
        fn new(raw: *mut c_void) -> Result<Handle> {
            if raw.is_null() {
                Err(Error::from_thread())
            } else {
                Ok(Handle(raw))
            }
        }
    }

    impl Drop for Handle {
        fn drop(&mut self) {
            let _ = unsafe { WinHttpCloseHandle(self.0) };
        }
    }

    /// Lasts as long as the connection. Gives why it ended, `Connecting` to try again.
    fn connection(settings: &Settings, shared: &Mutex<Shared>, notify: &dyn Fn()) -> Result<Link> {
        // Declared first, so closed last.
        let session = unsafe {
            Handle::new(WinHttpOpen(
                w!("orbit"),
                WINHTTP_ACCESS_TYPE_NO_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?
        };
        unsafe { WinHttpSetTimeouts(session.0, 5_000, 5_000, 5_000, 5_000)? };
        let host = HSTRING::from(settings.remote.as_deref().unwrap_or(LOCAL));
        let server = unsafe { Handle::new(WinHttpConnect(session.0, &host, settings.port, 0))? };
        let socket = Arc::new(open(&server)?);

        let (outbox, letters) = channel::<String>();
        {
            let mut shared = shared.lock().unwrap();
            if shared.stop {
                return Ok(Link::Connecting);
            }
            shared.outbox = Some(outbox);
        }
        let theirs = socket.clone();
        let sender = std::thread::Builder::new().spawn(move || {
            let text = WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE;
            for letter in letters {
                // A broken connection also ends the reception, which reports it.
                unsafe { WinHttpWebSocketSend(theirs.0, text, Some(letter.as_bytes())) };
            }
            // OBS answers this with a close, which ends the reception.
            unsafe { WinHttpWebSocketShutdown(theirs.0, NORMAL_CLOSE, None, 0) };
        })?;
        let ended = listen(&socket, shared, notify);
        shared.lock().unwrap().outbox = None;
        // It uses the socket, which must close before the session.
        let _ = sender.join();
        ended
    }

    fn open(server: &Handle) -> Result<Handle> {
        unsafe {
            let request = Handle::new(WinHttpOpenRequest(
                server.0,
                w!("GET"),
                w!("/"),
                PCWSTR::null(),
                PCWSTR::null(),
                null(),
                WINHTTP_OPEN_REQUEST_FLAGS(0),
            ))?;
            // What listens on this port may not be OBS: it must not send the app elsewhere.
            let no_redirect = WINHTTP_DISABLE_REDIRECTS.to_ne_bytes();
            let option = WINHTTP_OPTION_DISABLE_FEATURE;
            WinHttpSetOption(Some(request.0), option, Some(&no_redirect))?;
            WinHttpSetOption(Some(request.0), WINHTTP_OPTION_UPGRADE_TO_WEB_SOCKET, None)?;
            WinHttpSendRequest(request.0, None, None, 0, 0, 0)?;
            WinHttpReceiveResponse(request.0, null_mut())?;
            let mut status = 0u32;
            let mut size = size_of::<u32>() as u32;
            WinHttpQueryHeaders(
                request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut size,
                null_mut(),
            )?;
            if status != SWITCHING_PROTOCOLS {
                return Err(WIN32_ERROR(ERROR_WINHTTP_INVALID_SERVER_RESPONSE).into());
            }
            // OBS says nothing for hours when nothing changes.
            let forever = u32::MAX.to_ne_bytes();
            WinHttpSetOption(
                Some(request.0),
                WINHTTP_OPTION_RECEIVE_TIMEOUT,
                Some(&forever),
            )?;
            Handle::new(WinHttpWebSocketCompleteUpgrade(request.0, None))
        }
    }

    fn listen(socket: &Handle, shared: &Mutex<Shared>, notify: &dyn Fn()) -> Result<Link> {
        let mut message = Vec::new();
        let mut chunk = [0u8; 8192];
        loop {
            let mut read = 0;
            let mut kind = WINHTTP_WEB_SOCKET_BUFFER_TYPE::default();
            let status = unsafe {
                let (out, room) = (chunk.as_mut_ptr().cast(), chunk.len() as u32);
                WinHttpWebSocketReceive(socket.0, out, room, &mut read, &mut kind)
            };
            WIN32_ERROR(status).ok()?;
            if kind == WINHTTP_WEB_SOCKET_CLOSE_BUFFER_TYPE {
                let mut code = 0;
                unsafe { WinHttpWebSocketQueryCloseStatus(socket.0, &mut code, None, 0, &mut 0) };
                return Ok(match code {
                    WRONG_PASSWORD => Link::WrongPassword,
                    OLD_PROTOCOL | KICKED => Link::Refused,
                    _ => Link::Connecting,
                });
            }
            message.extend_from_slice(&chunk[..read as usize]);
            if message.len() > MAX_MESSAGE {
                return Ok(Link::Refused);
            }
            if kind != WINHTTP_WEB_SOCKET_UTF8_MESSAGE_BUFFER_TYPE {
                continue;
            }
            let changed = {
                let mut shared = shared.lock().unwrap();
                let before = shared.state.clone();
                let now = Instant::now();
                let answers = receive(&mut shared.state, &message, now, &password, &sha256);
                let answers = match answers {
                    Ok(answers) => answers,
                    Err(link) => return Ok(link),
                };
                if let Some(outbox) = &shared.outbox {
                    for answer in answers {
                        let _ = outbox.send(answer);
                    }
                }
                shared.state != before
            };
            message.clear();
            if changed {
                notify();
            }
        }
    }

    fn sha256(data: &[u8]) -> Option<[u8; 32]> {
        let mut out = [0; 32];
        let status = unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut out) };
        status.is_ok().then_some(out)
    }

    /// Encrypted by Windows for this user. `None` forgets it.
    pub fn save_password(password: Option<&str>) -> Result<()> {
        let path = store::path("obs.key").ok_or_else(|| Error::from(E_FAIL))?;
        let Some(password) = password else {
            return match std::fs::remove_file(path) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            };
        };
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            let flags = CRYPTPROTECT_UI_FORBIDDEN;
            CryptProtectData(
                &blob(password.as_bytes()),
                None,
                None,
                None,
                None,
                flags,
                &mut out,
            )?;
        }
        store::replace_file(&path, &take(out))?;
        Ok(())
    }

    fn password() -> Option<String> {
        let saved = std::fs::read(store::path("obs.key")?).ok()?;
        let mut out = CRYPT_INTEGER_BLOB::default();
        unsafe {
            let flags = CRYPTPROTECT_UI_FORBIDDEN;
            CryptUnprotectData(&blob(&saved), None, None, None, None, flags, &mut out).ok()?;
        }
        String::from_utf8(take(out)).ok()
    }

    fn blob(bytes: &[u8]) -> CRYPT_INTEGER_BLOB {
        CRYPT_INTEGER_BLOB {
            cbData: bytes.len() as u32,
            pbData: bytes.as_ptr().cast_mut(),
        }
    }

    /// Copies what Windows allocated, and frees it.
    fn take(blob: CRYPT_INTEGER_BLOB) -> Vec<u8> {
        unsafe {
            let bytes = std::slice::from_raw_parts(blob.pbData, blob.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(blob.pbData.cast())));
            bytes
        }
    }

    /// Asks for the password in a Windows dialog. Blocks until the end. `None` when cancelled.
    pub fn ask_password(owner: Option<HWND>, french: bool) -> Result<Option<String>> {
        let text = HSTRING::from(if french {
            "Mot de passe du serveur WebSocket d'OBS (dans OBS : Outils > Paramètres du serveur \
             WebSocket > Afficher les informations de connexion)."
        } else {
            "Password of the OBS WebSocket server (in OBS: Tools > WebSocket Server Settings > \
             Show Connect Info)."
        });
        let info = CREDUI_INFOW {
            cbSize: size_of::<CREDUI_INFOW>() as u32,
            hwndParent: owner.unwrap_or_default(),
            pszMessageText: PCWSTR(text.as_ptr()),
            pszCaptionText: w!("OBS"),
            ..Default::default()
        };
        // The dialog wants a user name, which OBS does not have.
        let mut user = [0u16; 32];
        user[..3].copy_from_slice(&[b'O' as u16, b'B' as u16, b'S' as u16]);
        let mut typed = [0u16; 257];
        let flags = CREDUI_FLAGS_GENERIC_CREDENTIALS
            | CREDUI_FLAGS_ALWAYS_SHOW_UI
            | CREDUI_FLAGS_DO_NOT_PERSIST
            | CREDUI_FLAGS_KEEP_USERNAME;
        let status = unsafe {
            CredUIPromptForCredentialsW(
                Some(&info),
                w!("OBS"),
                None,
                0,
                &mut user,
                &mut typed,
                None,
                flags,
            )
        };
        if status == ERROR_CANCELLED {
            return Ok(None);
        }
        status.ok()?;
        let len = typed.iter().position(|c| *c == 0).unwrap_or(typed.len());
        Ok(Some(String::from_utf16_lossy(&typed[..len])))
    }

    /// `--probe-obs`: follows the OBS of this computer for 90 seconds, longer than the default
    /// time limits, and logs each change without the scene name. Sends no command to OBS. Uses the
    /// saved password, and saves none.
    pub fn probe() -> Result<()> {
        // A known answer: checks the hash of Windows.
        let known = answer("supersecretpassword", SALT, CHALLENGE, &sha256);
        crate::log(&format!(
            "probe obs: hash {}",
            known.as_deref() == Some(ANSWER)
        ));
        let (tx, rx) = channel();
        let obs = Obs::start(Settings::default(), move || {
            let _ = tx.send(());
        })?;
        let end = Instant::now() + Duration::from_secs(90);
        loop {
            let s = obs.state();
            let time = |o: Output| clock(o.duration(Instant::now()));
            crate::log(&format!(
                "probe obs: {:?}, recording {} {}, stream {} {}, scene known {}",
                s.link,
                s.recording.active,
                time(s.recording),
                s.stream.active,
                time(s.stream),
                !s.scene.is_empty()
            ));
            let left = end.saturating_duration_since(Instant::now());
            if rx.recv_timeout(left).is_err() {
                return Ok(());
            }
        }
    }
}

// The example of the obs-websocket documentation, with its answer computed apart.
#[cfg(any(windows, test))]
const SALT: &str = "lM1GncleQOaCu9lT1yeUZhFYnqhsLLP1G5lAGo3ixaI=";
#[cfg(any(windows, test))]
const CHALLENGE: &str = "+IxH4CnCiqpX1rM9scsNynZzbOe4KhDeYcTNS3PDaeY=";
#[cfg(any(windows, test))]
const ANSWER: &str = "1Ct943GAT+6YQUUX47Ia/ncufilbe6+oD6lY+5kaCu4=";

#[cfg(test)]
mod tests {
    use super::*;

    /// Stands for SHA-256: knows the two texts of the example, in the order of the protocol.
    fn hash(data: &[u8]) -> Option<[u8; 32]> {
        if data == format!("supersecretpassword{SALT}").as_bytes() {
            return Some([
                31, 82, 31, 87, 61, 105, 73, 17, 20, 67, 54, 197, 77, 89, 215, 253, 60, 155, 250,
                3, 33, 50, 41, 57, 199, 188, 148, 4, 38, 52, 61, 59,
            ]);
        }
        let second = format!("H1IfVz1pSREUQzbFTVnX/Tyb+gMhMik5x7yUBCY0PTs={CHALLENGE}");
        (data == second.as_bytes()).then_some([
            212, 43, 125, 227, 113, 128, 79, 238, 152, 65, 69, 23, 227, 178, 26, 254, 119, 46, 126,
            41, 91, 123, 175, 168, 15, 169, 88, 251, 153, 26, 10, 238,
        ])
    }

    fn read(state: &mut State, message: &str) -> Result<Vec<String>, Link> {
        let password = || Some("supersecretpassword".into());
        receive(state, message.as_bytes(), Instant::now(), &password, &hash)
    }

    #[test]
    fn base64_lengths() {
        let texts = ["", "f", "fo", "foo", "foob"].map(|t| base64(t.as_bytes()));
        assert_eq!(texts, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg=="]);
        assert_eq!(base64(&[0xfb, 0xff, 0xff]), "+///");
    }

    #[test]
    fn identifies_with_and_without_a_password() {
        let mut state = State::default();
        let free = read(&mut state, r#"{"op":0,"d":{"rpcVersion":1}}"#).unwrap();
        let expected = r#"{"op":1,"d":{"rpcVersion":1,"eventSubscriptions":68}}"#;
        assert_eq!(free, [expected]);

        let hello = format!(
            r#"{{"op":0,"d":{{"authentication":{{"challenge":"{CHALLENGE}","salt":"{SALT}"}}}}}}"#
        );
        let sent = read(&mut state, &hello).unwrap();
        let sent = parse_json(sent[0].as_bytes()).unwrap();
        assert_eq!(sent.get("d").unwrap().str("authentication"), Some(ANSWER));

        let none = receive(
            &mut state,
            hello.as_bytes(),
            Instant::now(),
            &|| None,
            &hash,
        );
        assert_eq!(none, Err(Link::NoPassword));
        assert_eq!(
            read(&mut state, r#"{"op":0,"d":{"authentication":{}}}"#),
            Err(Link::Refused)
        );
        assert_eq!(state.link, Link::Connecting);
    }

    #[test]
    fn follows_a_recording() {
        let mut state = State::default();
        assert_eq!(read(&mut state, r#"{"op":2,"d":{}}"#).unwrap().len(), 3);
        assert_eq!(state.link, Link::Connected);

        let event = r#"{"op":5,"d":{"eventType":"RecordStateChanged","eventData":{}}}"#;
        let asked = read(&mut state, event).unwrap();
        assert_eq!(asked, [request("GetRecordStatus")]);
        let status = |paused| {
            format!(
                r#"{{"op":7,"d":{{"requestType":"GetRecordStatus","requestStatus":{{"result":true}},
                "responseData":{{"outputActive":true,"outputPaused":{paused},"outputDuration":61500}}}}}}"#
            )
        };
        read(&mut state, &status(false)).unwrap();
        assert_eq!(state.badge(), Some("REC"));
        let later = state.recording.at.unwrap() + Duration::from_secs(2);
        assert_eq!(state.recording.duration(later).as_millis(), 63_500);
        read(&mut state, &status(true)).unwrap();
        let later = later + Duration::from_secs(9);
        assert_eq!(state.recording.duration(later).as_millis(), 61_500);

        let scene = r#"{"op":5,"d":{"eventType":"CurrentProgramSceneChanged","eventData":{"sceneName":"Jeu"}}}"#;
        read(&mut state, scene).unwrap();
        assert_eq!(state.scene, "Jeu");
        let refused = r#"{"op":7,"d":{"requestType":"StartStream","requestStatus":{"result":false,"code":500}}}"#;
        read(&mut state, refused).unwrap();
        assert_eq!(state.refused, Some(Action::StartStreaming));
    }

    #[test]
    fn hostile_messages() {
        let mut state = State::default();
        for text in [
            "",
            "[]",
            "{",
            r#"{"op":"x"}"#,
            r#"{"op":1e99,"d":{}}"#,
            r#"{"op":7,"d":3}"#,
        ] {
            assert_eq!(read(&mut state, text), Ok(Vec::new()));
        }
        assert_eq!(state, State::default());
        for ms in ["-5", "1e300", "\"x\""] {
            let text = format!(
                r#"{{"op":7,"d":{{"requestType":"GetStreamStatus","requestStatus":{{"result":true}},
                "responseData":{{"outputActive":true,"outputDuration":{ms}}}}}}}"#
            );
            read(&mut state, &text).unwrap();
            assert!(state.stream.duration(Instant::now()) < Duration::from_secs(2_000_000_000));
        }
        let long = "é".repeat(5000);
        let text = format!(
            r#"{{"op":5,"d":{{"eventType":"CurrentProgramSceneChanged","eventData":{{"sceneName":"{long}"}}}}}}"#
        );
        read(&mut state, &text).unwrap();
        assert_eq!(state.scene.chars().count(), MAX_NAME);
    }

    #[test]
    fn settings_and_times() {
        let settings = Settings {
            on: true,
            port: 4460,
            remote: Some("studio".into()),
        };
        let read = |t: &str| Settings::from_json(&parse_json(t.as_bytes()).unwrap());
        assert_eq!(read(&settings.to_json().to_string()), settings);
        assert_eq!(read(r#"{"port":-3,"remote":""}"#), Settings::default());
        assert_eq!(
            [0, 1, 2, 5, 6, 99].map(|f| pause(f).as_secs()),
            [2, 2, 4, 32, 60, 60]
        );
        assert_eq!(clock(Duration::from_secs(123)), "2:03");
        assert_eq!(clock(Duration::from_secs(3723)), "1:02:03");
    }
}
