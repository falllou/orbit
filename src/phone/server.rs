//! What a phone on the same network can reach. Nothing here is specific to Windows: `Pc` is.
//!
//! Who gets in: a device whose cookie holds a token we gave, after its QR code was read within two
//! minutes and the person at the PC said yes. Everything else gets the page, and nothing more.

use super::cert;
use super::http::{MAX_HEAD, Request, head_end, parse_head};
use crate::json::{Json, object, parse_json};
use ring::digest::{SHA256, digest};
use ring::rand::{SecureRandom, SystemRandom};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{ServerConfig, ServerConnection, StreamOwned};
use std::collections::BTreeMap;
use std::fs::{File, OpenOptions};
use std::io::{self, Read, Write};
use std::mem::ManuallyDrop;
use std::net::{Ipv4Addr, Shutdown, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::thread::{Builder, JoinHandle};
use std::time::{Duration, Instant, SystemTime};

const PAGE: &str = include_str!("page.html");
/// `__Host-`: the browser takes it from this address only, over TLS, for every path.
const COOKIE: &str = "__Host-ilot";
const PORT: u16 = 48620;
pub const CODE_LIFE: Duration = Duration::from_secs(120);
const ANSWER_LIFE: Duration = Duration::from_secs(60);
/// For a stranger to send a whole request, the handshake included.
const STRANGER_LIFE: Duration = Duration::from_secs(10);
const IDLE_LIFE: Duration = Duration::from_secs(75);
/// Without one more piece of a file.
const STALL: Duration = Duration::from_secs(30);
const POLL: Duration = Duration::from_secs(25);
const MAX_CONNECTIONS: usize = 40;
const MAX_STRANGERS: usize = 24;
const MAX_PER_ADDRESS: usize = 10;
pub const MAX_DEVICES: usize = 8;
const MAX_OFFERS: usize = 20;
const MAX_FAILURES: u32 = 5;
const FAILURE_LIFE: Duration = Duration::from_secs(60);
const MAX_FILE: u64 = 4 << 30;
/// Always left free on the disk of the received files.
const SPARE_ROOM: u64 = 1 << 30;
const MAX_TEXT: u64 = 100_000;

pub type Hash = [u8; 32];

/// The private network to listen on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Network {
    pub ip: Ipv4Addr,
    pub prefix: u8,
    pub mac: [u8; 6],
}

impl Network {
    fn contains(&self, other: Ipv4Addr) -> bool {
        let differ = self.ip.to_bits() ^ other.to_bits();
        self.prefix > 0 && differ.leading_zeros() >= self.prefix as u32
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Button {
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Power {
    Lock,
    Sleep,
    Shutdown,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    Move(i32, i32),
    /// 120 for one notch, up is positive.
    Scroll(i32),
    /// Pressed or released.
    Button(Button, bool),
    /// Virtual keys, held together.
    Keys(&'static [u16]),
    Type(String),
    Power(Power),
}

/// What reaches the island. Everything here is private: never log it.
#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    File {
        from: String,
        path: PathBuf,
    },
    Text {
        from: String,
        text: String,
    },
    /// An offered file was downloaded whole.
    Sent {
        to: String,
        name: String,
    },
}

/// The PC, as the server needs it. Called from several threads.
pub trait Pc: Send + Sync {
    fn run(&self, command: Command);
    fn status(&self) -> Json;
    fn name(&self) -> String;
    /// Where received files go.
    fn folder(&self) -> Option<PathBuf>;
    /// Bytes free there.
    fn room(&self, folder: &Path) -> u64;
    /// Keeps the key and the devices, encrypted. Must not call the server back.
    fn save(&self, secret: &[u8]);
    fn event(&self, event: Event);
    /// `asking`, or the devices, changed.
    fn changed(&self);
}

#[derive(Clone, Debug, PartialEq)]
pub struct Device {
    /// Of the token: the token itself is only on the phone.
    pub hash: Hash,
    pub name: String,
}

/// A phone that has a right code and waits for the person at the PC.
#[derive(Clone, Debug, PartialEq)]
pub struct Ask {
    pub id: u64,
    pub name: String,
    pub ip: Ipv4Addr,
    answer: Option<bool>,
}

struct Offer {
    id: u64,
    name: String,
    size: u64,
    path: PathBuf,
}

struct Open {
    stream: TcpStream,
    ip: Ipv4Addr,
    device: Option<Hash>,
}

#[derive(Default)]
struct State {
    devices: Vec<Device>,
    code: Option<(Hash, Instant)>,
    ask: Option<Ask>,
    offers: Vec<Offer>,
    failures: Vec<(Ipv4Addr, u32, Instant)>,
    /// In the order they came.
    open: BTreeMap<u64, Open>,
    /// The device that holds the left button down.
    held: Option<Hash>,
    last_id: u64,
    /// Changes with what `/api/events` tells.
    version: u64,
}

impl State {
    fn id(&mut self) -> u64 {
        self.last_id += 1;
        self.last_id
    }

    fn blocked(&self, ip: Ipv4Addr) -> bool {
        self.failures
            .iter()
            .any(|(i, n, since)| *i == ip && *n >= MAX_FAILURES && since.elapsed() < FAILURE_LIFE)
    }

    fn failed(&mut self, ip: Ipv4Addr) {
        self.failures
            .retain(|(_, _, since)| since.elapsed() < FAILURE_LIFE);
        if let Some(known) = self.failures.iter_mut().find(|(i, ..)| *i == ip) {
            known.1 += 1;
            return;
        }
        if self.failures.len() == 256 {
            self.failures.remove(0);
        }
        self.failures.push((ip, 1, Instant::now()));
    }

    /// Forgets the connections too: what they already sent must have no effect.
    fn cut(&mut self, device: Option<&Hash>) {
        self.open.retain(|_, open| {
            let stays = device.is_some() && open.device.as_ref() != device;
            if !stays {
                let _ = open.stream.shutdown(Shutdown::Both);
            }
            stays
        });
    }

    /// Whether this connection of `device` was not cut since `known`.
    fn present(&self, id: u64, device: &Device) -> bool {
        let open = self.open.get(&id);
        open.is_some_and(|o| o.device == Some(device.hash))
    }
}

struct Shared {
    pc: Arc<dyn Pc>,
    tls: Arc<ServerConfig>,
    identity: Identity,
    state: Mutex<State>,
    changed: Condvar,
}

/// The address of one listener, as its phones must write it.
struct At {
    network: Network,
    host: String,
}

struct Listening {
    at: Arc<At>,
    stop: Arc<AtomicBool>,
    thread: JoinHandle<()>,
    #[cfg(windows)]
    socket: std::os::windows::io::RawSocket,
    #[cfg(not(windows))]
    address: SocketAddr,
}

/// Listens only between `listen(Some(…))` and `listen(None)`, or its drop.
pub struct Server {
    shared: Arc<Shared>,
    listening: Option<Listening>,
}

impl Server {
    /// `saved` is what `Pc::save` was given last.
    pub fn new(saved: Option<&[u8]>, pc: Arc<dyn Pc>) -> Option<Server> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let (mut identity, devices) = saved.and_then(decode).unwrap_or_default();
        // The devices stay when the certificate is made again: their token does not depend on it.
        let stale = !(identity.made..identity.made.saturating_add(cert::RENEW)).contains(&now);
        let mut tls = (!stale).then(|| config(&identity)).flatten();
        if tls.is_none() {
            let (key, certificate) = cert::make(now)?;
            identity = Identity {
                made: now,
                key,
                certificate,
            };
            tls = config(&identity);
            pc.save(&encode(&identity, &devices));
        }
        let state = State {
            devices,
            // Not from zero: a page left open would take the new list for the one it has.
            version: now,
            ..Default::default()
        };
        Some(Server {
            shared: Arc::new(Shared {
                pc,
                tls: tls?,
                identity,
                state: Mutex::new(state),
                changed: Condvar::new(),
            }),
            listening: None,
        })
    }

    /// Moves to this network, or stops with `None`. Every connection to the previous one ends.
    pub fn listen(&mut self, network: Option<Network>) -> io::Result<()> {
        if self.network() == network {
            return Ok(());
        }
        self.stop();
        let Some(network) = network else {
            return Ok(());
        };
        let mut listener = Err(io::ErrorKind::AddrInUse.into());
        for port in PORT..PORT + 10 {
            listener = TcpListener::bind((network.ip, port));
            if listener.is_ok() {
                break;
            }
        }
        // `stop` closes the socket on Windows: nothing else may do it.
        let listener = ManuallyDrop::new(listener?);
        let address = listener.local_addr()?;
        let at = Arc::new(At {
            network,
            host: address.to_string(),
        });
        let stop = Arc::new(AtomicBool::new(false));
        #[cfg(windows)]
        let socket = std::os::windows::io::AsRawSocket::as_raw_socket(&*listener);
        let (shared, place, stopped) = (self.shared.clone(), at.clone(), stop.clone());
        let thread = Builder::new().spawn(move || {
            accept(&shared, &listener, &place, &stopped);
            #[cfg(not(windows))]
            drop(ManuallyDrop::into_inner(listener));
        })?;
        self.listening = Some(Listening {
            at,
            stop,
            thread,
            #[cfg(windows)]
            socket,
            #[cfg(not(windows))]
            address,
        });
        Ok(())
    }

    pub fn network(&self) -> Option<Network> {
        self.listening.as_ref().map(|l| l.at.network)
    }

    /// "192.168.1.20:48620"
    pub fn host(&self) -> Option<&str> {
        self.listening.as_ref().map(|l| l.at.host.as_str())
    }

    fn stop(&mut self) {
        let Some(l) = self.listening.take() else {
            return;
        };
        l.stop.store(true, Ordering::SeqCst);
        // Ends the pending `accept`: Windows documents that closing a socket cancels it.
        #[cfg(windows)]
        unsafe {
            use windows::Win32::Networking::WinSock::{SOCKET, closesocket};
            closesocket(SOCKET(l.socket as usize));
        }
        #[cfg(not(windows))]
        let _ = TcpStream::connect(l.address);
        let _ = l.thread.join();
        let mut state = self.shared.lock();
        state.cut(None);
        state.code = None;
        if let Some(ask) = &mut state.ask {
            ask.answer = Some(false);
        }
        let held = state.held.take();
        drop(state);
        self.shared.changed.notify_all();
        self.shared.release(held);
    }

    /// Of the certificate, to compare with what the phone shows.
    pub fn fingerprint(&self) -> String {
        let hash = sha256(&self.shared.identity.certificate);
        hex(&hash[..8])
            .to_uppercase()
            .as_bytes()
            .chunks(4)
            .map(|c| String::from_utf8_lossy(c).into_owned())
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// The address to show as a QR code. The previous one stops working.
    pub fn pair(&self) -> Option<String> {
        let host = self.host()?;
        let code = random::<16>()?;
        let mut state = self.shared.lock();
        if state.devices.len() >= MAX_DEVICES {
            return None;
        }
        state.ask = None;
        state.code = Some((sha256(&code), Instant::now() + CODE_LIFE));
        drop(state);
        self.shared.changed.notify_all();
        // After '#', the code is never part of a request a browser makes by itself.
        Some(format!("https://{host}/#{}", hex(&code)))
    }

    pub fn cancel_pairing(&self) {
        let mut state = self.shared.lock();
        state.code = None;
        if let Some(ask) = &mut state.ask {
            // Not over a yes given just before.
            ask.answer.get_or_insert(false);
        }
        drop(state);
        self.shared.changed.notify_all();
    }

    /// The phone waiting for an answer.
    pub fn asking(&self) -> Option<Ask> {
        self.shared
            .lock()
            .ask
            .clone()
            .filter(|a| a.answer.is_none())
    }

    /// `id` is the one that was on the screen: another phone may have come since.
    pub fn answer(&self, id: u64, accept: bool) {
        if let Some(ask) = &mut self.shared.lock().ask
            && ask.id == id
        {
            ask.answer.get_or_insert(accept);
        }
        self.shared.changed.notify_all();
    }

    pub fn devices(&self) -> Vec<Device> {
        self.shared.lock().devices.clone()
    }

    /// Its token stops working, and its connections end now.
    pub fn revoke(&self, device: &Hash) {
        self.shared.revoke(device);
    }

    /// Shows a file to the paired phones. False for a folder or an unreadable file.
    pub fn offer(&self, path: PathBuf) -> bool {
        let size = match path.metadata() {
            Ok(m) if m.is_file() => m.len(),
            _ => return false,
        };
        let Some(name) = path.file_name() else {
            return false;
        };
        let name = clean(&name.to_string_lossy(), 200);
        let mut state = self.shared.lock();
        state.offers.retain(|o| o.path != path);
        if state.offers.len() == MAX_OFFERS {
            state.offers.remove(0);
        }
        let id = state.id();
        state.offers.push(Offer {
            id,
            name,
            size,
            path,
        });
        state.version += 1;
        drop(state);
        self.shared.changed.notify_all();
        true
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop();
    }
}

fn accept(shared: &Arc<Shared>, listener: &TcpListener, at: &Arc<At>, stop: &AtomicBool) {
    loop {
        let accepted = listener.accept();
        if stop.load(Ordering::SeqCst) {
            return;
        }
        let Ok((stream, SocketAddr::V4(peer))) = accepted else {
            // Such as too many open files: without a pause it would spin.
            std::thread::sleep(Duration::from_millis(100));
            continue;
        };
        let peer = *peer.ip();
        if !at.network.contains(peer) {
            continue;
        }
        let Some(id) = shared.admit(&stream, peer) else {
            continue;
        };
        let (mine, at) = (shared.clone(), at.clone());
        let started = Builder::new().spawn(move || {
            let _ = mine.serve(stream, peer, id, &at);
            mine.leave(id);
        });
        if started.is_err() {
            shared.leave(id);
        }
    }
}

struct Reply {
    status: u16,
    kind: &'static str,
    /// Whole lines.
    headers: String,
    body: Vec<u8>,
    file: Option<(File, u64)>,
    /// To tell the island once the whole reply is gone.
    sent: Option<Event>,
    /// A new device, to forget if this reply cannot be sent: it holds the only token.
    token: Option<Hash>,
}

impl Reply {
    fn new(status: u16, kind: &'static str, body: impl Into<Vec<u8>>) -> Reply {
        Reply {
            status,
            kind,
            headers: String::new(),
            body: body.into(),
            file: None,
            sent: None,
            token: None,
        }
    }

    fn json(value: Json) -> Reply {
        Reply::new(200, "application/json", value.to_string())
    }

    fn done() -> Reply {
        Reply::json(object([]))
    }
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    fn admit(&self, stream: &TcpStream, ip: Ipv4Addr) -> Option<u64> {
        let mut state = self.lock();
        let from_there = state.open.values().filter(|o| o.ip == ip).count();
        if state.open.len() >= MAX_CONNECTIONS || from_there >= MAX_PER_ADDRESS {
            return None;
        }
        // The oldest stranger leaves, so that strangers cannot keep a paired phone out.
        let strangers = || state.open.values().filter(|o| o.device.is_none());
        if strangers().count() >= MAX_STRANGERS
            && let Some(oldest) = strangers().next()
        {
            let _ = oldest.stream.shutdown(Shutdown::Both);
        }
        let stream = stream.try_clone().ok()?;
        let id = state.id();
        let device = None;
        state.open.insert(id, Open { stream, ip, device });
        Some(id)
    }

    fn leave(&self, id: u64) {
        let mut guard = self.lock();
        let state = &mut *guard;
        state.open.remove(&id);
        // A phone that goes away must not leave the button of the mouse down.
        let gone = |h: &mut Hash| !state.open.values().any(|o| o.device == Some(*h));
        let held = state.held.take_if(gone);
        drop(guard);
        self.release(held);
    }

    fn release(&self, held: Option<Hash>) {
        if held.is_some() {
            self.pc.run(Command::Button(Button::Left, false));
        }
    }

    fn revoke(&self, device: &Hash) {
        let mut state = self.lock();
        state.devices.retain(|d| d.hash != *device);
        state.cut(Some(device));
        let held = state.held.take_if(|h| h == device);
        self.save(state);
        self.changed.notify_all();
        self.release(held);
        self.pc.changed();
    }

    /// Takes the lock to write the files in the order of the changes.
    fn save(&self, state: MutexGuard<State>) {
        self.pc.save(&encode(&self.identity, &state.devices));
    }

    fn serve(&self, tcp: TcpStream, peer: Ipv4Addr, id: u64, at: &At) -> io::Result<()> {
        tcp.set_nodelay(true)?;
        let tls = ServerConnection::new(self.tls.clone()).map_err(io::Error::other)?;
        let mut c = Connection {
            tls: StreamOwned::new(
                tls,
                Timed {
                    tcp,
                    until: Instant::now() + STRANGER_LIFE,
                },
            ),
            read: Vec::new(),
            left: 0,
        };
        loop {
            let known = self
                .lock()
                .open
                .get(&id)
                .is_some_and(|o| o.device.is_some());
            c.give(if known { IDLE_LIFE } else { STRANGER_LIFE });
            let request = match c.head()? {
                None => return Ok(()),
                Some(head) => head.and_then(|h| parse_head(&h)),
            };
            let mut reply = request
                .and_then(|r| {
                    c.left = r.length;
                    self.route(&mut c, &r, peer, id, at)
                })
                .unwrap_or_else(|status| Reply::new(status, "text/plain", ""));
            let keep = reply.status < 400 && c.left == 0;
            let (sent, token) = (reply.sent.take(), reply.token.take());
            if let Err(e) = c.reply(reply, keep) {
                token.inspect(|t| self.revoke(t));
                return Err(e);
            }
            if let Some(event) = sent {
                self.pc.event(event);
            }
            if !keep {
                c.finish();
                return Ok(());
            }
        }
    }

    fn route(
        &self,
        c: &mut Connection,
        r: &Request,
        peer: Ipv4Addr,
        id: u64,
        at: &At,
    ) -> Result<Reply, u16> {
        // Another name for our address is a page of someone else that points its name at us.
        if r.header("host") != Some(at.host.as_str()) {
            return Err(421);
        }
        // Browsers always tell where a POST or a WebSocket comes from.
        let same = r.header("origin").and_then(|o| o.strip_prefix("https://"));
        if (r.post || r.has("origin")) && same != Some(at.host.as_str()) {
            return Err(403);
        }
        if !r.post && r.path == "/" {
            return page();
        }
        if r.has("sec-fetch-site") && r.header("sec-fetch-site") != Some("same-origin") {
            // A download opened from its address bar is "none".
            if r.post || r.header("sec-fetch-site") != Some("none") {
                return Err(403);
            }
        }
        if r.post && r.path == "/api/pair" {
            return self.pair(c, peer, id);
        }
        let device = self.known(r, peer, id)?;
        match (r.post, r.path.as_str()) {
            (false, "/api/events") => {
                let seen = r.query("since").and_then(|s| s.parse().ok());
                self.events(&device, id, seen, at)
            }
            (false, "/api/status") => Ok(Reply::json(self.pc.status())),
            (false, path) => {
                let id = path.strip_prefix("/file/").and_then(|p| p.parse().ok());
                self.download(device, id.ok_or(404u16)?)
            }
            (true, "/api/input") => {
                let json = parse_json(&c.body(16 << 10)?).ok_or(400u16)?;
                for command in commands(&json).ok_or(400u16)? {
                    // Each time: a revoked phone must not finish its list.
                    let mut state = self.lock();
                    if !state.present(id, &device) {
                        return Err(401);
                    }
                    if let Command::Button(Button::Left, down) = command {
                        state.held = down.then_some(device.hash);
                    }
                    drop(state);
                    self.pc.run(command);
                }
                Ok(Reply::done())
            }
            (true, "/api/power") => {
                let json = parse_json(&c.body(1 << 10)?).ok_or(400u16)?;
                let power = match json.str("do") {
                    Some("lock") => Power::Lock,
                    Some("sleep") => Power::Sleep,
                    Some("shutdown") => Power::Shutdown,
                    _ => return Err(400),
                };
                self.still(id, &device)?;
                self.pc.run(Command::Power(power));
                Ok(Reply::done())
            }
            (true, "/api/text") => {
                let text = String::from_utf8(c.body(MAX_TEXT)?).map_err(|_| 400u16)?;
                if text.trim().is_empty() || text.contains('\0') {
                    return Err(400);
                }
                self.still(id, &device)?;
                self.pc.event(Event::Text {
                    from: device.name,
                    text,
                });
                Ok(Reply::done())
            }
            (true, "/api/upload") => {
                let path = self.receive(c, &r.query("name").ok_or(400u16)?, id, &device)?;
                self.pc.event(Event::File {
                    from: device.name,
                    path,
                });
                Ok(Reply::done())
            }
            _ => Err(404),
        }
    }

    /// The device this request comes from. Its connection is cut if it is revoked later.
    fn known(&self, r: &Request, peer: Ipv4Addr, id: u64) -> Result<Device, u16> {
        let token = r.cookie(COOKIE).ok_or(401u16)?;
        let hash = sha256(token.as_bytes());
        let mut state = self.lock();
        // A right token always passes: someone who takes the address of the phone to fail on
        // purpose must not lock it out.
        let Some(device) = state.devices.iter().find(|d| d.hash == hash).cloned() else {
            if state.blocked(peer) {
                return Err(429);
            }
            state.failed(peer);
            return Err(401);
        };
        // Missing once cut.
        state.open.get_mut(&id).ok_or(401u16)?.device = Some(hash);
        Ok(device)
    }

    /// To ask again after a body, which may have taken long to come.
    fn still(&self, id: u64, device: &Device) -> Result<(), u16> {
        self.lock().present(id, device).then_some(()).ok_or(401)
    }

    /// Waits for the person at the PC, then gives the token.
    fn pair(&self, c: &mut Connection, peer: Ipv4Addr, id: u64) -> Result<Reply, u16> {
        let json = parse_json(&c.body(1 << 10)?).ok_or(400u16)?;
        let code = json.str("code").and_then(unhex).ok_or(400u16)?;
        let name = clean(json.str("name").unwrap_or(""), 40);
        if name.is_empty() {
            return Err(400);
        }
        let mut state = self.lock();
        if state.blocked(peer) {
            return Err(429);
        }
        let hash = sha256(&code);
        let right = |(h, until): &mut (Hash, Instant)| *h == hash && Instant::now() < *until;
        // Taken whatever the answer will be: a code serves once.
        if state.code.take_if(right).is_none() {
            state.failed(peer);
            return Err(403);
        }
        // No longer a stranger: a crowd of them must not push it out while it waits.
        if let Some(open) = state.open.get_mut(&id) {
            open.device = Some(hash);
        }
        let ask = state.id();
        state.ask = Some(Ask {
            id: ask,
            name: name.clone(),
            ip: peer,
            answer: None,
        });
        drop(state);
        self.pc.changed();
        // By its number: after a cancel, another phone may already have taken the place.
        let waiting =
            |s: &mut State| matches!(&s.ask, Some(a) if a.id == ask && a.answer.is_none());
        let (mut state, _) = self
            .changed
            .wait_timeout_while(self.lock(), ANSWER_LIFE, waiting)
            .unwrap();
        let mine = state.ask.take_if(|a| a.id == ask);
        let accepted = mine.and_then(|a| a.answer) == Some(true);
        let token = random::<32>().filter(|_| accepted).map(|t| hex(&t));
        let Some(token) = token else {
            drop(state);
            self.pc.changed();
            return Err(403);
        };
        let hash = sha256(token.as_bytes());
        state.devices.push(Device { hash, name });
        if let Some(open) = state.open.get_mut(&id) {
            open.device = Some(hash);
        }
        self.save(state);
        self.pc.changed();
        let mut reply = Reply::done();
        reply.headers = format!(
            "Set-Cookie: {COOKIE}={token}; Path=/; Max-Age=31536000; Secure; HttpOnly; SameSite=Strict\r\n"
        );
        reply.token = Some(hash);
        Ok(reply)
    }

    /// What the page shows, once it differs from what the phone has `seen`.
    fn events(&self, device: &Device, id: u64, seen: Option<u64>, at: &At) -> Result<Reply, u16> {
        let present = |s: &State| s.present(id, device);
        let same = |s: &mut State| Some(s.version) == seen && present(s);
        let (state, _) = self
            .changed
            .wait_timeout_while(self.lock(), POLL, same)
            .unwrap();
        if !present(&state) {
            return Err(401);
        }
        let offers = state.offers.iter().map(|o| {
            object([
                ("id", Json::Number(o.id as f64)),
                ("name", o.name.as_str().into()),
                ("size", Json::Number(o.size as f64)),
            ])
        });
        let (offers, version) = (offers.collect(), state.version);
        drop(state);
        let mac = at.network.mac.map(|b| format!("{b:02X}")).join("-");
        Ok(Reply::json(object([
            ("v", Json::Number(version as f64)),
            ("pc", self.pc.name().as_str().into()),
            ("mac", mac.as_str().into()),
            ("max", Json::Number(MAX_FILE as f64)),
            ("offers", Json::Array(offers)),
        ])))
    }

    /// `id` is the number of an offer: the phone never names a path.
    fn download(&self, device: Device, id: u64) -> Result<Reply, u16> {
        let state = self.lock();
        let offer = state.offers.iter().find(|o| o.id == id).ok_or(404u16)?;
        let (path, name) = (offer.path.clone(), offer.name.clone());
        drop(state);
        let file = File::open(path).map_err(|_| 404u16)?;
        let size = file.metadata().map_err(|_| 404u16)?.len();
        let mut reply = Reply::new(200, "application/octet-stream", "");
        reply.headers = format!(
            "Content-Disposition: attachment; filename*=UTF-8''{}\r\n",
            crate::net::encode(&name)
        );
        reply.file = Some((file, size));
        reply.sent = Some(Event::Sent {
            to: device.name,
            name,
        });
        Ok(reply)
    }

    fn receive(
        &self,
        c: &mut Connection,
        name: &str,
        id: u64,
        device: &Device,
    ) -> Result<PathBuf, u16> {
        if c.left > MAX_FILE {
            return Err(413);
        }
        let folder = self.pc.folder().ok_or(500u16)?;
        std::fs::create_dir_all(&folder).map_err(|_| 500u16)?;
        // Under another name until it is whole.
        let temp = folder.join(format!("{}.part", hex(&random::<8>().ok_or(500u16)?)));
        let file = OpenOptions::new().write(true).create_new(true).open(&temp);
        let received = file.map_err(|_| 500u16).and_then(|mut file| {
            let mut chunk = vec![0; 64 << 10];
            let mut since_check = u64::MAX;
            while c.left > 0 {
                // Now and then, because several files may come at once.
                if since_check >= 64 << 20 {
                    if self.pc.room(&folder) < c.left.saturating_add(SPARE_ROOM) {
                        return Err(507);
                    }
                    since_check = 0;
                }
                c.give(STALL);
                let n = c.body_part(&mut chunk).map_err(|_| 408u16)?;
                file.write_all(&chunk[..n]).map_err(|_| 507u16)?;
                since_check += n as u64;
            }
            drop(file);
            self.still(id, device)?;
            mark_as_downloaded(&temp);
            keep(&temp, &folder, &file_name(name)).ok_or(500)
        });
        if received.is_err() {
            let _ = std::fs::remove_file(&temp);
        }
        received
    }
}

/// Windows then warns before it runs the file, as for any download.
fn mark_as_downloaded(path: &Path) {
    if cfg!(windows) {
        let mut stream = path.as_os_str().to_owned();
        stream.push(":Zone.Identifier");
        // Fails on a disk without such streams, which keeps no mark for a browser either.
        let _ = std::fs::write(stream, "[ZoneTransfer]\r\nZoneId=3\r\n");
    }
}

/// Gives the received file its name, or "name (2)" when that is taken.
fn keep(temp: &Path, folder: &Path, name: &str) -> Option<PathBuf> {
    let (stem, dot) = match name.rfind('.') {
        Some(i) if i > 0 => name.split_at(i),
        _ => (name, ""),
    };
    for n in 1..1000 {
        let path = folder.join(match n {
            1 => name.to_owned(),
            _ => format!("{stem} ({n}){dot}"),
        });
        // Takes the name first: `rename` alone would replace an existing file.
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            // Windows refuses, with another error, to create over a folder.
            Err(_) if path.exists() => continue,
            Err(_) => return None,
        }
        if std::fs::rename(temp, &path).is_err() {
            let _ = std::fs::remove_file(&path);
            return None;
        }
        return Some(path);
    }
    None
}

/// A name that is safe in a folder of Windows, whatever the phone sent.
fn file_name(name: &str) -> String {
    let last = name.rsplit(['/', '\\']).next().unwrap_or("");
    let last: String = clean(last, usize::MAX)
        .chars()
        .map(|c| if "<>:\"|?*".contains(c) { '_' } else { c })
        .collect();
    // Windows drops these at the end, so two names would be the same file.
    let last = last.trim_end_matches(['.', ' ']);
    let (stem, dot) = match last.rfind('.') {
        Some(i) if last.len() - i <= 16 => last.split_at(i),
        _ => (last, ""),
    };
    let stem: String = stem.chars().take(100).collect();
    // Again: the cut may leave one at the end.
    let stem = match dot {
        "" => stem.trim_end_matches(['.', ' ']),
        _ => &stem,
    };
    let device = stem.split('.').next().unwrap_or("").trim_end();
    let device = device.to_uppercase();
    let numbered = |p| {
        let rest = device
            .strip_prefix(p)
            .map(|r| r.chars().collect::<Vec<_>>());
        matches!(rest.as_deref(), Some([c]) if c.is_ascii_digit() || "¹²³".contains(*c))
    };
    let reserved = ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"];
    let odd = stem.is_empty()
        // Would change how Windows shows the folder.
        || last.eq_ignore_ascii_case("desktop.ini")
        || reserved.contains(&device.as_str())
        || numbered("COM")
        || numbered("LPT");
    let name = format!("{}{stem}{dot}", if odd { "_" } else { "" });
    name.trim_end().into()
}

/// One line without what could disguise it: controls, and marks that hide or reverse text.
fn clean(text: &str, max: usize) -> String {
    let hidden = |c: char| {
        c.is_control()
            || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{feff}')
            || matches!(c, '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}')
            || matches!(c, '\u{e0000}'..='\u{e007f}')
    };
    let shown: String = text.chars().filter(|c| !hidden(*c)).collect();
    shown.trim().chars().take(max).collect()
}

/// Virtual keys by the name the page gives them.
const KEYS: [(&str, &[u16]); 34] = [
    ("enter", &[0x0d]),
    ("backspace", &[0x08]),
    ("tab", &[0x09]),
    ("escape", &[0x1b]),
    ("space", &[0x20]),
    ("pageup", &[0x21]),
    ("pagedown", &[0x22]),
    ("end", &[0x23]),
    ("home", &[0x24]),
    ("left", &[0x25]),
    ("up", &[0x26]),
    ("right", &[0x27]),
    ("down", &[0x28]),
    ("delete", &[0x2e]),
    ("b", &[0x42]),
    ("c", &[0x43]),
    ("f", &[0x46]),
    ("m", &[0x4d]),
    ("windows", &[0x5b]),
    ("f5", &[0x74]),
    ("f11", &[0x7a]),
    ("copy", &[0x11, 0x43]),
    ("paste", &[0x11, 0x56]),
    ("undo", &[0x11, 0x5a]),
    ("all", &[0x11, 0x41]),
    ("here", &[0x10, 0x74]),
    ("switch", &[0x12, 0x09]),
    ("mute", &[0xad]),
    ("quieter", &[0xae]),
    ("louder", &[0xaf]),
    ("next", &[0xb0]),
    ("previous", &[0xb1]),
    ("stop", &[0xb2]),
    ("play", &[0xb3]),
];

/// All of them, or `None`: a page of another version must not half work.
fn commands(json: &Json) -> Option<Vec<Command>> {
    let Json::Array(items) = json else {
        return None;
    };
    if items.len() > 64 {
        return None;
    }
    let one = |j: &Json| {
        // An infinite number is brought back by the clamp.
        let number = |key| Some(j.number(key)?.clamp(-4000.0, 4000.0) as i32);
        let button = || match j.str("b")? {
            "left" => Some(Button::Left),
            "right" => Some(Button::Right),
            _ => None,
        };
        Some(match j.str("t")? {
            "move" => Command::Move(number("x")?, number("y")?),
            "scroll" => Command::Scroll(number("y")?),
            "down" => Command::Button(button()?, true),
            "up" => Command::Button(button()?, false),
            "key" => {
                let name = j.str("k")?;
                Command::Keys(KEYS.iter().find(|(n, _)| *n == name)?.1)
            }
            "type" => {
                let text = j.str("s")?;
                if text.chars().any(|c| c.is_control() && c != '\n') {
                    return None;
                }
                Command::Type(text.into())
            }
            _ => return None,
        })
    };
    items.iter().map(one).collect()
}

fn page() -> Result<Reply, u16> {
    let nonce = hex(&random::<16>().ok_or(500u16)?);
    let mut reply = Reply::new(
        200,
        "text/html; charset=utf-8",
        PAGE.replace("{nonce}", &nonce),
    );
    reply.headers = format!(
        "Content-Security-Policy: default-src 'none'; script-src 'nonce-{nonce}'; \
         style-src 'nonce-{nonce}'; connect-src 'self'; img-src data:; base-uri 'none'; \
         form-action 'none'; frame-ancestors 'none'\r\n"
    );
    Ok(reply)
}

/// A socket that gives up at a set time, however slowly the bytes come.
struct Timed {
    tcp: TcpStream,
    until: Instant,
}

impl Timed {
    fn left(&self) -> io::Result<Option<Duration>> {
        let left = self.until.saturating_duration_since(Instant::now());
        if left < Duration::from_millis(1) {
            return Err(io::ErrorKind::TimedOut.into());
        }
        Ok(Some(left))
    }
}

impl Read for Timed {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.tcp.set_read_timeout(self.left()?)?;
        self.tcp.read(buf)
    }
}

impl Write for Timed {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.tcp.set_write_timeout(self.left()?)?;
        self.tcp.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

struct Connection {
    tls: StreamOwned<ServerConnection, Timed>,
    /// Received and not used yet.
    read: Vec<u8>,
    /// Bytes of the body still to come, those in `read` included.
    left: u64,
}

impl Connection {
    /// Moves the time limit to that long from now.
    fn give(&mut self, time: Duration) {
        self.tls.sock.until = Instant::now() + time;
    }

    /// `None` once the phone has closed. The inner error is the status to answer.
    fn head(&mut self) -> io::Result<Option<Result<Vec<u8>, u16>>> {
        let mut chunk = [0; 4096];
        loop {
            if let Some(end) = head_end(&self.read) {
                return Ok(Some(match end > MAX_HEAD {
                    true => Err(431),
                    false => Ok(self.read.drain(..end).collect()),
                }));
            }
            if self.read.len() > MAX_HEAD {
                return Ok(Some(Err(431)));
            }
            match self.tls.read(&mut chunk)? {
                0 => return Ok(None),
                n => self.read.extend_from_slice(&chunk[..n]),
            }
        }
    }

    /// At least one byte of the body. Only call it while `left` is not zero.
    fn body_part(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let room = buf.len().min(self.left.try_into().unwrap_or(usize::MAX));
        let n = if self.read.is_empty() {
            self.tls.read(&mut buf[..room])?
        } else {
            let n = room.min(self.read.len());
            buf[..n].copy_from_slice(&self.read[..n]);
            self.read.drain(..n);
            n
        };
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }

    /// The whole body, within the time already given.
    fn body(&mut self, max: u64) -> Result<Vec<u8>, u16> {
        if self.left > max {
            return Err(413);
        }
        let mut body = vec![0; self.left as usize];
        let mut done = 0;
        while done < body.len() {
            done += self.body_part(&mut body[done..]).map_err(|_| 408u16)?;
        }
        Ok(body)
    }

    fn reply(&mut self, reply: Reply, keep: bool) -> io::Result<()> {
        self.give(STALL);
        let length = reply.file.as_ref().map_or(reply.body.len() as u64, |f| f.1);
        let head = format!(
            "HTTP/1.1 {} -\r\nContent-Type: {}\r\nContent-Length: {length}\r\nConnection: {}\r\n\
             Cache-Control: no-store\r\nX-Content-Type-Options: nosniff\r\n\
             Referrer-Policy: no-referrer\r\nCross-Origin-Resource-Policy: same-origin\r\n\
             Cross-Origin-Opener-Policy: same-origin\r\n{}\r\n",
            reply.status,
            reply.kind,
            if keep { "keep-alive" } else { "close" },
            reply.headers,
        );
        self.tls.write_all(head.as_bytes())?;
        self.tls.write_all(&reply.body)?;
        if let Some((mut file, mut left)) = reply.file {
            let mut chunk = vec![0; 64 << 10];
            while left > 0 {
                let room = chunk.len().min(left.try_into().unwrap_or(usize::MAX));
                let n = file.read(&mut chunk[..room])?;
                if n == 0 {
                    // Shorter than announced: only a cut tells the phone.
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                self.give(STALL);
                self.tls.write_all(&chunk[..n])?;
                left -= n as u64;
            }
        }
        self.tls.flush()
    }

    /// Reads what is still coming for a moment: closing at once would destroy the reply on its way.
    fn finish(&mut self) {
        self.tls.conn.send_close_notify();
        let _ = self.tls.flush();
        let _ = self.tls.sock.tcp.shutdown(Shutdown::Write);
        self.give(Duration::from_secs(1));
        let _ = io::copy(&mut (&mut self.tls.sock).take(1 << 20), &mut io::sink());
    }
}

#[derive(Default)]
struct Identity {
    /// Seconds since 1970.
    made: u64,
    key: Vec<u8>,
    certificate: Vec<u8>,
}

/// `ring` has no post-quantum key exchange, and `rustls` warns of it: the alternative needs a C
/// toolchain on every PC that builds, to protect mouse moves against a recording kept for decades.
#[allow(deprecated)]
fn provider() -> Arc<rustls::crypto::CryptoProvider> {
    Arc::new(rustls::crypto::ring::default_provider())
}

fn config(identity: &Identity) -> Option<Arc<ServerConfig>> {
    let certificate = CertificateDer::from(identity.certificate.clone());
    let key = PrivatePkcs8KeyDer::from(identity.key.clone());
    let config = ServerConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .ok()?
        .with_no_client_auth()
        .with_single_cert(vec![certificate], key.into())
        .ok()?;
    Some(Arc::new(config))
}

fn encode(identity: &Identity, devices: &[Device]) -> Vec<u8> {
    let devices = devices.iter().map(|d| {
        let hash = hex(&d.hash);
        object([
            ("name", d.name.as_str().into()),
            ("hash", hash.as_str().into()),
        ])
    });
    object([
        ("made", Json::Number(identity.made as f64)),
        ("key", hex(&identity.key).as_str().into()),
        ("certificate", hex(&identity.certificate).as_str().into()),
        ("devices", Json::Array(devices.collect())),
    ])
    .to_string()
    .into_bytes()
}

fn decode(saved: &[u8]) -> Option<(Identity, Vec<Device>)> {
    let json = parse_json(saved)?;
    let devices = json.list("devices").iter().map(|d| {
        Some(Device {
            name: d.str("name")?.into(),
            hash: unhex(d.str("hash")?)?.try_into().ok()?,
        })
    });
    let identity = Identity {
        made: json.number("made")? as u64,
        key: unhex(json.str("key")?)?,
        certificate: unhex(json.str("certificate")?)?,
    };
    Some((identity, devices.collect::<Option<_>>()?))
}

fn sha256(bytes: &[u8]) -> Hash {
    let mut hash = [0; 32];
    hash.copy_from_slice(digest(&SHA256, bytes).as_ref());
    hash
}

fn random<const N: usize>() -> Option<[u8; N]> {
    let mut bytes = [0; N];
    SystemRandom::new().fill(&mut bytes).ok()?;
    Some(bytes)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    let digit = |b: u8| (b as char).to_digit(16);
    let pairs = text.as_bytes().chunks(2).map(|p| match p {
        [a, b] => Some((digit(*a)? << 4 | digit(*b)?) as u8),
        _ => None,
    });
    pairs.collect()
}

#[cfg(test)]
#[path = "tests.rs"]
mod tests;
