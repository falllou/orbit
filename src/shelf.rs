//! Files waiting on the island. The shelf keeps paths only: it never copies, moves or deletes a file.
//!
//! The thread that owns the window must have called `OleInitialize` (not only `CoInitializeEx`)
//! before it uses `DropZone`, `drag_out` or `copy_files`, and all three must run on that thread.
//!
//! When the target of a drag moves a file, the path on the shelf points to nothing: the entry goes
//! away at the next `Shelf::prune`. The shelf does not follow the file to its new place.

use std::collections::HashSet;
use std::ffi::OsString;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant, SystemTime};

pub struct Shelf {
    items: Vec<PathBuf>,
    file: PathBuf,
}

impl Shelf {
    /// Reads %APPDATA%\ilot\shelf.txt. An unreadable list is an error, not an empty shelf:
    /// the next save would erase it.
    // shortcut: a path on a dead network share can block for seconds, move to a thread if it shows
    pub fn load() -> io::Result<Shelf> {
        let dir = std::env::var_os("APPDATA").ok_or_else(|| io::Error::other("no APPDATA"))?;
        Shelf::load_from(Path::new(&dir).join("ilot").join("shelf.txt"))
    }

    fn load_from(file: PathBuf) -> io::Result<Shelf> {
        let bytes = match std::fs::read(&file) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Vec::new(),
            other => other?,
        };
        let text = String::from_utf8_lossy(&bytes);
        let mut items = Vec::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            if !line.is_empty() {
                insert(&mut items, from_units(&decode(line)).into());
            }
        }
        items.retain(|p| !is_gone(p));
        Ok(Shelf { items, file })
    }

    pub fn items(&self) -> &[PathBuf] {
        &self.items
    }

    /// Paths already on the shelf are ignored. On error the shelf in memory is still changed.
    pub fn add(&mut self, paths: impl IntoIterator<Item = PathBuf>) -> io::Result<()> {
        let before = self.items.len();
        for p in paths {
            insert(&mut self.items, p);
        }
        self.save_if(self.items.len() != before).map(|_| ())
    }

    /// Takes a path off the shelf; the file itself is not touched.
    pub fn remove(&mut self, path: &Path) -> io::Result<()> {
        let (before, k) = (self.items.len(), key(path));
        self.items.retain(|p| key(p) != k);
        self.save_if(self.items.len() != before).map(|_| ())
    }

    /// Drops the entries whose file is gone; true if there were any. Call it when the island opens
    /// and after `drag_out`: a target may finish its move after `drag_out` has returned.
    pub fn prune(&mut self) -> io::Result<bool> {
        let before = self.items.len();
        self.items.retain(|p| !is_gone(p));
        self.save_if(self.items.len() != before)
    }

    fn save_if(&self, changed: bool) -> io::Result<bool> {
        if changed {
            if let Some(dir) = self.file.parent() {
                std::fs::create_dir_all(dir)?;
            }
            let temp = self.file.with_extension("tmp");
            let mut f = std::fs::File::create(&temp)?;
            for p in &self.items {
                writeln!(f, "{}", encode(&units(p)))?;
            }
            f.sync_all()?;
            drop(f);
            std::fs::rename(&temp, &self.file)?;
        }
        Ok(changed)
    }
}

fn insert(items: &mut Vec<PathBuf>, path: PathBuf) {
    let k = key(&path);
    if !items.iter().any(|p| key(p) == k) {
        items.push(path);
    }
}

/// Same key, same file.
// shortcut: Unicode case rules differ from NTFS for a few letters, and folders set as case
// sensitive are not seen, use CompareStringOrdinal or file ids if two files are ever confused
fn key(path: &Path) -> String {
    let upper = |c: char| {
        let mut u = c.to_uppercase();
        match (u.next(), u.next()) {
            (Some(one), None) => one,
            _ => c,
        }
    };
    encode(&units(path)).chars().map(upper).collect()
}

/// False when the drive itself is absent: its files may come back.
// shortcut: another disk that took the same drive letter counts as present, store volume ids if it matters
fn is_gone(path: &Path) -> bool {
    let missing = matches!(path.symlink_metadata(), Err(e) if e.kind() == io::ErrorKind::NotFound);
    missing
        && path
            .ancestors()
            .last()
            .is_some_and(|root| root.metadata().is_ok())
}

/// One line of the list. Windows names may hold unpaired surrogates, which UTF-8 cannot: these are
/// written `*D800`. `*` cannot appear in a Windows path.
fn encode(units: &[u16]) -> String {
    let mut line = String::new();
    for c in char::decode_utf16(units.iter().copied()) {
        match c {
            Ok(c) if c != '*' && !c.is_control() => line.push(c),
            Ok(c) => line.push_str(&format!("*{:04X}", c as u32)),
            Err(e) => line.push_str(&format!("*{:04X}", e.unpaired_surrogate())),
        }
    }
    line
}

/// An invalid escape is kept as it is written.
fn decode(line: &str) -> Vec<u16> {
    let mut parts = line.split('*');
    let mut units: Vec<u16> = parts.next().unwrap_or("").encode_utf16().collect();
    for part in parts {
        let hex = part
            .get(..4)
            .filter(|h| h.bytes().all(|b| b.is_ascii_hexdigit()));
        match hex.and_then(|h| u16::from_str_radix(h, 16).ok()) {
            Some(unit) => {
                units.push(unit);
                units.extend(part[4..].encode_utf16());
            }
            None => {
                units.push(b'*' as u16);
                units.extend(part.encode_utf16());
            }
        }
    }
    units
}

#[cfg(windows)]
fn units(path: &Path) -> Vec<u16> {
    std::os::windows::ffi::OsStrExt::encode_wide(path.as_os_str()).collect()
}

#[cfg(windows)]
fn from_units(units: &[u16]) -> OsString {
    std::os::windows::ffi::OsStringExt::from_wide(units)
}

// Only for the tests on other platforms.
#[cfg(not(windows))]
fn units(path: &Path) -> Vec<u16> {
    path.to_string_lossy().encode_utf16().collect()
}

#[cfg(not(windows))]
fn from_units(units: &[u16]) -> OsString {
    String::from_utf16_lossy(units).into()
}

fn is_image(name: &Path) -> bool {
    const EXTENSIONS: [&str; 7] = ["png", "jpg", "jpeg", "bmp", "gif", "webp", "jxr"];
    name.extension()
        .is_some_and(|e| EXTENSIONS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

// Values of FILE_ACTION.
const ADDED: u32 = 1;
const REMOVED: u32 = 2;
const RENAMED_OLD: u32 = 4;
const RENAMED_NEW: u32 = 5;

/// Reads the FILE_NOTIFY_INFORMATION records that Windows wrote in `buf`.
pub fn parse_changes(buf: &[u8]) -> Vec<(u32, PathBuf)> {
    let u32_at = |at: usize| Some(u32::from_ne_bytes(buf.get(at..at + 4)?.try_into().ok()?));
    let mut changes = Vec::new();
    let mut at = 0;
    while let (Some(next), Some(action), Some(len)) = (u32_at(at), u32_at(at + 4), u32_at(at + 8)) {
        let Some(name) = buf.get(at + 12..at + 12 + len as usize) else {
            break;
        };
        let name: Vec<u16> = name
            .as_chunks()
            .0
            .iter()
            .map(|b| u16::from_ne_bytes(*b))
            .collect();
        changes.push((action, from_units(&name).into()));
        if next == 0 {
            break;
        }
        at += next as usize;
    }
    changes
}

struct Pending {
    name: PathBuf,
    since: Instant,
    last: Option<(u64, SystemTime)>,
}

/// Tells new pictures in a folder from old ones that are edited or renamed.
#[derive(Default)]
struct Arrivals {
    pending: Vec<Pending>,
    /// Names already used by a finished picture. Windows gives each screenshot a new name, so
    /// the same name again is an edit.
    known: HashSet<PathBuf>,
    renamed_known: bool,
}

impl Arrivals {
    fn change(&mut self, action: u32, name: PathBuf) {
        if !is_image(&name) {
            if action == RENAMED_OLD {
                self.renamed_known = false;
            }
            return;
        }
        match action {
            REMOVED | RENAMED_OLD => {
                let before = self.pending.len();
                self.pending.retain(|p| p.name != name);
                let was_known = self.pending.len() == before;
                if was_known {
                    self.known.insert(name);
                }
                if action == RENAMED_OLD {
                    self.renamed_known = was_known;
                }
            }
            RENAMED_NEW if self.renamed_known => {
                self.known.insert(name);
            }
            ADDED | RENAMED_NEW
                if !self.known.contains(&name) && self.pending.iter().all(|p| p.name != name) =>
            {
                self.pending.push(Pending {
                    name,
                    since: Instant::now(),
                    last: None,
                });
            }
            _ => {}
        }
    }

    /// Returns the pictures that are finished: not empty, unchanged since the previous call, and
    /// `closed` by their writer.
    fn settle(&mut self, dir: &Path, closed: impl Fn(&Path) -> bool) -> Vec<PathBuf> {
        const GIVE_UP: Duration = Duration::from_secs(60);
        let (mut done, known) = (Vec::new(), &mut self.known);
        self.pending.retain_mut(|p| {
            let path = dir.join(&p.name);
            let state = path
                .metadata()
                .and_then(|m| Ok((m.len(), m.modified()?)))
                .ok();
            let quiet = state.is_some_and(|(len, _)| len > 0) && state == p.last;
            p.last = state;
            if quiet && closed(&path) {
                known.insert(p.name.clone());
                done.push(path);
                return false;
            }
            p.since.elapsed() < GIVE_UP
        });
        done
    }
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::fs::{File, OpenOptions};
    use std::os::windows::fs::OpenOptionsExt;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering::Relaxed};
    use std::thread::JoinHandle;
    use windows::Win32::Foundation::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::IO::{CancelIoEx, GetOverlappedResult, OVERLAPPED};
    use windows::Win32::System::Ole::*;
    use windows::Win32::System::SystemServices::MODIFIERKEYS_FLAGS;
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::Shell::Common::ITEMIDLIST;
    use windows::Win32::UI::Shell::*;
    use windows::core::{Error, PCWSTR, Ref, Result, implement};

    pub enum DragEvent {
        /// Files are over the window: time to open the island. Not sent for a drag without files.
        Enter,
        /// Something else came: it is for what is behind.
        Other,
        /// The files left, or the drop could not be read.
        Leave,
        Drop(Vec<PathBuf>),
    }

    /// Accepts dropped files on a window, until it is dropped (before the window is destroyed).
    pub struct DropZone(HWND);

    impl DropZone {
        /// `on_event` runs on the window thread, also while `drag_out` runs its own message loop:
        /// hold no borrow or lock it needs during `drag_out`.
        pub fn register(
            hwnd: HWND,
            on_event: impl Fn(DragEvent) + Send + Sync + 'static,
        ) -> Result<DropZone> {
            let target: IDropTarget = Target {
                on_event: Box::new(on_event),
                files: AtomicBool::new(false),
            }
            .into();
            unsafe { RegisterDragDrop(hwnd, &target)? };
            Ok(DropZone(hwnd))
        }
    }

    impl Drop for DropZone {
        fn drop(&mut self) {
            let _ = unsafe { RevokeDragDrop(self.0) };
        }
    }

    #[implement(IDropTarget, Agile = false)]
    struct Target {
        on_event: Box<dyn Fn(DragEvent) + Send + Sync>,
        files: AtomicBool,
    }

    impl Target_Impl {
        /// Never answers "move": the source could then delete a file the shelf only points to.
        unsafe fn answer(&self, effect: *mut DROPEFFECT) {
            unsafe {
                let allowed = *effect;
                *effect = [DROPEFFECT_COPY, DROPEFFECT_LINK]
                    .into_iter()
                    .find(|e| self.files.load(Relaxed) && allowed & *e == *e)
                    .unwrap_or(DROPEFFECT_NONE);
            }
        }
    }

    impl IDropTarget_Impl for Target_Impl {
        fn DragEnter(
            &self,
            data: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            let files = data
                .as_ref()
                .is_some_and(|d| unsafe { d.QueryGetData(&HDROP_FORMAT) } == S_OK);
            self.files.store(files, Relaxed);
            unsafe { self.answer(effect) };
            (self.on_event)(if files {
                DragEvent::Enter
            } else {
                DragEvent::Other
            });
            Ok(())
        }

        fn DragOver(
            &self,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            unsafe { self.answer(effect) };
            Ok(())
        }

        fn DragLeave(&self) -> Result<()> {
            if self.files.swap(false, Relaxed) {
                (self.on_event)(DragEvent::Leave);
            }
            Ok(())
        }

        fn Drop(
            &self,
            data: Ref<IDataObject>,
            _: MODIFIERKEYS_FLAGS,
            _: &POINTL,
            effect: *mut DROPEFFECT,
        ) -> Result<()> {
            unsafe { self.answer(effect) };
            if !self.files.swap(false, Relaxed) {
                return Ok(());
            }
            let paths = data
                .as_ref()
                .and_then(|d| read_paths(d).ok())
                .unwrap_or_default();
            if paths.is_empty() {
                unsafe { *effect = DROPEFFECT_NONE };
                (self.on_event)(DragEvent::Leave);
            } else {
                (self.on_event)(DragEvent::Drop(paths));
            }
            Ok(())
        }
    }

    const HDROP_FORMAT: FORMATETC = FORMATETC {
        cfFormat: CF_HDROP.0,
        ptd: std::ptr::null_mut(),
        dwAspect: DVASPECT_CONTENT.0,
        lindex: -1,
        tymed: TYMED_HGLOBAL.0 as u32,
    };

    fn read_paths(data: &IDataObject) -> Result<Vec<PathBuf>> {
        let mut paths = Vec::new();
        unsafe {
            let mut medium = data.GetData(&HDROP_FORMAT)?;
            if medium.tymed == HDROP_FORMAT.tymed {
                let drop = HDROP(medium.u.hGlobal.0);
                for i in 0..DragQueryFileW(drop, u32::MAX, None) {
                    let mut name = vec![0; DragQueryFileW(drop, i, None) as usize + 1];
                    let len = DragQueryFileW(drop, i, Some(&mut name)) as usize;
                    let path = PathBuf::from(from_units(&name[..len.min(name.len())]));
                    if path.is_absolute() {
                        paths.push(path);
                    }
                }
            }
            ReleaseStgMedium(&mut medium);
        }
        Ok(paths)
    }

    /// Drags files to another app. Call it while the mouse button is down: it returns at the drop
    /// or on cancel, and the window gets no button-up message.
    ///
    /// The target chooses to copy, move or link, and does it itself. The shelf never deletes the
    /// original, even if the target answers "move" and leaves that to the source. Do not use the
    /// result to know if a file moved (Explorer answers "none" after a move): call `Shelf::prune`.
    pub fn drag_out(hwnd: HWND, paths: &[PathBuf]) -> Result<DROPEFFECT> {
        let effects = DROPEFFECT_COPY | DROPEFFECT_MOVE | DROPEFFECT_LINK;
        // With no drop source, the shell supplies one, with its cursors and its drag image.
        unsafe { SHDoDragDrop(Some(hwnd), &data_object(paths)?, None, effects) }
    }

    /// Puts files on the clipboard. Fails if another app holds the clipboard at that moment.
    pub fn copy_files(paths: &[PathBuf]) -> Result<()> {
        unsafe {
            OleSetClipboard(&data_object(paths)?)?;
            // Keeps the files on the clipboard after ORBIT exits. Without it the copy still works.
            let _ = OleFlushClipboard();
        }
        Ok(())
    }

    struct Pidl(*mut ITEMIDLIST);

    impl Drop for Pidl {
        fn drop(&mut self) {
            unsafe { ILFree(Some(self.0)) };
        }
    }

    /// Fails if one of the files is missing, rather than hand over only a part of them.
    fn data_object(paths: &[PathBuf]) -> Result<IDataObject> {
        let mut ids = Vec::new();
        for p in paths {
            let mut name = units(p);
            name.push(0);
            let mut id = std::ptr::null_mut();
            unsafe { SHParseDisplayName(PCWSTR(name.as_ptr()), None, &mut id, 0, None)? };
            ids.push(Pidl(id));
        }
        let ids_ref: Vec<*const ITEMIDLIST> = ids.iter().map(|id| id.0.cast_const()).collect();
        // An item array, unlike SHCreateDataObject, does not ask for one common parent folder.
        unsafe {
            SHCreateShellItemArrayFromIDLists(&ids_ref)?.BindToHandler(None, &BHID_DataObject)
        }
    }

    /// Watches the Screenshots folder until it is dropped. Off unless the caller starts it.
    pub struct ScreenshotWatch {
        stop: Arc<OwnedHandle>,
        thread: Option<JoinHandle<()>>,
    }

    impl ScreenshotWatch {
        /// `report` gets each new picture once, when it is fully written. It runs on the watch
        /// thread and must not wait for the window thread (post, do not send): dropping the watch
        /// waits for it.
        pub fn start(report: impl Fn(PathBuf) + Send + 'static) -> Result<ScreenshotWatch> {
            let dir = screenshots_dir()?;
            let folder = OpenOptions::new()
                .access_mode(FILE_LIST_DIRECTORY.0)
                .custom_flags((FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED).0)
                .open(&dir)?;
            let stop = Arc::new(event()?);
            let ready = event()?;
            let stopped = stop.clone();
            let thread = std::thread::Builder::new().spawn(move || {
                if let Err(e) = watch(&dir, &folder, &stopped, &ready, report) {
                    crate::log(&format!("screenshot watch stopped: {e}"));
                }
            })?;
            Ok(ScreenshotWatch {
                stop,
                thread: Some(thread),
            })
        }
    }

    impl Drop for ScreenshotWatch {
        fn drop(&mut self) {
            let set = unsafe { SetEvent(HANDLE(self.stop.as_raw_handle())) };
            if let (Ok(()), Some(thread)) = (set, self.thread.take()) {
                let _ = thread.join();
            }
        }
    }

    fn event() -> Result<OwnedHandle> {
        unsafe {
            Ok(OwnedHandle::from_raw_handle(
                CreateEventW(None, true, false, None)?.0,
            ))
        }
    }

    fn screenshots_dir() -> Result<PathBuf> {
        unsafe {
            // Windows only creates this folder with the first screenshot.
            let name = SHGetKnownFolderPath(&FOLDERID_Screenshots, KF_FLAG_CREATE, None)?;
            let dir = from_units(name.as_wide());
            CoTaskMemFree(Some(name.0 as _));
            Ok(dir.into())
        }
    }

    fn watch(
        dir: &Path,
        folder: &File,
        stop: &OwnedHandle,
        ready: &OwnedHandle,
        report: impl Fn(PathBuf),
    ) -> Result<()> {
        // Only used while a picture is being written: with none, the thread sleeps.
        const SETTLE_MS: u32 = 250;
        let folder = HANDLE(folder.as_raw_handle());
        let (stop, ready) = (HANDLE(stop.as_raw_handle()), HANDLE(ready.as_raw_handle()));
        let mut arrivals = Arrivals::default();
        // u32 for the alignment Windows asks for.
        let mut buf = vec![0u32; 4096];
        loop {
            let mut overlapped = OVERLAPPED {
                hEvent: ready,
                ..Default::default()
            };
            let io = &raw mut overlapped;
            let size = size_of_val(buf.as_slice()) as u32;
            let filter = FILE_NOTIFY_CHANGE_FILE_NAME;
            let out = buf.as_mut_ptr().cast();
            unsafe {
                ReadDirectoryChangesW(folder, out, size, false, filter, None, Some(io), None)?
            };
            loop {
                let ms = if arrivals.pending.is_empty() {
                    INFINITE
                } else {
                    SETTLE_MS
                };
                let woken = unsafe { WaitForMultipleObjects(&[stop, ready], false, ms) };
                if woken == WAIT_TIMEOUT {
                    arrivals
                        .settle(dir, is_closed)
                        .into_iter()
                        .for_each(&report);
                } else if woken.0 == WAIT_OBJECT_0.0 + 1 {
                    break;
                } else {
                    let error = Error::from_thread();
                    // Windows writes to `buf` and `overlapped` until the read is really over.
                    let mut n = 0;
                    unsafe {
                        let _ = CancelIoEx(folder, Some(io));
                        let _ = GetOverlappedResult(folder, io, &mut n, true);
                    }
                    return if woken == WAIT_OBJECT_0 {
                        Ok(())
                    } else {
                        Err(error)
                    };
                }
            }
            let mut n = 0;
            unsafe { GetOverlappedResult(folder, io, &mut n, false)? };
            if n == 0 {
                // shortcut: too many changes at once are lost, list the folder here if it happens
                crate::log("screenshot watch: changes lost");
            }
            let bytes: Vec<u8> = buf
                .iter()
                .flat_map(|u| u.to_ne_bytes())
                .take(n as usize)
                .collect();
            for (action, name) in parse_changes(&bytes) {
                arrivals.change(action, name);
            }
        }
    }

    /// Refusing to share writing makes the open fail while a writer still holds the file.
    fn is_closed(path: &Path) -> bool {
        let share = FILE_SHARE_READ | FILE_SHARE_DELETE;
        OpenOptions::new()
            .read(true)
            .share_mode(share.0)
            .open(path)
            .is_ok()
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn a_drag_holds_every_file_whatever_its_folder() {
            unsafe { OleInitialize(None).unwrap() };
            let dir = std::env::temp_dir().join(format!("orbit-drag-{}", std::process::id()));
            let paths: Vec<PathBuf> = ["a/é.txt", "b/two.txt", "b/three.txt"]
                .map(|p| dir.join(p.replace('/', "\\")))
                .into();
            for p in &paths {
                std::fs::create_dir_all(p.parent().unwrap()).unwrap();
                std::fs::write(p, "").unwrap();
            }
            let data = data_object(&paths).unwrap();
            assert_eq!(read_paths(&data).unwrap(), paths);
            std::fs::remove_dir_all(dir).unwrap();
            assert!(data_object(&paths).is_err());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("orbit-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn wide(s: &str) -> Vec<u16> {
        s.encode_utf16().collect()
    }

    #[test]
    fn list_ignores_case_and_survives_a_restart() {
        let dir = temp("list");
        let file = dir.join("sub").join("shelf.txt");
        let (a, b) = (dir.join("Été.png"), dir.join("b.txt"));
        std::fs::write(&a, "a").unwrap();
        std::fs::write(&b, "b").unwrap();

        let mut shelf = Shelf::load_from(file.clone()).unwrap();
        assert!(shelf.items().is_empty());
        shelf
            .add([a.clone(), b.clone(), dir.join("éTÉ.PNG")])
            .unwrap();
        assert_eq!(shelf.items(), [a.clone(), b.clone()]);
        assert_eq!(
            Shelf::load_from(file.clone()).unwrap().items(),
            [a.clone(), b.clone()]
        );

        shelf.remove(&dir.join("B.TXT")).unwrap();
        assert_eq!(
            Shelf::load_from(file.clone()).unwrap().items(),
            std::slice::from_ref(&a)
        );
        assert!(b.exists());

        assert!(!shelf.prune().unwrap());
        std::fs::remove_file(&a).unwrap();
        assert!(shelf.prune().unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), b"");
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn load_drops_missing_files_but_not_absent_drives() {
        let dir = temp("load");
        let file = dir.join("shelf.txt");
        // On Linux "X:\a" has no root that exists, like a path on an absent drive.
        let text = format!(
            "\u{feff}X:\\a\r\n\r\n{}\r\nx:\\A\r\n",
            dir.join("gone").display()
        );
        std::fs::write(&file, text).unwrap();
        assert_eq!(
            Shelf::load_from(file).unwrap().items(),
            [PathBuf::from("X:\\a")]
        );
        // A list that cannot be read is not an empty one.
        assert!(Shelf::load_from(dir.clone()).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn lines_round_trip_any_name() {
        let mut lone = wide("C:\\a");
        lone.extend([0xD800, 0x41, 0xDC00]);
        assert_eq!(encode(&lone), "C:\\a*D800A*DC00");
        for units in [lone, wide("\\\\?\\C:\\é 😀.png"), wide("a*b\n*"), vec![]] {
            let line = encode(&units);
            assert_eq!(line.lines().count(), usize::from(!units.is_empty()));
            assert_eq!(decode(&line), units);
        }
        for bad in ["*", "a*12", "*+123", "*12é", "*zzzz"] {
            assert_eq!(decode(bad), wide(bad));
        }
    }

    #[test]
    fn only_pictures_pass() {
        for yes in ["a.png", "Screenshot (1).PNG", "b.JpEg", "c.jxr"] {
            assert!(is_image(Path::new(yes)), "{yes}");
        }
        for no in ["png", ".png", "a.png.tmp", "a.txt", "desktop.ini", ""] {
            assert!(!is_image(Path::new(no)), "{no}");
        }
    }

    #[test]
    fn changes_are_read_within_bounds() {
        let record = |next: u32, action: u32, name: &str| {
            let name: Vec<u8> = wide(name).iter().flat_map(|u| u.to_ne_bytes()).collect();
            let head = [next, action, name.len() as u32];
            let mut r: Vec<u8> = head.iter().flat_map(|u| u.to_ne_bytes()).collect();
            r.extend(name);
            r
        };
        let mut buf = record(20, ADDED, "a.gi");
        buf.extend(record(0, REMOVED, "b"));
        let all = [
            (ADDED, PathBuf::from("a.gi")),
            (REMOVED, PathBuf::from("b")),
        ];
        assert_eq!(parse_changes(&buf), all);
        assert_eq!(parse_changes(&buf[..buf.len() - 1]), all[..1]);
        assert!(parse_changes(&[]).is_empty());
    }

    #[test]
    fn a_picture_is_reported_once_when_finished() {
        let dir = temp("arrivals");
        let shot = dir.join("a.png");
        let mut arrivals = Arrivals::default();
        std::fs::write(&shot, "").unwrap();
        arrivals.change(ADDED, "a.png".into());
        arrivals.change(ADDED, "a.png".into());
        for _ in 0..3 {
            assert!(arrivals.settle(&dir, |_| true).is_empty(), "empty file");
        }
        std::fs::write(&shot, "x").unwrap();
        assert!(arrivals.settle(&dir, |_| true).is_empty(), "just changed");
        assert!(arrivals.settle(&dir, |_| false).is_empty(), "still open");
        assert_eq!(arrivals.settle(&dir, |_| true), [shot]);
        arrivals.change(ADDED, "a.png".into());
        assert!(arrivals.pending.is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn renames_and_edits_are_not_new_pictures() {
        let mut arrivals = Arrivals::default();
        let mut rename = |from: &str, to: &str| {
            arrivals.change(RENAMED_OLD, from.into());
            arrivals.change(RENAMED_NEW, to.into());
            let names: Vec<_> = arrivals.pending.iter().map(|p| p.name.clone()).collect();
            names
        };
        assert!(rename("old.png", "better.png").is_empty());
        // An editor that saves through a temporary file.
        assert!(rename("photo.png", "photo.bak").is_empty());
        assert!(rename("save.tmp", "photo.png").is_empty());
        // A capture tool that writes to a temporary file, then a rename before it is reported.
        assert_eq!(rename("new.tmp", "new.png"), [PathBuf::from("new.png")]);
        assert_eq!(rename("new.png", "newer.png"), [PathBuf::from("newer.png")]);
    }

    #[test]
    fn list_keeps_order_folders_and_same_names() {
        let dir = temp("order");
        let file = dir.join("shelf.txt");
        let (one, two) = (dir.join("z"), dir.join("a"));
        std::fs::create_dir_all(&one).unwrap();
        std::fs::create_dir_all(&two).unwrap();
        let (x, y) = (one.join(" same.txt"), two.join(" same.txt"));
        std::fs::write(&x, "").unwrap();
        std::fs::write(&y, "").unwrap();
        let mut shelf = Shelf::load_from(file.clone()).unwrap();
        shelf.add([x.clone()]).unwrap();
        shelf.add([y.clone(), one.clone()]).unwrap();
        shelf.remove(&dir.join("unknown")).unwrap();
        let all = [x, y, one];
        assert_eq!(shelf.items(), all);
        assert_eq!(Shelf::load_from(file).unwrap().items(), all);
        // Nothing is left beside the list by the atomic replace.
        let mut left: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        left.sort();
        assert_eq!(left, ["a", "shelf.txt", "z"]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_damaged_line_does_not_lose_the_others() {
        let dir = temp("damaged");
        let file = dir.join("shelf.txt");
        let mut bytes = b"X:\\a\n".to_vec();
        bytes.extend(dir.join("b").to_string_lossy().bytes());
        bytes.extend(b"\xff\xfe\nX:\\c");
        std::fs::write(&file, &bytes).unwrap();
        let shelf = Shelf::load_from(file.clone()).unwrap();
        assert_eq!(shelf.items(), [Path::new("X:\\a"), Path::new("X:\\c")]);
        // Reading alone never rewrites the list.
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn a_failed_save_can_be_retried() {
        let dir = temp("retry");
        let (parent, a) = (dir.join("sub"), dir.join("a"));
        let file = parent.join("shelf.txt");
        std::fs::write(&a, "").unwrap();
        std::fs::write(&parent, "a file where the folder should be").unwrap();
        let mut shelf = Shelf {
            items: Vec::new(),
            file: file.clone(),
        };
        assert!(shelf.add([a.clone()]).is_err());
        assert_eq!(shelf.items(), std::slice::from_ref(&a));
        std::fs::remove_file(&parent).unwrap();
        shelf.add([dir.clone()]).unwrap();
        assert_eq!(Shelf::load_from(file).unwrap().items(), [a, dir.clone()]);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn hostile_change_records_end_without_panic() {
        for next in [0u32, 1, 4, 12, 13, u32::MAX] {
            for len in [0u32, 1, 3, 8, 9, u32::MAX] {
                let mut buf: Vec<u8> = [next, ADDED, len]
                    .iter()
                    .flat_map(|u| u.to_ne_bytes())
                    .collect();
                buf.extend([0xff; 21]);
                for end in 0..=buf.len() {
                    parse_changes(&buf[..end]);
                }
            }
        }
    }

    #[test]
    fn a_picture_still_growing_deleted_or_stuck_is_not_reported() {
        let dir = temp("growing");
        let shot = dir.join("a.png");
        let mut arrivals = Arrivals::default();
        arrivals.change(ADDED, "a.png".into());
        assert!(arrivals.settle(&dir, |_| true).is_empty(), "not there");
        for n in 1..4 {
            std::fs::write(&shot, vec![0; n]).unwrap();
            assert!(arrivals.settle(&dir, |_| true).is_empty(), "growing");
        }
        std::fs::remove_file(&shot).unwrap();
        arrivals.change(REMOVED, "a.png".into());
        assert!(arrivals.settle(&dir, |_| true).is_empty(), "deleted");
        assert!(arrivals.pending.is_empty(), "nothing left to wait for");

        // A writer that never closes the file must not keep the thread awake for ever.
        std::fs::write(&shot, "x").unwrap();
        arrivals.change(ADDED, "a.png".into());
        assert_eq!(arrivals.pending.len(), 1);
        if let Some(old) = Instant::now().checked_sub(Duration::from_secs(61)) {
            arrivals.pending[0].since = old;
            arrivals.settle(&dir, |_| false);
            arrivals.settle(&dir, |_| false);
            assert!(arrivals.pending.is_empty(), "stuck");
        }
        std::fs::remove_dir_all(dir).unwrap();
    }
}
