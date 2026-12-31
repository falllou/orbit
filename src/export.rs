//! Follows a video that another app writes in a folder: its size, its speed, and when it is done.
//! Only the size of the files is looked at, never what they contain.

use std::collections::VecDeque;
use std::path::Path;

/// The speed is measured over this many seconds.
const SPEED_OVER: f64 = 10.0;
/// Looks, one second apart, at a file that is closed and keeps its size, before it is done.
const CALM_LOOKS: u32 = 3;
/// A closed file that stays empty was given up.
const EMPTY_LOOKS: u32 = 30;

// shortcut: an export written under another extension then renamed is missed, add it if seen
const VIDEOS: [&str; 12] = [
    "mp4", "mov", "mkv", "avi", "webm", "mxf", "m4v", "wmv", "ts", "mts", "mpg", "flv",
];

fn is_video(name: &Path) -> bool {
    let extension = name.extension().and_then(|e| e.to_str());
    extension.is_some_and(|e| VIDEOS.contains(&e.to_lowercase().as_str()))
}

#[derive(Clone, Debug, PartialEq)]
pub struct Progress {
    /// Without its folder.
    pub name: String,
    pub size: u64,
    /// Bytes per second, lately, or over the whole export once it is done.
    pub speed: f64,
    /// In seconds, up to the last byte written.
    pub duration: f64,
}

#[derive(Debug, PartialEq)]
enum Step {
    Running,
    Done,
    /// Deleted, or left empty.
    Gone,
}

/// One file being written. Times are in seconds, from any start.
struct Export {
    begun: f64,
    first_size: u64,
    /// When the size last changed.
    grown: f64,
    now: f64,
    calm: u32,
    /// Time and size of the last looks.
    sizes: VecDeque<(f64, u64)>,
}

impl Export {
    fn new(now: f64, size: u64) -> Export {
        Export {
            begun: now,
            first_size: size,
            grown: now,
            now,
            calm: 0,
            sizes: [(now, size)].into(),
        }
    }

    fn size(&self) -> u64 {
        self.sizes.back().map_or(0, |s| s.1)
    }

    /// `size` is `None` when the file is no longer there.
    fn look(&mut self, now: f64, size: Option<u64>, closed: bool) -> Step {
        let Some(size) = size else {
            return Step::Gone;
        };
        self.now = now;
        let same = size == self.size();
        if !same {
            self.grown = now;
        }
        // An app may write the end of a file long after the rest, or open it again.
        self.calm = if same && closed { self.calm + 1 } else { 0 };
        self.sizes.push_back((now, size));
        while self.sizes.len() > 2 && now - self.sizes[1].0 >= SPEED_OVER {
            self.sizes.pop_front();
        }
        match self.calm {
            EMPTY_LOOKS.. if size == 0 => Step::Gone,
            CALM_LOOKS.. if size > 0 => Step::Done,
            _ => Step::Running,
        }
    }

    fn progress(&self, name: &Path) -> Progress {
        let done = self.calm >= CALM_LOOKS;
        // Of the whole export once it is done.
        let (then, before, now) = match done {
            true => (self.begun, self.first_size, self.grown),
            false => (self.sizes[0].0, self.sizes[0].1, self.now),
        };
        // An app may also shorten the file.
        let written = self.size().saturating_sub(before) as f64;
        let time = now - then;
        Progress {
            name: name.to_string_lossy().into_owned(),
            size: self.size(),
            speed: if time > 0.0 { written / time } else { 0.0 },
            duration: self.grown - self.begun,
        }
    }
}

/// For people, in the units of the Windows Explorer.
pub fn size_text(bytes: u64, french: bool) -> String {
    let units = if french {
        ["Ko", "Mo", "Go", "To"]
    } else {
        ["KB", "MB", "GB", "TB"]
    };
    let mut value = bytes as f64 / 1024.0;
    let mut unit = 0;
    while value >= 999.5 && unit < 3 {
        value /= 1024.0;
        unit += 1;
    }
    let digits = if unit > 0 && value < 9.95 { 1 } else { 0 };
    let text = format!("{value:.digits$} {}", units[unit]);
    if french { text.replace('.', ",") } else { text }
}

pub struct Texts {
    pub title: &'static str,
    pub stop: &'static str,
    pub done: &'static str,
}

pub fn texts(french: bool) -> &'static Texts {
    if french {
        &Texts {
            title: "Suivi des exports vidéo",
            stop: "Ne plus suivre ce dossier",
            done: "Export terminé",
        }
    } else {
        &Texts {
            title: "Video export tracking",
            stop: "Stop following this folder",
            done: "Export finished",
        }
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::shelf::parse_changes;
    use crate::store;
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::path::PathBuf;
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::IO::*;
    use windows::Win32::System::Threading::*;
    use windows::core::{Error, Result};

    const LOOK: Duration = Duration::from_secs(1);
    /// More files at once is a copy of a folder, not exports.
    const MAX_EXPORTS: usize = 8;

    /// The folder to follow, `None` until the user chooses one.
    pub fn folder() -> Option<PathBuf> {
        let text = std::fs::read_to_string(store::path("export.txt")?).ok()?;
        (!text.is_empty()).then(|| text.into())
    }

    pub fn set_folder(folder: Option<&Path>) -> std::io::Result<()> {
        let path = store::path("export.txt").ok_or(std::io::ErrorKind::NotFound)?;
        let text = folder.map_or(Some(""), Path::to_str);
        // Only a name that is not valid Unicode has no text.
        let text = text.ok_or(std::io::ErrorKind::InvalidInput)?;
        store::replace_file(&path, text.as_bytes())
    }

    /// Follows a folder until it is dropped. Sleeps while no video is being written there.
    pub struct Exports {
        running: Arc<Mutex<Vec<Progress>>>,
        stop: Arc<OwnedHandle>,
        thread: Option<JoinHandle<()>>,
    }

    impl Exports {
        /// `notify` runs each second during an export, and with the export once it is done. It is
        /// called on another thread and must not wait for the window thread: dropping this waits
        /// for it.
        pub fn start(
            folder: PathBuf,
            notify: impl Fn(Option<Progress>) + Send + 'static,
        ) -> Result<Exports> {
            let handle = OpenOptions::new()
                .access_mode(FILE_LIST_DIRECTORY.0)
                .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED).0)
                .open(&folder)?;
            let stop = Arc::new(event()?);
            let running = Arc::new(Mutex::new(Vec::new()));
            let (shared, stopped) = (running.clone(), stop.clone());
            let thread = std::thread::Builder::new().spawn(move || {
                if let Err(e) = watch(&folder, &handle, &stopped, &shared, notify) {
                    crate::log(&format!("export watch stopped: {e}"));
                }
                shared.lock().unwrap().clear();
            })?;
            Ok(Exports {
                running,
                stop,
                thread: Some(thread),
            })
        }

        /// The exports in progress, oldest first.
        pub fn running(&self) -> Vec<Progress> {
            self.running.lock().unwrap().clone()
        }
    }

    impl Drop for Exports {
        fn drop(&mut self) {
            let set = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) };
            if let (Ok(()), Some(thread)) = (set, self.thread.take()) {
                let _ = thread.join();
            }
        }
    }

    fn event() -> Result<OwnedHandle> {
        unsafe {
            let event = CreateEventW(None, true, false, None)?;
            Ok(OwnedHandle::from_raw_handle(event.0))
        }
    }

    fn watch(
        folder: &Path,
        handle: &File,
        stop: &OwnedHandle,
        shared: &Mutex<Vec<Progress>>,
        notify: impl Fn(Option<Progress>),
    ) -> Result<()> {
        let begun = Instant::now();
        let directory = HANDLE(handle.as_raw_handle());
        let event = event()?;
        let (stop, ready) = (HANDLE(stop.as_raw_handle()), HANDLE(event.as_raw_handle()));
        let mut exports: Vec<(PathBuf, Export)> = Vec::new();
        let mut renamed = None;
        let mut next = Instant::now();
        // u32 for the alignment Windows asks for.
        let mut buf = vec![0u32; 4096];
        loop {
            let mut overlapped = OVERLAPPED {
                hEvent: ready,
                ..Default::default()
            };
            let io = &raw mut overlapped;
            let size = size_of_val(buf.as_slice()) as u32;
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME
                | FILE_NOTIFY_CHANGE_SIZE
                | FILE_NOTIFY_CHANGE_LAST_WRITE;
            let out = buf.as_mut_ptr().cast();
            unsafe {
                ReadDirectoryChangesW(directory, out, size, false, filter, None, Some(io), None)?
            };
            loop {
                let left = next.saturating_duration_since(Instant::now());
                let ms = match exports.is_empty() {
                    true => INFINITE,
                    false => left.as_millis() as u32 + 1,
                };
                let woken = unsafe { WaitForMultipleObjects(&[stop, ready], false, ms) };
                if woken == WAIT_OBJECT_0 || woken == WAIT_FAILED {
                    let error = Error::from_thread();
                    // Windows writes to `buf` and `overlapped` until the read is really over.
                    unsafe {
                        let _ = CancelIoEx(directory, Some(io));
                        let _ = GetOverlappedResult(directory, io, &mut 0, true);
                    }
                    return if woken == WAIT_OBJECT_0 {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
                // Checked after each change too: a busy folder could otherwise delay the looks.
                if !exports.is_empty() && Instant::now() >= next {
                    next = Instant::now() + LOOK;
                    let done = look(folder, &mut exports, begun.elapsed().as_secs_f64());
                    let all = exports.iter().map(|(name, e)| e.progress(name));
                    *shared.lock().unwrap() = all.collect();
                    notify(None);
                    done.into_iter().for_each(|d| notify(Some(d)));
                }
                if woken != WAIT_TIMEOUT {
                    break;
                }
            }
            let mut n = 0;
            // Zero when too much changed at once: the next write to the file tells again.
            unsafe { GetOverlappedResult(directory, io, &mut n, false)? };
            let bytes: Vec<u8> = buf
                .iter()
                .flat_map(|u| u.to_ne_bytes())
                .take(n as usize)
                .collect();
            for (action, name) in parse_changes(&bytes) {
                match FILE_ACTION(action) {
                    FILE_ACTION_RENAMED_OLD_NAME => {
                        let old = exports.iter().position(|(n, _)| *n == name);
                        renamed = old.map(|i| exports.remove(i).1);
                    }
                    FILE_ACTION_RENAMED_NEW_NAME if renamed.is_some() => {
                        exports.extend(renamed.take().map(|export| (name, export)));
                    }
                    FILE_ACTION_REMOVED => {}
                    _ => {
                        let known = exports.iter().any(|(n, _)| *n == name);
                        if known || exports.len() >= MAX_EXPORTS || !is_video(&name) {
                            continue;
                        }
                        let path = folder.join(&name);
                        // A file nobody writes was only moved here, or renamed.
                        if let Ok(data) = std::fs::metadata(&path)
                            && is_being_written(&path)
                        {
                            let now = begun.elapsed().as_secs_f64();
                            exports.push((name, Export::new(now, data.len())));
                            next = next.max(Instant::now());
                        }
                    }
                }
            }
        }
    }

    /// Looks at each file, and gives those that are done.
    fn look(folder: &Path, exports: &mut Vec<(PathBuf, Export)>, now: f64) -> Vec<Progress> {
        let mut done = Vec::new();
        exports.retain_mut(|(name, export)| {
            let path = folder.join(&*name);
            // Opens the file for its true size: the one in the folder is late while it grows.
            let size = std::fs::metadata(&path).ok().map(|m| m.len());
            match export.look(now, size, !is_being_written(&path)) {
                Step::Running => return true,
                Step::Done => done.push(export.progress(name)),
                Step::Gone => {}
            }
            false
        });
        done
    }

    /// Refusing to share writing makes the open fail while a writer still holds the file.
    fn is_being_written(path: &Path) -> bool {
        let share = FILE_SHARE_READ | FILE_SHARE_DELETE;
        let opened = OpenOptions::new().read(true).share_mode(share.0).open(path);
        // Any other error, such as a refused access, says nothing about a writer.
        opened.is_err_and(|e| e.raw_os_error() == Some(ERROR_SHARING_VIOLATION.0 as i32))
    }

    /// `--probe-export`: writes a video file of zeros in a new temporary folder, follows it, and
    /// logs what was seen. Deletes both.
    pub fn probe() -> Result<()> {
        let folder = std::env::temp_dir().join(format!("orbit-export-{}", std::process::id()));
        std::fs::create_dir(&folder)?;
        let result = probe_in(&folder);
        std::fs::remove_dir_all(&folder)?;
        result
    }

    fn probe_in(folder: &Path) -> Result<()> {
        use std::io::Write;
        let exports = Exports::start(folder.into(), |done| {
            if let Some(d) = done {
                let (size, speed, time) = (d.size, d.speed, d.duration);
                crate::log(&format!(
                    "probe export: done, {size} bytes, {speed:.0}/s, {time:.1} s"
                ));
            }
        })?;
        let mut file = File::create(folder.join("probe.mp4"))?;
        for _ in 0..5 {
            file.write_all(&vec![0; 2_000_000])?;
            std::thread::sleep(LOOK);
            crate::log(&format!("probe export: {:?}", exports.running()));
        }
        drop(file);
        std::thread::sleep(LOOK * 6);
        crate::log(&format!("probe export: {} left", exports.running().len()));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_export_from_start_to_end() {
        let mut e = Export::new(100.0, 0);
        for i in 1..=20 {
            let step = e.look(100.0 + i as f64, Some(i * 1000), false);
            assert_eq!(step, Step::Running);
        }
        let name = Path::new("a.mp4");
        let p = e.progress(name);
        assert_eq!((p.size, p.speed, p.duration), (20_000, 1000.0, 20.0));
        // The app thinks for a long time with the file open, then writes the end.
        for i in 21..100 {
            let step = e.look(100.0 + i as f64, Some(20_000), false);
            assert_eq!(step, Step::Running);
        }
        assert_eq!(e.progress(name).speed, 0.0);
        assert_eq!(e.look(200.0, Some(20_500), true), Step::Running);
        assert_eq!(e.look(201.0, Some(20_500), true), Step::Running);
        // Opened again.
        assert_eq!(e.look(202.0, Some(20_500), false), Step::Running);
        assert_eq!(e.look(203.0, Some(20_500), true), Step::Running);
        assert_eq!(e.look(204.0, Some(20_500), true), Step::Running);
        assert_eq!(e.look(205.0, Some(20_500), true), Step::Done);
        // The wait before being sure is not part of the export.
        let p = e.progress(name);
        assert_eq!((p.duration, p.speed), (100.0, 205.0));
    }

    #[test]
    fn an_export_that_is_given_up() {
        let mut e = Export::new(0.0, 5);
        assert_eq!(e.look(1.0, None, false), Step::Gone);
        let mut empty = Export::new(0.0, 0);
        let steps: Vec<_> = (0..30)
            .map(|i| empty.look(i as f64, Some(0), true))
            .collect();
        assert!(steps[..29].iter().all(|s| *s == Step::Running));
        assert_eq!(steps[29], Step::Gone);
        // A shorter file has no negative speed.
        let mut cut = Export::new(0.0, 500);
        cut.look(1.0, Some(100), false);
        assert_eq!(cut.progress(Path::new("a")).speed, 0.0);
    }

    #[test]
    fn names_and_sizes() {
        assert!(is_video(Path::new("Été.MP4")));
        assert!(!is_video(Path::new("mp4")) && !is_video(Path::new("a.mp4.tmp")));
        assert_eq!(size_text(0, true), "0 Ko");
        assert_eq!(size_text(1_572_864, true), "1,5 Mo");
        assert_eq!(size_text(1_048_000, false), "1.0 MB");
        assert_eq!(size_text(52 << 30, false), "52 GB");
    }
}
