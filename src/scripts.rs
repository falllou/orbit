//! Lines and tiles that scripts show in the island, and the local address they come through.
//!
//! Off by default: nothing listens before `Local::start`. `orbit.exe --show "text"` and the like
//! find the island through `local.json`, which holds the port and a secret, both new each time.

use crate::agents::{ALLOWED, ASK_TIME, Agents, DENIED, Event, chosen};
use crate::json::{Json, object, parse_json};
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const MAX_HEAD: usize = 8 << 10;
const MAX_BODY: usize = 16 << 10;
/// For a whole request: calls are answered one at a time, so a silent one must not last.
const MAX_TIME: Duration = Duration::from_secs(1);
const MAX_TILES: usize = 8;
const MAX_TEXT: usize = 200;
const MAX_ID: usize = 64;
/// Seconds a tile without id stays: no `--clear` can name it.
const NAMELESS: f64 = 10.0;
const DAY: f64 = 86_400.0;
/// What a hook may write on the input of `--agent-event`.
const MAX_INPUT: u64 = 8 << 20;

/// Text from outside, on one line and at most `max` characters long. Characters that hide or
/// reorder what is around them are dropped.
pub fn clean(text: &str, max: usize) -> String {
    let mut out = String::new();
    let mut left = max;
    for c in text.chars() {
        let c = if c.is_whitespace() { ' ' } else { c };
        let hidden = matches!(c, '\u{200b}' | '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{e0000}'..='\u{e007f}');
        if c.is_control() || hidden || (c == ' ' && (out.is_empty() || out.ends_with(' '))) {
            continue;
        }
        if left == 0 {
            out.pop();
            out.truncate(out.trim_end().len());
            out.push('…');
            return out;
        }
        out.push(c);
        left -= 1;
    }
    out.truncate(out.trim_end().len());
    out
}

#[derive(Clone, Debug, PartialEq)]
pub struct Tile {
    /// Empty for a tile that nothing replaces.
    pub id: String,
    pub text: String,
    /// Percent.
    pub progress: Option<u8>,
    until: Option<Instant>,
}

/// Newest first.
#[derive(Default)]
pub struct Tiles(Vec<Tile>);

impl Tiles {
    pub fn list(&self) -> &[Tile] {
        &self.0
    }

    /// Drops what is over. Returns when to call again, `None` if nothing is timed.
    pub fn expire(&mut self, now: Instant) -> Option<Duration> {
        self.0.retain(|t| t.until.is_none_or(|end| end > now));
        self.0.iter().filter_map(|t| t.until).min().map(|t| t - now)
    }

    pub fn clear(&mut self, id: &str) {
        self.0.retain(|t| t.id != id);
    }

    fn show(&mut self, tile: Tile) {
        // A tile keeps its place while its script updates it.
        match self
            .0
            .iter_mut()
            .find(|t| t.id == tile.id && !t.id.is_empty())
        {
            Some(old) => *old = tile,
            None => self.0.insert(0, tile),
        }
        self.0.truncate(MAX_TILES);
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Command {
    Show {
        text: String,
        id: String,
        progress: Option<f64>,
        seconds: Option<f64>,
    },
    Clear(String),
    Agent(Event),
}

impl Command {
    fn show(text: &str, id: &str, progress: Option<f64>, seconds: Option<f64>) -> Option<Command> {
        let text = clean(text, MAX_TEXT);
        (!text.is_empty()).then(|| Command::Show {
            text,
            id: clean(id, MAX_ID),
            progress: progress.map(|p| p.clamp(0.0, 100.0)),
            seconds: seconds.map(|s| s.clamp(1.0, DAY)),
        })
    }

    fn clear(id: &str) -> Option<Command> {
        let id = clean(id, MAX_ID);
        (!id.is_empty()).then_some(Command::Clear(id))
    }

    /// Path and body of the request that carries it.
    fn request(&self) -> (&'static str, Json) {
        let number = |n: &Option<f64>| n.map_or(Json::Null, Json::Number);
        match self {
            Command::Show {
                text,
                id,
                progress,
                seconds,
            } => (
                "/show",
                object([
                    ("text", text[..].into()),
                    ("id", id[..].into()),
                    ("progress", number(progress)),
                    ("for", number(seconds)),
                ]),
            ),
            Command::Clear(id) => ("/clear", object([("id", id[..].into())])),
            Command::Agent(event) => ("/agent", event.to_json()),
        }
    }

    fn read(path: &str, body: &Json) -> Option<Command> {
        let id = body.str("id").unwrap_or_default();
        match path {
            "/show" => Command::show(
                body.str("text")?,
                id,
                body.number("progress"),
                body.number("for"),
            ),
            "/clear" => Command::clear(id),
            "/agent" => Event::from_json(body).map(Command::Agent),
            _ => None,
        }
    }
}

#[derive(Debug, PartialEq)]
struct Head<'a> {
    path: &'a str,
    length: usize,
}

/// Reads what comes before the body. The error is the HTTP status of the refusal.
///
/// A web page can make a browser call this address. It cannot know the token, nor hide its
/// `Origin`, and one that points its own name here is betrayed by `Host`.
fn check<'a>(head: &'a [u8], port: u16, token: &str) -> Result<Head<'a>, u16> {
    let head = std::str::from_utf8(head).map_err(|_| 400u16)?;
    let mut lines = head.split("\r\n");
    let mut first = lines.next().unwrap_or_default().split(' ');
    let (method, path) = (first.next(), first.next().ok_or(400u16)?);
    if first.next() != Some("HTTP/1.1") || first.next().is_some() {
        return Err(400);
    }
    let (mut host, mut length, mut key) = (None, None, None);
    for line in lines {
        let (name, value) = line.split_once(':').ok_or(400u16)?;
        let token_char = |b: u8| b.is_ascii_alphanumeric() || b"-_.!#$%&'*+^`|~".contains(&b);
        if name.is_empty() || !name.bytes().all(token_char) || value.contains(['\r', '\n', '\0']) {
            return Err(400);
        }
        let slot = match name.to_ascii_lowercase().as_str() {
            "origin" => return Err(403),
            "transfer-encoding" => return Err(400),
            "host" => &mut host,
            "content-length" => &mut length,
            "authorization" => &mut key,
            _ => continue,
        };
        // Said twice, it could be read in two ways.
        if slot.replace(value.trim_matches([' ', '\t'])).is_some() {
            return Err(400);
        }
    }
    let local = [format!("127.0.0.1:{port}"), format!("localhost:{port}")];
    if !host.is_some_and(|h| local.iter().any(|l| l.eq_ignore_ascii_case(h))) {
        return Err(403);
    }
    let key = key.and_then(|k| k.strip_prefix("Bearer ")).unwrap_or("");
    // Takes as long wherever the first difference is.
    let differs = key
        .bytes()
        .zip(token.bytes())
        .fold(0, |d, (a, b)| d | (a ^ b));
    if token.is_empty() || key.len() != token.len() || differs != 0 {
        return Err(401);
    }
    if method != Some("POST") {
        return Err(405);
    }
    let length = length.ok_or(411u16)?;
    if length.is_empty() || !length.bytes().all(|b| b.is_ascii_digit()) {
        return Err(400);
    }
    match length.parse() {
        Ok(length) if length <= MAX_BODY => Ok(Head { path, length }),
        _ => Err(413),
    }
}

/// The body follows the head it was checked with.
fn receive(stream: &mut TcpStream, port: u16, token: &str) -> Result<Command, u16> {
    let end = Instant::now() + MAX_TIME;
    let mut bytes = Vec::new();
    let mut more = |bytes: &mut Vec<u8>| {
        let left = end.saturating_duration_since(Instant::now());
        // A null timeout is an error for the socket.
        let _ = stream.set_read_timeout(Some(left.max(Duration::from_millis(1))));
        let mut chunk = [0; 4096];
        match stream.read(&mut chunk) {
            Ok(n) if n > 0 && !left.is_zero() => bytes.extend_from_slice(&chunk[..n]),
            _ => return Err(408u16),
        }
        Ok(())
    };
    let start = loop {
        if let Some(n) = bytes.windows(4).position(|w| w == b"\r\n\r\n") {
            break n;
        }
        if bytes.len() > MAX_HEAD {
            return Err(431);
        }
        more(&mut bytes)?;
    };
    let head = bytes[..start].to_vec();
    let head = check(&head, port, token)?;
    let mut body = bytes.split_off(start + 4);
    while body.len() < head.length {
        more(&mut body)?;
    }
    let body = parse_json(&body[..head.length]).ok_or(400u16)?;
    Command::read(head.path, &body).ok_or(400)
}

/// The whole answer to a call. Only `Agents::pick` has more to say than its status.
pub fn respond(stream: &mut TcpStream, status: u16, body: &str) -> io::Result<()> {
    stream.set_write_timeout(Some(MAX_TIME))?;
    write!(
        stream,
        "HTTP/1.1 {status} \r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

/// Keeps the call of an agent that asks something until the user answers, on a thread of its own.
fn hold(
    mut stream: TcpStream,
    event: Event,
    agents: Arc<Mutex<Agents>>,
    notify: Arc<impl Fn(Change) + Send + Sync + 'static>,
) {
    let answer = stream.try_clone();
    let waits = stream.set_read_timeout(Some(ASK_TIME)).is_ok();
    let number = match answer {
        Ok(answer) if waits => agents.lock().unwrap().ask(event, answer, Instant::now()),
        _ => None,
    };
    notify(Change::Agents);
    let Some(number) = number else {
        let _ = respond(&mut stream, 200, "");
        return;
    };
    std::thread::spawn(move || {
        // Ends with the click, which closes the call, or when the hook leaves.
        let end = stream.read(&mut [0]).map_err(|e| e.kind());
        let late = matches!(
            end,
            Err(io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock)
        );
        agents.lock().unwrap().close(number, !late, Instant::now());
        notify(Change::Agents);
    });
}

/// What a call changed.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Tiles,
    Agents,
}

/// The local address. Dropping it closes it.
pub struct Local {
    address: SocketAddr,
    stop: Arc<AtomicBool>,
    file: PathBuf,
}

impl Local {
    /// `file` is `store::path("local.json")`. A module that is off is `None`: calls for it get a
    /// 404. `notify` runs on the threads of the address.
    pub fn start(
        file: PathBuf,
        tiles: Option<Arc<Mutex<Tiles>>>,
        agents: Option<Arc<Mutex<Agents>>>,
        notify: impl Fn(Change) + Send + Sync + 'static,
    ) -> io::Result<Local> {
        // Windows picks a free port.
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
        let address = listener.local_addr()?;
        let token = secret()?;
        let content = object([
            ("port", Json::Number(address.port().into())),
            ("token", token[..].into()),
        ]);
        crate::store::replace_file(&file, content.to_string().as_bytes())?;
        let stop = Arc::new(AtomicBool::new(false));
        let stopped = stop.clone();
        let notify = Arc::new(notify);
        let asked = agents.clone().map(|agents| (agents, notify.clone()));
        let apply = move |command| {
            let now = Instant::now();
            match (command, &tiles, &agents) {
                (Command::Agent(event), _, Some(agents)) => {
                    agents.lock().unwrap().apply(event, now);
                    notify(Change::Agents);
                }
                (Command::Clear(id), Some(tiles), _) => {
                    tiles.lock().unwrap().clear(&id);
                    notify(Change::Tiles);
                }
                (
                    Command::Show {
                        text,
                        id,
                        progress,
                        seconds,
                    },
                    Some(tiles),
                    _,
                ) => {
                    let seconds = seconds.or(id.is_empty().then_some(NAMELESS));
                    tiles.lock().unwrap().show(Tile {
                        id,
                        text,
                        progress: progress.map(|p| p.round() as u8),
                        until: seconds.map(|s| now + Duration::from_secs_f64(s)),
                    });
                    notify(Change::Tiles);
                }
                _ => return 404,
            }
            200
        };
        std::thread::spawn(move || {
            for stream in listener.incoming() {
                if stopped.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(mut stream) = stream else {
                    // Out of sockets: do not spin until there are some again.
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let status = match (receive(&mut stream, address.port(), &token), &asked) {
                    (Ok(Command::Agent(event)), Some((agents, notify))) if event.asks() => {
                        hold(stream, event, agents.clone(), notify.clone());
                        continue;
                    }
                    (Ok(command), _) => apply(command),
                    (Err(status), _) => status,
                };
                let _ = respond(&mut stream, status, "");
            }
        });
        Ok(Local {
            address,
            stop,
            file,
        })
    }
}

impl Drop for Local {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = std::fs::remove_file(&self.file);
        // Wakes the thread, which waits for a call.
        let _ = TcpStream::connect_timeout(&self.address, MAX_TIME);
    }
}

/// 256 random bits, in hexadecimal.
fn secret() -> io::Result<String> {
    let mut bytes = [0u8; 32];
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Security::Cryptography::*;
        BCryptGenRandom(None, &mut bytes, BCRYPT_USE_SYSTEM_PREFERRED_RNG).ok()?;
    }
    #[cfg(not(windows))]
    std::fs::File::open("/dev/urandom")?.read_exact(&mut bytes)?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

/// Sends a command to the island that runs, and returns the HTTP status and, for a question, what
/// comes with it.
fn send(file: &Path, command: &Command) -> io::Result<(u16, String)> {
    let bad = || io::Error::from(io::ErrorKind::InvalidData);
    let content = parse_json(&std::fs::read(file)?).ok_or_else(bad)?;
    let port = content.number("port").ok_or_else(bad)? as u16;
    let token = content.str("token").ok_or_else(bad)?;
    let limit = Duration::from_millis(400);
    let mut stream = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), limit)?;
    stream.set_write_timeout(Some(limit))?;
    stream.set_read_timeout(Some(limit))?;
    let (path, body) = command.request();
    let body = body.to_string();
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nAuthorization: Bearer {token}\r\n\
         Content-Length: {}\r\n\r\n{body}",
        body.len()
    );
    stream.write_all(request.as_bytes())?;
    let asks = matches!(command, Command::Agent(event) if event.asks());
    if asks {
        stream.set_read_timeout(Some(ASK_TIME + limit))?;
    }
    let mut status = [0; 12];
    stream.read_exact(&mut status)?;
    let status = std::str::from_utf8(&status).map_err(|_| bad())?;
    let status = status.strip_prefix("HTTP/1.1 ").ok_or_else(bad)?;
    let status = status.parse().map_err(|_| bad())?;
    let mut rest = String::new();
    if asks {
        // Cut, it says nothing that `chosen` would take.
        stream.set_read_timeout(Some(limit))?;
        let _ = stream.take(MAX_HEAD as u64).read_to_string(&mut rest);
    }
    let body = rest.split_once("\r\n\r\n").map_or("", |r| r.1);
    Ok((status, body.into()))
}

/// Options after the first one, each with its value. `None` for one that is not in `known`.
fn options<'a, const N: usize>(
    args: &'a [String],
    known: [&str; N],
) -> Option<[Option<&'a str>; N]> {
    let mut values = [None; N];
    for pair in args.chunks(2) {
        let i = known.iter().position(|k| *k == pair[0])?;
        values[i] = Some(pair.get(1)?.as_str());
    }
    Some(values)
}

/// `None` when the arguments are wrong. `input` is only read when a hook gives it.
fn command(args: &[String], input: impl FnOnce() -> Vec<u8>) -> Option<Command> {
    let (value, rest) = (args.get(1)?, args.get(2..)?);
    // Text such as "50%" is a mistake to tell, not to ignore.
    let number = |v: Option<&str>| match v {
        None => Some(None),
        Some(v) => v.parse().ok().filter(|n: &f64| n.is_finite()).map(Some),
    };
    match args[0].as_str() {
        "--show" => {
            let [id, progress, seconds] = options(rest, ["--id", "--progress", "--for"])?;
            Command::show(value, id.unwrap_or(""), number(progress)?, number(seconds)?)
        }
        "--clear" if rest.is_empty() => Command::clear(value),
        "--agent-event" => {
            let event = match rest {
                // Codex adds its message as the last argument, Claude Code writes it on the input.
                [json] => Event::from_hook(value, &parse_json(json.as_bytes())?),
                [] => Event::from_hook(value, &parse_json(&input())?),
                _ => {
                    let [state, id, dir, message] =
                        options(rest, ["--state", "--id", "--dir", "--message"])?;
                    Event::from_state(value, state?, id, dir, message)
                }
            };
            event.map(Command::Agent)
        }
        _ => None,
    }
}

/// Runs the command line of a script or of a hook. `None` when it is the island that starts.
///
/// 0: shown. 1: the island does not run, or this module is off. 2: wrong arguments.
/// `--agent-event` always gives 0, as 2 means "block the agent" to a hook. It only prints the `{}`
/// of Antigravity, and the answer of the user to a question of Claude Code.
#[cfg(windows)]
pub fn command_line() -> Option<i32> {
    use windows::Win32::Globalization::GetUserDefaultUILanguage;
    use windows::Win32::System::Console::{ATTACH_PARENT_PROCESS, AttachConsole};
    let args: Vec<String> = std::env::args_os()
        .skip(1)
        .map(|a| a.to_string_lossy().into_owned())
        .collect();
    let first = args.first()?.as_str();
    if !["--show", "--clear", "--agent-event"].contains(&first) {
        return None;
    }
    let (code, answer) = run(&args, crate::store::path("local.json").as_deref());
    if first == "--agent-event" {
        if args.get(1).is_some_and(|agent| agent == "antigravity") {
            // It wants an answer in JSON. This one changes nothing.
            let _ = writeln!(io::stdout(), "{{}}");
        }
        if let Some(answer) = answer {
            let _ = writeln!(io::stdout(), "{answer}");
        }
        return Some(0);
    }
    let french = unsafe { GetUserDefaultUILanguage() } & 0x3ff == 0x0c;
    let problem = match (code, french) {
        (0, _) => return Some(0),
        (1, true) => "L'îlot n'est pas lancé, ou les scripts n'y sont pas activés.",
        (1, false) => "The island is not running, or scripts are off in it.",
        (_, true) => {
            "Utilisation :\n  orbit.exe --show \"texte\" [--id x] [--progress 0-100] [--for secondes]\n  orbit.exe --clear x"
        }
        (_, false) => {
            "Usage:\n  orbit.exe --show \"text\" [--id x] [--progress 0-100] [--for seconds]\n  orbit.exe --clear x"
        }
    };
    // An app with windows has no console of its own.
    let _ = unsafe { AttachConsole(ATTACH_PARENT_PROCESS) };
    let _ = writeln!(io::stderr(), "\n{problem}");
    Some(code)
}

/// Codes of `run` when the user answered in the island.
const ALLOW: i32 = 3;
const DENY: i32 = 4;

/// What Claude Code wants to read. Nothing when the user did not click: its own window decides.
/// `input` replaces the one of the tool, with the answers that the user chose.
fn decision(code: i32, input: Option<Json>) -> Option<Json> {
    let decision = match (code, input) {
        (ALLOW, None) => object([("behavior", "allow".into())]),
        (ALLOW, Some(input)) => object([("behavior", "allow".into()), ("updatedInput", input)]),
        (DENY, _) => object([
            ("behavior", "deny".into()),
            ("message", "The user refused this from ORBIT.".into()),
        ]),
        _ => return None,
    };
    let output = object([
        ("hookEventName", "PermissionRequest".into()),
        ("decision", decision),
    ]);
    Some(object([("hookSpecificOutput", output)]))
}

/// The exit code, and what to print for Claude Code.
fn run(args: &[String], file: Option<&Path>) -> (i32, Option<Json>) {
    let input = || {
        let mut bytes = Vec::new();
        let _ = io::stdin().take(MAX_INPUT).read_to_end(&mut bytes);
        bytes
    };
    let (command, file) = match (command(args, input), file) {
        (None, _) => return (2, None),
        (Some(command), Some(file)) => (command, file),
        _ => return (1, None),
    };
    let asked = match &command {
        Command::Agent(event) => event.input.as_ref(),
        _ => None,
    };
    match (send(file, &command), asked) {
        (Ok((200, _)), _) => (0, None),
        (Ok((ALLOWED, _)), None) => (ALLOW, decision(ALLOW, None)),
        (Ok((ALLOWED, picks)), Some(input)) => {
            let input = parse_json(picks.as_bytes()).and_then(|picks| chosen(input, &picks));
            match input {
                Some(input) => (ALLOW, decision(ALLOW, Some(input))),
                None => (1, None),
            }
        }
        (Ok((DENIED, _)), _) => (DENY, decision(DENY, None)),
        _ => (1, None),
    }
}

/// `--probe-scripts`: calls itself as a script and as a hook would, and logs what arrived.
/// It uses a folder of its own: an island that runs sees nothing.
#[cfg(windows)]
pub fn probe() -> io::Result<()> {
    use std::process::Stdio;
    let folder = std::env::temp_dir().join(format!("orbit-probe-{}", std::process::id()));
    let (tiles, agents) = (
        Arc::<Mutex<Tiles>>::default(),
        Arc::<Mutex<Agents>>::default(),
    );
    let file = folder.join("ilot").join("local.json");
    let local = Local::start(file, Some(tiles.clone()), Some(agents.clone()), |_| {})?;
    let call = |args: &[&str], input: &str| -> io::Result<Option<i32>> {
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args(args)
            .env("APPDATA", &folder)
            .stdin(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(input.as_bytes());
        }
        Ok(child.wait()?.code())
    };
    let begun = Instant::now();
    let shown = call(&["--show", "Copie", "--id", "a", "--progress", "40"], "")?;
    crate::log(&format!(
        "probe scripts: one call took {:?}",
        begun.elapsed()
    ));
    let wrong = call(&["--show", "Copie", "--progress", "moitié"], "")?;
    let hook = r#"{"session_id":"s1","cwd":"C:\\x","hook_event_name":"Stop","last_assistant_message":"ok"}"#;
    // A turn has to begin before it ends.
    let start =
        r#"{"session_id":"s1","cwd":"C:\\x","hook_event_name":"UserPromptSubmit","prompt":"?"}"#;
    let hooks = (
        call(&["--agent-event", "claude"], start)?,
        call(&["--agent-event", "claude"], hook)?,
    );
    crate::log(&format!(
        "probe scripts: show {shown:?}, wrong {wrong:?}, hooks {hooks:?}, tiles {}, agents {:?}",
        tiles.lock().unwrap().list().len(),
        agents
            .lock()
            .unwrap()
            .list()
            .iter()
            .map(|a| a.state)
            .collect::<Vec<_>>(),
    ));
    // A question, answered as a click would, and what Claude Code reads then.
    for allow in [true, false] {
        let ask = r#"{"session_id":"s1","cwd":"C:\\x","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{"command":"ls"}}"#;
        let mut child = std::process::Command::new(std::env::current_exe()?)
            .args(["--agent-event", "claude"])
            .env("APPDATA", &folder)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()?;
        if let Some(mut stdin) = child.stdin.take() {
            let _ = stdin.write_all(ask.as_bytes());
        }
        // Longer than a click must wait to count.
        std::thread::sleep(Duration::from_secs(2));
        let number = agents.lock().unwrap().newest();
        if let Some(number) = number {
            let mut agents = agents.lock().unwrap();
            agents.answer(number, allow, Instant::now());
        } else {
            let _ = child.kill();
        }
        let said = child.wait_with_output()?;
        crate::log(&format!(
            "probe scripts: allow {allow}, {:?} {}",
            said.status.code(),
            String::from_utf8_lossy(&said.stdout).trim()
        ));
    }
    let cleared = call(&["--clear", "a"], "")?;
    let left = tiles.lock().unwrap().list().len();
    drop(local);
    let off = call(&["--show", "x"], "")?;
    crate::log(&format!(
        "probe scripts: clear {cleared:?}, tiles left {left}, once closed {off:?}"
    ));
    std::fs::remove_dir_all(folder)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::agents::{Pick, State};

    const TOKEN: &str = "0123456789abcdef";

    fn run(args: &[String], file: Option<&Path>) -> i32 {
        super::run(args, file).0
    }

    fn head(first: &str, headers: &str) -> Vec<u8> {
        format!("{first} HTTP/1.1\r\n{headers}").into_bytes()
    }

    #[test]
    fn only_a_local_call_with_the_token_passes() {
        let auth = format!("Authorization: Bearer {TOKEN}\r\nContent-Length: 2");
        let status =
            |headers: &str| check(&head("POST /show", headers), 80, TOKEN).map(|h| h.length);
        assert_eq!(status(&format!("Host: 127.0.0.1:80\r\n{auth}")), Ok(2));
        assert_eq!(status(&format!("host:LocalHost:80\r\n{auth}")), Ok(2));
        for host in [
            "evil.example:80",
            "127.0.0.1",
            "127.0.0.1:81",
            "127.0.0.1:80.evil.example",
            "localhost.evil.example:80",
            "[::1]:80",
            "",
        ] {
            assert_eq!(
                status(&format!("Host: {host}\r\n{auth}")),
                Err(403),
                "{host}"
            );
        }
        assert_eq!(status(&auth), Err(403));
        for origin in ["https://evil.example", "null", "http://127.0.0.1:80", ""] {
            let headers = format!("Host: 127.0.0.1:80\r\n{auth}\r\noRIGIN: {origin}");
            assert_eq!(status(&headers), Err(403), "{origin}");
        }
        for key in ["", "Bearer ", "Bearer 0123456789abcdeX", "Bearer 0", TOKEN] {
            let headers =
                format!("Host: localhost:80\r\nAuthorization: {key}\r\nContent-Length: 2");
            assert_eq!(status(&headers), Err(401), "{key}");
        }
    }

    #[test]
    fn malformed_calls_are_refused() {
        let auth = format!("Host: localhost:80\r\nAuthorization: Bearer {TOKEN}");
        let post = |headers: &str| {
            check(&head("POST /show", &format!("{auth}{headers}")), 80, TOKEN).map(|h| h.length)
        };
        assert_eq!(post(""), Err(411));
        assert_eq!(post("\r\nContent-Length: +1"), Err(400));
        assert_eq!(
            post("\r\nContent-Length: 99999999999999999999999"),
            Err(413)
        );
        assert_eq!(post("\r\nContent-Length: 16385"), Err(413));
        assert_eq!(post("\r\nContent-Length: 1\r\nContent-Length: 2"), Err(400));
        assert_eq!(
            post("\r\nContent-Length: 1\r\nHost: localhost:80"),
            Err(400)
        );
        assert_eq!(post("\r\nTransfer-Encoding: chunked"), Err(400));
        assert_eq!(post("\r\nContent-Length : 1"), Err(400));
        assert_eq!(post("\r\nX: a\nOrigin: b\r\nContent-Length: 1"), Err(400));
        assert_eq!(post("\r\nno colon"), Err(400));
        for first in ["GET /show", "OPTIONS /show"] {
            assert_eq!(check(&head(first, &auth), 80, TOKEN), Err(405));
        }
        for bytes in [
            &b""[..],
            b"\xff\xfe",
            b"POST",
            b"POST /show HTTP/1.0",
            b"\r\n\r\n",
        ] {
            assert_eq!(check(bytes, 80, TOKEN), Err(400));
        }
    }

    fn args(line: &[&str]) -> Vec<String> {
        line.iter().map(|a| a.to_string()).collect()
    }

    #[test]
    fn command_lines() {
        let read = |line: &[&str]| command(&args(line), Vec::new);
        assert_eq!(
            read(&[
                "--show",
                "a\n b",
                "--for",
                "5",
                "--id",
                "x",
                "--progress",
                "140"
            ]),
            Command::show("a b", "x", Some(100.0), Some(5.0))
        );
        assert!(
            read(&["--show", "--id"])
                .is_some_and(|c| c == Command::show("--id", "", None, None).unwrap())
        );
        assert_eq!(read(&["--clear", "x"]), Some(Command::Clear("x".into())));
        for wrong in [
            &["--show"][..],
            &["--show", " "],
            &["--show", "a", "--id"],
            &["--show", "a", "--what", "b"],
            &["--show", "a", "--progress", "50%"],
            &["--show", "a", "--for", "inf"],
            &["--clear", ""],
            &["--clear", "x", "y"],
            &["--agent-event", "claude"],
            &["--agent-event", "codex", "not json"],
        ] {
            assert_eq!(read(wrong), None, "{wrong:?}");
        }
    }

    #[test]
    fn a_command_survives_the_trip() {
        for c in [
            Command::show("é \"x\"", "", None, None).unwrap(),
            Command::show("a", "b", Some(12.5), Some(3.0)).unwrap(),
            Command::Clear("b".into()),
            Command::Agent(
                Event::from_state("aider", "waiting", None, Some("/a"), Some("?")).unwrap(),
            ),
        ] {
            let (path, body) = c.request();
            assert_eq!(Command::read(path, &body), Some(c));
        }
        assert_eq!(Command::read("/other", &object([])), None);
        assert_eq!(Command::read("/show", &Json::Null), None);
    }

    #[test]
    fn tiles_replace_expire_and_stay_few() {
        let now = Instant::now();
        let tile = |id: &str, seconds: Option<u64>| Tile {
            id: id.into(),
            text: "t".into(),
            progress: None,
            until: seconds.map(|s| now + Duration::from_secs(s)),
        };
        let mut tiles = Tiles::default();
        tiles.show(tile("a", None));
        tiles.show(tile("", Some(5)));
        tiles.show(tile("", Some(9)));
        tiles.show(tile("a", Some(7)));
        assert_eq!(tiles.list().len(), 3);
        assert_eq!(tiles.expire(now), Some(Duration::from_secs(5)));
        assert_eq!(
            tiles.expire(now + Duration::from_secs(7)),
            Some(Duration::from_secs(2))
        );
        assert_eq!(tiles.list().len(), 1);
        for i in 0..20 {
            tiles.show(tile(&i.to_string(), None));
        }
        assert_eq!(tiles.list().len(), MAX_TILES);
        assert_eq!(tiles.list()[0].id, "19");
        assert_eq!(tiles.expire(now), None);
    }

    #[test]
    fn hostile_text_is_tamed() {
        assert_eq!(clean("  a\r\n\tb \u{202e}c\u{7}\u{e0000} ", 9), "a b c");
        assert_eq!(clean("abcdef", 4), "abc…");
        assert_eq!(clean("abcd", 4), "abcd");
        assert_eq!(clean("👩\u{200d}🚀", 9), "👩\u{200d}🚀");
    }

    #[test]
    fn a_script_reaches_the_island() {
        let folder = std::env::temp_dir().join(format!("orbit-local-{}", std::process::id()));
        let file = folder.join("local.json");
        let (tiles, agents) = (
            Arc::<Mutex<Tiles>>::default(),
            Arc::<Mutex<Agents>>::default(),
        );
        let local = Local::start(
            file.clone(),
            Some(tiles.clone()),
            Some(agents.clone()),
            |_| {},
        )
        .unwrap();
        // Silent, then broken calls do not stop it.
        let silent = TcpStream::connect(local.address).unwrap();
        drop(silent);
        TcpStream::connect(local.address)
            .unwrap()
            .write_all(b"\0\r\n\r\n")
            .unwrap();
        assert_eq!(
            run(&args(&["--show", "hello", "--id", "a"]), Some(&file)),
            0
        );
        assert_eq!(tiles.lock().unwrap().list()[0].text, "hello");
        assert_eq!(run(&args(&["--clear", "a"]), Some(&file)), 0);
        assert!(tiles.lock().unwrap().list().is_empty());
        let event = ["--agent-event", "x", "--state", "waiting"];
        assert_eq!(run(&args(&event), Some(&file)), 0);
        assert_eq!(agents.lock().unwrap().list()[0].state, State::Waiting);
        drop(local);
        assert!(!file.exists());
        assert_eq!(run(&args(&["--clear", "a"]), Some(&file)), 1);

        let _local = Local::start(file.clone(), None, Some(agents), |_| {}).unwrap();
        assert_eq!(run(&args(&["--show", "off"]), Some(&file)), 1);
        assert_eq!(run(&args(&event), Some(&file)), 0);
        drop(_local);
        std::fs::remove_dir_all(folder).unwrap();
    }

    #[test]
    fn a_question_waits_for_the_click() {
        let folder = std::env::temp_dir().join(format!("orbit-ask-{}", std::process::id()));
        let file = folder.join("local.json");
        let agents = Arc::<Mutex<Agents>>::default();
        let local = Local::start(file.clone(), None, Some(agents.clone()), |_| {}).unwrap();
        let ask = |command: &str| {
            let json = format!(
                r#"{{"session_id":"s","cwd":"/a","hook_event_name":"PermissionRequest","tool_name":"Bash","tool_input":{{"command":"{command}"}}}}"#
            );
            let file = file.clone();
            let before = agents.lock().unwrap().newest();
            let hook = std::thread::spawn(move || {
                run(&args(&["--agent-event", "claude", &json]), Some(&file))
            });
            loop {
                let now = agents.lock().unwrap().newest();
                if now != before {
                    return (hook, now.unwrap());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        };
        let state = || agents.lock().unwrap().list()[0].state;
        let later = || Instant::now() + Duration::from_secs(1);

        let (hook, n) = ask("ls");
        assert_eq!(state(), State::Waiting);
        let lines = agents
            .lock()
            .unwrap()
            .question("claude", "s")
            .unwrap()
            .lines
            .clone();
        assert_eq!(lines, ["ls"]);
        // Too soon, then for another one.
        agents.lock().unwrap().answer(n, true, Instant::now());
        agents.lock().unwrap().answer(n + 1, true, later());
        assert!(!hook.is_finished());
        agents.lock().unwrap().answer(n, true, later());
        assert_eq!(hook.join().unwrap(), ALLOW);
        assert_eq!(state(), State::Running);

        // Something hidden is never allowed from here.
        let (hook, n) = ask("ls \u{202e}");
        agents.lock().unwrap().answer(n, true, later());
        assert!(!hook.is_finished());
        agents.lock().unwrap().answer(n, false, later());
        assert_eq!(hook.join().unwrap(), DENY);

        // Answered in the window of the agent, or the island closes: nothing is decided.
        let (hook, _) = ask("ls");
        let done = args(&["--agent-event", "claude", "--state", "resumed", "--id", "s"]);
        assert_eq!(run(&done, Some(&file)), 0);
        assert_eq!(hook.join().unwrap(), 1);
        assert_eq!(state(), State::Running);

        let allow = decision(ALLOW, None).unwrap().to_string();
        assert!(allow.contains(r#""behavior":"allow""#), "{allow}");
        assert!(decision(0, None).is_none() && decision(1, None).is_none());
        drop(local);
        std::fs::remove_dir_all(folder).unwrap();
    }
    #[test]
    fn the_answers_chosen_go_back_to_the_hook() {
        let folder = std::env::temp_dir().join(format!("orbit-pick-{}", std::process::id()));
        let file = folder.join("local.json");
        let agents = Arc::<Mutex<Agents>>::default();
        let _local = Local::start(file.clone(), None, Some(agents.clone()), |_| {}).unwrap();
        let input = r#"{"questions":[{"question":"Colour?","header":"C","options":[{"label":"Red","description":"r"},{"label":"Blue","description":"b"}],"multiSelect":false},{"question":"With \"é\"?","header":"T","options":[{"label":"A","description":""},{"label":"B","description":""},{"label":"C","description":""}],"multiSelect":true}],"more":1}"#;
        let json = format!(
            r#"{{"session_id":"s","cwd":"/a","hook_event_name":"PermissionRequest","tool_name":"AskUserQuestion","tool_input":{input}}}"#
        );
        let hook = std::thread::spawn(move || {
            super::run(&args(&["--agent-event", "claude", &json]), Some(&file))
        });
        let number = loop {
            if let Some(number) = agents.lock().unwrap().newest() {
                break number;
            }
            std::thread::sleep(Duration::from_millis(5));
        };
        let mut now = Instant::now();
        let mut pick = |pick, later| {
            now += Duration::from_secs(later);
            let mut agents = agents.lock().unwrap();
            agents.pick(number, pick, now);
            agents.question("claude", "s").map(|q| q.at)
        };
        // Too soon, then no such answer.
        assert_eq!(pick(Pick::Answer(0), 0), Some(0));
        assert_eq!(pick(Pick::Answer(2), 1), Some(0));
        assert_eq!(pick(Pick::Answer(0), 0), Some(1));
        assert_eq!(pick(Pick::Back, 1), Some(0));
        assert_eq!(pick(Pick::Answer(1), 1), Some(1));
        // The second click of a double one chooses nothing in the next question.
        assert_eq!(pick(Pick::Answer(1), 0), Some(1));
        assert_eq!(pick(Pick::Next, 1), Some(1), "nothing chosen");
        for i in [2, 1, 0, 1] {
            assert_eq!(pick(Pick::Answer(i), 0), Some(1));
        }
        // A yes is no answer.
        agents
            .lock()
            .unwrap()
            .answer(number, true, Instant::now() + Duration::from_secs(60));
        assert_eq!(pick(Pick::Next, 0), None);
        let (code, said) = hook.join().unwrap();
        assert_eq!(code, ALLOW);
        let wanted = input.replace(
            r#""more":1"#,
            r#""more":1,"answers":{"Colour?":"Blue","With \"é\"?":"A, C"}"#,
        );
        let wanted = format!(
            r#"{{"hookSpecificOutput":{{"hookEventName":"PermissionRequest","decision":{{"behavior":"allow","updatedInput":{wanted}}}}}}}"#
        );
        assert_eq!(said, parse_json(wanted.as_bytes()));
        assert_eq!(agents.lock().unwrap().list()[0].state, State::Running);
        std::fs::remove_dir_all(folder).unwrap();
    }
}
