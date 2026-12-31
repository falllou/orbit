//! The file explorer that the Start menu works with: the one of Windows, Arke, or another program.
//! Arke is asked through the interface it documents for other apps (`arke.exe --api`), and finds
//! files itself. Any other program only gets the folder to open.

use crate::json::{Json, object, parse_json};
use std::path::{Path, PathBuf};

const FILE: &str = "explorer.json";
/// All that Arke gives at once, to find the files of the user among those of the programs.
#[cfg(windows)]
const MOST_HITS: usize = 1000;
#[cfg(windows)]
const MOST_BYTES: u64 = 1 << 20;

#[derive(Clone, Debug, Default, PartialEq)]
pub enum Explorer {
    #[default]
    Windows,
    Arke,
    Other(PathBuf),
}

impl Explorer {
    /// `None` for what is not a program: a script would start its interpreter.
    pub fn other(path: PathBuf) -> Option<Explorer> {
        let exe = path
            .extension()
            .is_some_and(|e| e.eq_ignore_ascii_case("exe"));
        if !exe || !path.is_absolute() || path.to_str().is_none() {
            return None;
        }
        // Picked by hand, Arke still searches.
        let name = path
            .file_name()
            .is_some_and(|n| n.eq_ignore_ascii_case("arke.exe"));
        Some(match name && arke().as_ref() == Some(&path) {
            true => Explorer::Arke,
            false => Explorer::Other(path),
        })
    }

    fn write(&self) -> String {
        match self {
            Explorer::Windows => object([]),
            Explorer::Arke => object([("app", "arke".into())]),
            Explorer::Other(p) => object([("program", p.to_str().unwrap_or("").into())]),
        }
        .to_string()
    }

    fn read(bytes: &[u8]) -> Explorer {
        let json = parse_json(bytes).unwrap_or(Json::Null);
        if json.str("app") == Some("arke") {
            return Explorer::Arke;
        }
        let program = json.str("program").map(PathBuf::from);
        program.and_then(Explorer::other).unwrap_or_default()
    }

    pub fn load() -> Explorer {
        let file = crate::store::path(FILE).and_then(|p| std::fs::read(p).ok());
        Explorer::read(&file.unwrap_or_default())
    }

    pub fn save(&self) -> std::io::Result<()> {
        let path = crate::store::path(FILE).ok_or(std::io::ErrorKind::NotFound)?;
        crate::store::replace_file(&path, self.write().as_bytes())
    }
}

/// Where the installer of Arke puts it.
pub fn arke() -> Option<PathBuf> {
    let roots = [("LOCALAPPDATA", r"Programs\Arke"), ("ProgramFiles", "Arke")];
    let files = roots
        .into_iter()
        .filter_map(|(root, rest)| Some(Path::new(&std::env::var_os(root)?).join(rest)));
    files.map(|f| f.join("arke.exe")).find(|f| f.is_file())
}

fn search_request(text: &str, most: usize) -> String {
    object([
        ("v", Json::Number(1.0)),
        ("cmd", "search".into()),
        ("query", text.into()),
        ("limit", Json::Number(most as f64)),
    ])
    .to_string()
}

fn open_request(path: &str) -> String {
    object([
        ("v", Json::Number(1.0)),
        ("cmd", "open".into()),
        ("path", path.into()),
    ])
    .to_string()
}

/// What an app or Windows keeps for itself: rarely what is looked for.
fn of_a_program(path: &Path) -> bool {
    let path = path.to_string_lossy().to_lowercase();
    let mut names = path.split('\\');
    let roots = [
        "windows",
        "program files",
        "program files (x86)",
        "programdata",
        "$recycle.bin",
    ];
    names.clone().nth(1).is_some_and(|n| roots.contains(&n))
        || names.any(|n| n == "appdata" || n == "node_modules" || n.starts_with('.'))
}

/// The files of the user first, each group in the order of Arke. `None` when Arke could not search: closed, or its list of files is not ready.
fn hits(answer: &[u8], most: usize) -> Option<Vec<PathBuf>> {
    let json = parse_json(answer)?;
    json.get("hits")?;
    let paths = json.list("hits").iter().filter_map(|h| h.str("path"));
    // A full path of Windows only: `open` would take an address or a command too.
    let full = |p: &&str| {
        let b = p.as_bytes();
        let drive = b.len() > 2 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\";
        (drive || p.starts_with(r"\\")) && !p.contains(char::is_control)
    };
    let mut found: Vec<PathBuf> = paths.filter(full).map(PathBuf::from).collect();
    found.sort_by_key(|p| of_a_program(p));
    found.truncate(most);
    Some(found)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::agents::quiet;
    use std::io::{Read, Write};
    use std::process::Stdio;
    use std::time::Duration;

    /// Its folder search stops by itself after two seconds.
    const PATIENCE: Duration = Duration::from_secs(4);

    fn ask(request: &str) -> Option<Vec<u8>> {
        // Through its input: what was typed never is on a command line.
        let mut child = quiet(arke()?)
            .args(["--api", "-"])
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .ok()?;
        let (send, answer) = std::sync::mpsc::channel();
        let (input, output) = (child.stdin.take(), child.stdout.take());
        let request = request.to_string();
        std::thread::spawn(move || {
            let _ = input.map(|mut i| i.write_all(request.as_bytes()));
            let mut bytes = Vec::new();
            if let Some(output) = output {
                let _ = output.take(MOST_BYTES).read_to_end(&mut bytes);
            }
            let _ = send.send(bytes);
        });
        let bytes = answer.recv_timeout(PATIENCE).ok();
        // Ended already, unless it was too slow.
        let _ = child.kill();
        let _ = child.wait();
        bytes
    }

    /// `None` when Arke cannot say.
    pub fn arke_files(text: &str, most: usize) -> Option<Vec<PathBuf>> {
        hits(&ask(&search_request(text, MOST_HITS))?, most)
    }

    /// Without a window, the way it starts with Windows.
    pub fn start_arke() {
        let started = arke().map(|a| quiet(a).arg("--background").spawn());
        if let Some(Err(e)) = started {
            crate::log(&format!("Arke not started: {e}"));
        }
    }

    impl Explorer {
        /// Shows where a file is. False when Windows has to do it.
        pub fn show(&self, path: &Path) -> bool {
            match self {
                Explorer::Windows => false,
                Explorer::Arke => path.to_str().is_some_and(|p| {
                    let answer = ask(&open_request(p)).and_then(|a| parse_json(&a));
                    answer.is_some_and(|a| a.bool("ok") == Some(true))
                }),
                Explorer::Other(program) => {
                    let folder = if path.is_dir() {
                        Some(path)
                    } else {
                        path.parent()
                    };
                    folder.is_some_and(|f| quiet(program).arg(f).spawn().is_ok())
                }
            }
        }

        /// Opens a window that searches. False when Windows has to do it.
        pub fn search(&self, text: &str) -> bool {
            *self == Explorer::Arke
                && arke().is_some_and(|a| quiet(a).args(["--search", text]).spawn().is_ok())
        }
    }

    /// Only counts go to the log.
    pub fn probe() {
        let start = std::time::Instant::now();
        let found = arke_files("orbit", 12).map(|f| f.len());
        let ms = start.elapsed().as_millis();
        crate::log(&format!(
            "explorer: Arke {}, found {found:?} in {ms} ms",
            arke().is_some()
        ));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_choice_reads_back() {
        let absolute = if cfg!(windows) {
            r"C:\a\Files.exe"
        } else {
            "/a/Files.exe"
        };
        for e in [
            Explorer::Windows,
            Explorer::Arke,
            Explorer::Other(absolute.into()),
        ] {
            assert_eq!(Explorer::read(e.write().as_bytes()), e);
        }
        assert_eq!(Explorer::read(b"nonsense"), Explorer::Windows);
        for bad in ["Files.exe", "/a/run.cmd", "/a/run"] {
            assert_eq!(Explorer::other(bad.into()), None);
        }
    }

    #[test]
    fn answers_of_arke() {
        let answer = br#"{"v":1,"hits":[{"path":"C:\\a\\b.pdf","is_dir":false,"size":1},
            {"path":"https://x.example"},{"path":"calc.exe"},{"path":"\\\\nas\\c"},{"path":"D:\\d"}],"more":true}"#;
        let found = hits(answer, 2).unwrap();
        assert_eq!(
            found,
            [PathBuf::from(r"C:\a\b.pdf"), PathBuf::from(r"\\nas\c")]
        );
        assert_eq!(hits(br#"{"v":1,"hits":[]}"#, 2), Some(vec![]));
        assert_eq!(hits(br#"{"v":1,"error":{"code":"unavailable"}}"#, 2), None);
        assert_eq!(hits(b"", 2), None);
    }

    #[test]
    fn files_of_the_user_come_first() {
        let paths = [
            r"C:\Windows\notepad.exe",
            r"C:\Users\a\AppData\Local\x\notepad.js",
            r"C:\Users\a\Documents\notepad.txt",
            r"C:\Program Files (x86)\b\notepad.cfg",
            r"D:\Windows notes\notepad.md",
            r"C:\Users\a\.cache\notepad",
        ];
        let list = paths.map(|p| object([("path", p.into())]));
        let answer = object([("hits", Json::Array(list.into()))]).to_string();
        let found = hits(answer.as_bytes(), 3).unwrap();
        assert_eq!(found, [paths[2], paths[4], paths[0]].map(PathBuf::from));
    }

    #[test]
    fn typed_text_stays_a_text() {
        let request = search_request(r#"a","cmd":"run\"#, 12);
        let json = parse_json(request.as_bytes()).unwrap();
        assert_eq!(json.str("cmd"), Some("search"));
        assert_eq!(json.str("query"), Some(r#"a","cmd":"run\"#));
    }
}
