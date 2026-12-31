use super::*;
use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore};

/// Stands for the PC: writes down what it is asked.
struct Fake {
    folder: PathBuf,
    commands: Mutex<Vec<Command>>,
    events: Mutex<Vec<Event>>,
    saved: Mutex<Vec<u8>>,
    room: u64,
    /// Happens once, while a file is being received.
    meanwhile: Mutex<Option<Box<dyn FnOnce() + Send>>>,
    /// For a person who looks at `serve_for_a_browser`.
    loud: bool,
}

impl Pc for Fake {
    fn run(&self, command: Command) {
        if self.loud {
            println!("{command:?}");
        }
        self.commands.lock().unwrap().push(command);
    }
    fn status(&self) -> Json {
        object([
            ("cpu", Json::Number(12.0)),
            ("memory", Json::Number(48.0)),
            ("free", Json::Number(212e9)),
            ("battery", Json::Number(80.0)),
            ("plugged", Json::Bool(true)),
            ("uptime", Json::Number(93_784.0)),
        ])
    }
    fn name(&self) -> String {
        "PC-<b>test</b>".into()
    }
    fn folder(&self) -> Option<PathBuf> {
        if let Some(act) = self.meanwhile.lock().unwrap().take() {
            act();
        }
        Some(self.folder.clone())
    }
    fn room(&self, _: &Path) -> u64 {
        self.room
    }
    fn save(&self, secret: &[u8]) {
        *self.saved.lock().unwrap() = secret.into();
    }
    fn event(&self, event: Event) {
        if self.loud {
            println!("{event:?}");
        }
        self.events.lock().unwrap().push(event);
    }
    fn changed(&self) {}
}

const HOME: Network = Network {
    ip: Ipv4Addr::LOCALHOST,
    prefix: 8,
    mac: [2, 0, 0, 0, 0, 0x1f],
};

fn fake() -> Fake {
    let folder = std::env::temp_dir().join(format!("orbit-{}", hex(&random::<8>().unwrap())));
    Fake {
        folder,
        commands: Mutex::default(),
        events: Mutex::default(),
        saved: Mutex::default(),
        room: u64::MAX,
        meanwhile: Mutex::default(),
        loud: false,
    }
}

fn start() -> (Server, Arc<Fake>) {
    start_with(fake())
}

fn start_with(pc: Fake) -> (Server, Arc<Fake>) {
    let pc = Arc::new(pc);
    let mut server = Server::new(None, pc.clone()).unwrap();
    // Each test has its own address: the limits are per address.
    static NEXT: std::sync::atomic::AtomicU8 = std::sync::atomic::AtomicU8::new(2);
    let ip = Ipv4Addr::new(127, 0, 0, NEXT.fetch_add(1, Ordering::SeqCst));
    server.listen(Some(Network { ip, ..HOME })).unwrap();
    (server, pc)
}

type Client = StreamOwned<ClientConnection, TcpStream>;

/// Checks the certificate for real, as its own authority.
fn connect(server: &Server) -> Client {
    let mut roots = RootCertStore::empty();
    let certificate = server.shared.identity.certificate.clone();
    roots.add(certificate.into()).unwrap();
    let config = ClientConfig::builder_with_provider(provider())
        .with_protocol_versions(&[&rustls::version::TLS13])
        .unwrap()
        .with_root_certificates(roots)
        .with_no_client_auth();
    let name = ServerName::try_from("ilot").unwrap();
    let tls = ClientConnection::new(Arc::new(config), name).unwrap();
    let tcp = TcpStream::connect(server.host().unwrap()).unwrap();
    tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
    StreamOwned::new(tls, tcp)
}

/// Sends these exact bytes and reads one reply. Status 0 when the server just closes.
fn raw(c: &mut Client, bytes: &[u8]) -> (u16, String) {
    let _ = c.write_all(bytes);
    let _ = c.flush();
    let mut all = Vec::new();
    let mut byte = [0];
    while head_end(&all).is_none() {
        match c.read(&mut byte) {
            Ok(1) => all.push(byte[0]),
            _ => return (0, String::new()),
        }
    }
    let head = String::from_utf8(all).unwrap();
    let length = head.split("Content-Length: ").nth(1).unwrap();
    let length = length.split("\r\n").next().unwrap().parse().unwrap();
    let mut body = vec![0; length];
    if c.read_exact(&mut body).is_err() {
        return (0, String::new());
    }
    let status = head[9..12].parse().unwrap();
    (status, head + &String::from_utf8_lossy(&body))
}

fn ask(s: &Server, c: &mut Client, line: &str, token: &str, body: &[u8]) -> (u16, String) {
    let host = s.host().unwrap();
    let origin = match line.starts_with("POST") {
        true => format!(
            "Origin: https://{host}\r\nContent-Length: {}\r\n",
            body.len()
        ),
        false => String::new(),
    };
    let head = format!(
        "{line} HTTP/1.1\r\nHost: {host}\r\nCookie: other=1; {COOKIE}={token}\r\n{origin}\r\n"
    );
    raw(c, &[head.as_bytes(), body].concat())
}

fn once(s: &Server, line: &str, token: &str, body: &[u8]) -> (u16, String) {
    ask(s, &mut connect(s), line, token, body)
}

fn code(s: &Server) -> String {
    s.pair().unwrap().split_once('#').unwrap().1.into()
}

fn try_code(s: &Server, code: &str) -> (u16, String) {
    let body = format!(r#"{{"code":"{code}","name":" Pixel\u202e\n <b>9</b> "}}"#);
    once(s, "POST /api/pair", "", body.as_bytes())
}

/// Waits for the question, then answers it.
fn answering(s: &Server, accept: bool, code: &str) -> (u16, String) {
    std::thread::scope(|scope| {
        scope.spawn(|| {
            let end = Instant::now() + Duration::from_secs(10);
            while Instant::now() < end {
                if let Some(a) = s.asking() {
                    assert_eq!(a.name, "Pixel <b>9</b>");
                    s.answer(a.id + 1, !accept);
                    return s.answer(a.id, accept);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
        });
        try_code(s, code)
    })
}

fn paired(s: &Server) -> String {
    let (status, reply) = answering(s, true, &code(s));
    assert_eq!(status, 200);
    assert!(reply.contains("; Secure; HttpOnly; SameSite=Strict\r\n"));
    let token = reply.split(&format!("{COOKIE}=")).nth(1).unwrap();
    token.split(';').next().unwrap().into()
}

#[test]
fn a_phone_pairs_once_and_only_when_accepted() {
    let (s, pc) = start();
    assert_eq!(once(&s, "GET /api/status", "", b"").0, 401);
    let first = code(&s);
    assert_eq!(answering(&s, false, &first).0, 403);
    assert_eq!(try_code(&s, &first).0, 403, "used");
    assert!(s.devices().is_empty());

    let old = code(&s);
    let new = code(&s);
    assert_eq!(try_code(&s, &old).0, 403, "replaced");
    assert_eq!(answering(&s, true, &new).0, 200);
    assert_eq!(s.devices()[0].name, "Pixel <b>9</b>");
    assert!(s.asking().is_none());

    let token = paired(&s);
    assert_eq!(once(&s, "GET /api/status", &token, b"").0, 200);
    let saved = pc.saved.lock().unwrap().clone();
    assert!(!String::from_utf8_lossy(&saved).contains(&token));
    // The next run knows the phone, with the same certificate.
    let again = Server::new(Some(&saved), pc.clone()).unwrap();
    assert_eq!(again.devices(), s.devices());
    assert_eq!(again.fingerprint(), s.fingerprint());
}

#[test]
fn a_late_or_cancelled_code_is_refused() {
    let (s, _) = start();
    let late = code(&s);
    s.shared.lock().code.as_mut().unwrap().1 = Instant::now();
    assert_eq!(try_code(&s, &late).0, 403);
    let cancelled = code(&s);
    s.cancel_pairing();
    assert_eq!(try_code(&s, &cancelled).0, 403);
}

#[test]
fn guesses_are_limited() {
    let (s, _) = start();
    let token = paired(&s);
    let right = code(&s);
    for _ in 0..MAX_FAILURES {
        assert_eq!(try_code(&s, "00").0, 403);
    }
    assert_eq!(try_code(&s, &right).0, 429);
    assert_eq!(once(&s, "GET /api/status", "00", b"").0, 429);
    assert_eq!(once(&s, "GET /api/status", &token, b"").0, 200);
    let mut state = s.shared.lock();
    for i in 0..1000 {
        state.failed(Ipv4Addr::from_bits(i));
    }
    assert_eq!(state.failures.len(), 256);
}

#[test]
fn a_revoked_phone_is_cut_at_once() {
    let (s, pc) = start();
    let token = paired(&s);
    let mut idle = connect(&s);
    let down = br#"[{"t":"down","b":"left"}]"#;
    assert_eq!(ask(&s, &mut idle, "POST /api/input", &token, down).0, 200);
    let version = s.shared.lock().version;
    std::thread::scope(|scope| {
        let line = format!("GET /api/events?since={version}");
        let (s, token) = (&s, &token);
        let waiting = scope.spawn(move || {
            let begun = Instant::now();
            (once(s, &line, token, b"").0, begun.elapsed())
        });
        std::thread::sleep(Duration::from_millis(300));
        s.revoke(&s.devices()[0].hash);
        let (status, time) = waiting.join().unwrap();
        assert!(status != 200 && time < Duration::from_secs(5), "{status}");
    });
    assert_eq!(ask(&s, &mut idle, "GET /api/status", &token, b"").0, 0);
    assert_eq!(once(&s, "GET /api/status", &token, b"").0, 401);
    // The button it held is released.
    let last = Command::Button(Button::Left, false);
    assert_eq!(pc.commands.lock().unwrap().last(), Some(&last));
    let saved = pc.saved.lock().unwrap().clone();
    assert!(decode(&saved).unwrap().1.is_empty());
}

#[test]
fn a_file_already_received_is_dropped_once_its_connection_is_cut() {
    for revoked in [true, false] {
        let (s, pc) = start();
        let token = paired(&s);
        let (shared, device) = (s.shared.clone(), s.devices()[0].hash);
        *pc.meanwhile.lock().unwrap() = Some(Box::new(move || match revoked {
            true => shared.revoke(&device),
            // What `listen(None)` does.
            false => shared.lock().cut(None),
        }));
        // The body comes with the head: no later read can fail.
        assert_eq!(once(&s, "POST /api/upload?name=a", &token, b"12").0, 0);
        std::thread::sleep(Duration::from_millis(200));
        assert!(pc.events.lock().unwrap().is_empty(), "{revoked}");
        assert_eq!(pc.folder.read_dir().unwrap().count(), 0);
        std::fs::remove_dir(&pc.folder).unwrap();
    }
}

#[test]
fn other_sites_and_other_names_are_refused() {
    let (s, pc) = start();
    let token = paired(&s);
    let host = s.host().unwrap();
    let get = |host: &str, more: &str| {
        let head = format!(
            "GET /api/status HTTP/1.1\r\nHost: {host}\r\nCookie: {COOKIE}={token}\r\n{more}\r\n"
        );
        raw(&mut connect(&s), head.as_bytes()).0
    };
    assert_eq!(get(host, ""), 200);
    assert_eq!(get(host, "Sec-Fetch-Site: same-origin\r\n"), 200);
    for other in ["evil.example", "127.0.0.1", "localhost:48620", ""] {
        assert_eq!(get(other, ""), 421, "{other}");
    }
    assert_eq!(get(host, &format!("Host: {host}\r\n")), 421);
    assert_eq!(get(host, "Sec-Fetch-Site: cross-site\r\n"), 403);
    // A WebSocket always names its page.
    let upgrade = "Upgrade: websocket\r\nConnection: Upgrade\r\nOrigin: https://evil.example\r\n";
    assert_eq!(get(host, upgrade), 403);

    let post = |origin: &str| {
        let head = format!(
            "POST /api/power HTTP/1.1\r\nHost: {host}\r\nCookie: {COOKIE}={token}\r\n{origin}Content-Length: 13\r\n\r\n{{\"do\":\"lock\"}}"
        );
        raw(&mut connect(&s), head.as_bytes()).0
    };
    for origin in [
        "",
        "Origin: null\r\n",
        "Origin: https://evil.example\r\n",
        &format!("Origin: http://{host}\r\n"),
        &format!("Origin: https://{host}.evil.example\r\n"),
        &format!("Origin: https://{host}\r\nOrigin: https://{host}\r\n"),
        &format!("Origin: https://{host}\r\nSec-Fetch-Site: same-site\r\n"),
    ] {
        assert_eq!(post(origin), 403, "{origin}");
    }
    assert!(pc.commands.lock().unwrap().is_empty());
    assert_eq!(post(&format!("Origin: https://{host}\r\n")), 200);
    assert_eq!(*pc.commands.lock().unwrap(), [Command::Power(Power::Lock)]);
}

#[test]
fn huge_and_truncated_requests_are_refused() {
    let (s, pc) = start();
    let token = paired(&s);
    let long = format!("GET /{} HTTP/1.1\r\n", "a".repeat(MAX_HEAD));
    assert_eq!(raw(&mut connect(&s), long.as_bytes()).0, 431);
    let big = vec![b' '; (16 << 10) + 1];
    assert_eq!(once(&s, "POST /api/input", &token, &big).0, 413);
    let host = s.host().unwrap();
    let head = |path: &str, length: u64| {
        format!(
            "POST {path} HTTP/1.1\r\nHost: {host}\r\nOrigin: https://{host}\r\nCookie: {COOKIE}={token}\r\nContent-Length: {length}\r\n\r\n"
        )
    };
    let upload = "/api/upload?name=a.txt";
    let too_long = head(upload, MAX_FILE + 1);
    assert_eq!(raw(&mut connect(&s), too_long.as_bytes()).0, 413);

    // Cut in the middle: nothing stays, and nobody is told.
    let mut c = connect(&s);
    c.write_all(format!("{}half", head(upload, 1000)).as_bytes())
        .unwrap();
    c.flush().unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pc.folder.read_dir().unwrap().count(), 1);
    c.sock.shutdown(Shutdown::Both).unwrap();
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(pc.folder.read_dir().unwrap().count(), 0);
    assert!(pc.events.lock().unwrap().is_empty());
    std::fs::remove_dir(&pc.folder).unwrap();
}

#[test]
fn a_stranger_cannot_stay_nor_take_every_place() {
    let (s, _) = start();
    let begun = Instant::now();
    let mut slow = connect(&s);
    // One byte from time to time does not buy more.
    let status = loop {
        if slow.write_all(b"G").and_then(|_| slow.flush()).is_err() {
            break 0;
        }
        slow.sock
            .set_read_timeout(Some(Duration::from_millis(500)))
            .unwrap();
        match slow.read(&mut [0]) {
            // Windows says the second one.
            Err(e)
                if matches!(
                    e.kind(),
                    io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut
                ) => {}
            _ => break 0,
        }
        assert!(begun.elapsed() < STRANGER_LIFE * 2);
    };
    assert_eq!(status, 0);
    let host = s.host().unwrap();
    let mut held: Vec<_> = (0..MAX_PER_ADDRESS + 5)
        .map(|_| TcpStream::connect(host).unwrap())
        .collect();
    std::thread::sleep(Duration::from_millis(200));
    assert!(s.shared.lock().open.len() <= MAX_PER_ADDRESS);
    held.clear();
    std::thread::sleep(Duration::from_millis(200));
    assert!(s.shared.lock().open.is_empty());
}

#[test]
fn files_and_text_arrive() {
    let (s, pc) = start();
    let token = paired(&s);
    let mut c = connect(&s);
    let big = vec![7; 300_000];
    for (name, body) in [
        ("a.txt", &b"one"[..]),
        ("..%2F..%5Ca.txt", b"two"),
        ("vide", b""),
        ("%C3%A9.bin", &big),
    ] {
        let line = format!("POST /api/upload?name={name}");
        assert_eq!(ask(&s, &mut c, &line, &token, body).0, 200, "{name}");
    }
    let read = |n: &str| std::fs::read(pc.folder.join(n)).unwrap();
    assert_eq!(read("a.txt"), b"one");
    assert_eq!(read("a (2).txt"), b"two");
    assert_eq!(read("vide"), b"");
    assert_eq!(read("é.bin"), big);
    assert_eq!(pc.folder.read_dir().unwrap().count(), 4);
    assert_eq!(
        ask(&s, &mut c, "POST /api/text", &token, "salut é".as_bytes()).0,
        200
    );
    let text = Event::Text {
        from: "Pixel <b>9</b>".into(),
        text: "salut é".into(),
    };
    assert_eq!(pc.events.lock().unwrap().last(), Some(&text));
    assert_eq!(ask(&s, &mut c, "POST /api/text", &token, b"\xff").0, 400);

    // The other way: only by the number of an offer.
    assert!(!s.offer(pc.folder.clone()));
    assert!(s.offer(pc.folder.join("a.txt")));
    let events = once(&s, "GET /api/events", &token, b"").1;
    let json = parse_json(events.split("\r\n\r\n").nth(1).unwrap().as_bytes()).unwrap();
    let id = json.list("offers")[0].number("id").unwrap();
    assert!(!events.contains(&*pc.folder.to_string_lossy()), "no path");
    let (status, file) = once(&s, &format!("GET /file/{id}"), &token, b"");
    assert!(status == 200 && file.ends_with("\r\n\r\none"));
    assert!(file.contains("attachment; filename*=UTF-8''a.txt\r\n"));
    assert_eq!(once(&s, &format!("GET /file/{id}"), "", b"").0, 401);
    for path in ["/file/9999", "/file/..%2Fa.txt", "/file/", "/file/-1", "/x"] {
        assert_eq!(once(&s, &format!("GET {path}"), &token, b"").0, 404);
    }
    std::fs::remove_dir_all(&pc.folder).unwrap();
}

#[test]
fn a_full_disk_refuses_files() {
    let (s, pc) = start_with(Fake {
        room: SPARE_ROOM + 2,
        ..fake()
    });
    let token = paired(&s);
    assert_eq!(once(&s, "POST /api/upload?name=a", &token, b"12").0, 200);
    assert_eq!(once(&s, "POST /api/upload?name=b", &token, b"123").0, 507);
    assert_eq!(pc.folder.read_dir().unwrap().count(), 1);
    std::fs::remove_dir_all(&pc.folder).unwrap();
}

#[test]
fn leaving_the_network_ends_everything() {
    let (mut s, _) = start();
    let token = paired(&s);
    let mut open = connect(&s);
    assert_eq!(ask(&s, &mut open, "GET /api/status", &token, b"").0, 200);
    let host = s.host().unwrap().to_owned();
    let network = s.network();
    let code = code(&s);
    s.listen(None).unwrap();
    assert!(TcpStream::connect(&host).is_err());
    assert_eq!(raw(&mut open, b"GET / HTTP/1.1\r\n\r\n").0, 0);
    assert_eq!(s.pair(), None);
    // The same place again: the phone is still known, the code is not.
    s.listen(network).unwrap();
    assert_eq!(once(&s, "GET /api/status", &token, b"").0, 200);
    assert_eq!(try_code(&s, &code).0, 403);
}

#[test]
fn only_neighbours_are_heard() {
    let home = Network {
        ip: Ipv4Addr::new(192, 168, 1, 20),
        prefix: 24,
        ..HOME
    };
    assert!(home.contains(Ipv4Addr::new(192, 168, 1, 255)));
    assert!(!home.contains(Ipv4Addr::new(192, 168, 2, 20)));
    let all = Network { prefix: 0, ..home };
    assert!(!all.contains(home.ip));
    let one = Network { prefix: 32, ..home };
    assert!(one.contains(home.ip) && !one.contains(Ipv4Addr::new(192, 168, 1, 21)));
}

#[test]
fn hostile_file_names_become_plain() {
    for (name, wanted) in [
        ("photo.jpg", "photo.jpg"),
        ("../../x.txt", "x.txt"),
        (r"C:\Windows\x.dll", "x.dll"),
        ("a.txt:hidden", "a.txt_hidden"),
        ("..", "_"),
        ("", "_"),
        ("/", "_"),
        (".bashrc", "_.bashrc"),
        ("x.txt. . ", "x.txt"),
        ("con", "_con"),
        ("NUL.tar.gz", "_NUL.tar.gz"),
        ("com1.txt", "_com1.txt"),
        ("COM¹", "_COM¹"),
        ("com10.txt", "com10.txt"),
        ("CON .txt", "_CON .txt"),
        ("Desktop.ini", "_Desktop.ini"),
        ("a\u{202e}gpj.exe", "agpj.exe"),
        ("a\r\nb\0.txt", "ab.txt"),
        ("a<b>|?*\".txt", "a_b_____.txt"),
    ] {
        assert_eq!(file_name(name), wanted, "{name:?}");
    }
    let long = file_name(&format!("{}.jpeg", "é".repeat(5000)));
    assert!(long.ends_with("é.jpeg") && long.chars().count() == 105);
    assert!(file_name(&".".repeat(5000)).len() < 200);
    // Cut just after a dot, which Windows would drop.
    let cut = file_name(&format!("{}. {}", "a".repeat(98), "b".repeat(20)));
    assert_eq!(cut, "a".repeat(98));
}

#[test]
fn commands_are_checked() {
    let read = |s: &str| commands(&parse_json(s.as_bytes()).unwrap());
    assert_eq!(
        read(r#"[{"t":"move","x":1e999,"y":-3},{"t":"key","k":"copy"},{"t":"type","s":"é\n"}]"#),
        Some(vec![
            Command::Move(4000, -3),
            Command::Keys(&[0x11, 0x43]),
            Command::Type("é\n".into()),
        ])
    );
    for bad in [
        "{}",
        r#"[{"t":"key","k":"power"}]"#,
        r#"[{"t":"type","s":"\u001b"}]"#,
        r#"[{"t":"move","x":1}]"#,
        r#"[{"t":"down","b":"middle"}]"#,
    ] {
        assert_eq!(read(bad), None, "{bad}");
    }
    let many = format!("[{}]", vec![r#"{"t":"scroll","y":1}"#; 65].join(","));
    assert_eq!(read(&many), None);
}

#[test]
fn the_page_needs_nothing_from_elsewhere() {
    let (s, _) = start();
    let (status, page) = once(&s, "GET /", "", b"");
    assert_eq!(status, 200);
    assert!(page.contains("default-src 'none'") && !page.contains("{nonce}"));
    let html = page.split_once("\r\n\r\n").unwrap().1;
    for outside in [
        "http:",
        "https:",
        "@import",
        "innerHTML",
        " style=",
        " onclick=",
    ] {
        assert!(!html.contains(outside), "{outside}");
    }
}

#[test]
fn a_crowd_of_strangers_does_not_push_out_a_phone() {
    let (s, _) = start();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    // The end of the caller, and its number once let in.
    let begin = |ip: u32| {
        let there = TcpStream::connect(listener.local_addr().unwrap()).unwrap();
        there.set_nonblocking(true).unwrap();
        let here = listener.accept().unwrap().0;
        (there, s.shared.admit(&here, Ipv4Addr::from_bits(ip)))
    };
    let (mut phone, id) = begin(1);
    let known = Some([1; 32]);
    s.shared.lock().open.get_mut(&id.unwrap()).unwrap().device = known;
    let (mut first, _) = begin(2);
    let crowd: Vec<_> = (3..200).map(begin).collect();
    assert_eq!(s.shared.lock().open.len(), MAX_CONNECTIONS);
    assert!(crowd.last().unwrap().1.is_none());
    // Zero bytes: closed. An error: still open, with nothing to read.
    assert_eq!(first.read(&mut [0]).ok(), Some(0));
    assert!(phone.read(&mut [0]).is_err());
}

/// `cargo test serve_for_a_browser -- --ignored --nocapture`, then open the address it prints.
/// Accepts every phone that has the code.
#[test]
#[ignore = "runs until killed"]
fn serve_for_a_browser() {
    let pc = Arc::new(Fake {
        loud: true,
        ..fake()
    });
    let mut s = Server::new(None, pc.clone()).unwrap();
    s.listen(Some(HOME)).unwrap();
    std::fs::create_dir_all(&pc.folder).unwrap();
    let file = pc.folder.join("facture d'été.pdf");
    std::fs::write(&file, vec![b'x'; 1_500_000]).unwrap();
    s.offer(file);
    println!("pid {}", std::process::id());
    println!("folder {}", pc.folder.display());
    println!("open {}", s.pair().unwrap());
    loop {
        std::thread::sleep(Duration::from_millis(1500));
        if let Some(a) = s.asking() {
            println!("{a:?}");
            s.answer(a.id, true);
        }
    }
}
