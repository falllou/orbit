//! Clipboard history, pins and snippets, on its own thread. Saved encrypted for the Windows account.

use crate::store::replace_file;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Limits of what is not pinned. Pins and snippets are never evicted.
const MAX_ENTRIES: usize = 200;
const MAX_BYTES: usize = 32 << 20;
/// One bigger copy is not kept: it would push out most of the history.
const MAX_ITEM: usize = 16 << 20;
/// Name, then format version. An unknown version is an unreadable file.
const MAGIC: &[u8] = b"ILOTCLIP\x01";
const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Kind {
    Text,
    Link,
    Image,
    Files,
}

/// Deliberately not `Debug`: what the user copies must never reach a log.
#[derive(Clone, PartialEq)]
pub enum Content {
    Text(String),
    Link(String),
    /// An encoded PNG.
    Image(Arc<Vec<u8>>),
    /// Full paths.
    Files(Vec<String>),
}

impl Content {
    pub fn from_text(text: String) -> Content {
        if is_link(&text) {
            Content::Link(text)
        } else {
            Content::Text(text)
        }
    }

    pub fn kind(&self) -> Kind {
        match self {
            Content::Text(_) => Kind::Text,
            Content::Link(_) => Kind::Link,
            Content::Image(_) => Kind::Image,
            Content::Files(_) => Kind::Files,
        }
    }

    fn size(&self) -> usize {
        match self {
            Content::Text(s) | Content::Link(s) => s.len(),
            Content::Image(png) => png.len(),
            Content::Files(paths) => paths.iter().map(String::len).sum(),
        }
    }
}

fn is_link(text: &str) -> bool {
    let t = text.trim();
    let after = |scheme: &str| {
        t.get(..scheme.len())
            .is_some_and(|s| s.eq_ignore_ascii_case(scheme))
            && t.len() > scheme.len()
    };
    !t.contains(char::is_whitespace) && ["http://", "https://", "mailto:"].into_iter().any(after)
}

#[derive(Clone)]
pub struct Entry {
    /// Valid until the app closes: not saved.
    pub id: u64,
    pub pinned: bool,
    pub content: Content,
    /// When it was last copied, in UTC seconds. 0 for one of an earlier run.
    // shortcut: not saved, add it to the file with its next version
    pub time: i64,
}

#[derive(Clone, PartialEq)]
pub struct Snippet {
    pub name: String,
    pub text: String,
}

pub enum Action {
    /// Puts an entry back on the clipboard, and at the top of the history.
    Restore(u64),
    Pin(u64, bool),
    /// Puts a new text on the clipboard, and in the history like any copy.
    Copy(String),
    /// Puts a login code on the clipboard only: not in the history, nor in that of Windows.
    CopySecret(String),
    Delete(u64),
    /// Deletes every entry that is not pinned. Snippets stay.
    Clear,
    /// Replaces the snippet that already has this name, if any.
    SaveSnippet(Snippet),
    CopySnippet(String),
    DeleteSnippet(String),
}

#[derive(Clone, Default)]
pub struct History {
    /// Newest first.
    pub entries: Vec<Entry>,
    pub snippets: Vec<Snippet>,
    next_id: u64,
}

impl History {
    /// Newest first. Takes a `Kind`, or an `Option<Kind>` where `None` means all.
    pub fn of_kind(&self, kind: impl Into<Option<Kind>>) -> impl Iterator<Item = &Entry> {
        let kind = kind.into();
        self.entries
            .iter()
            .filter(move |e| kind.is_none_or(|k| e.content.kind() == k))
    }

    fn add(&mut self, at: usize, pinned: bool, content: Content) {
        self.entries.insert(
            at,
            Entry {
                id: self.next_id,
                pinned,
                content,
                time: 0,
            },
        );
        self.next_id += 1;
    }

    /// Returns false when nothing changed.
    fn push(&mut self, content: Content) -> bool {
        if content.size() > MAX_ITEM {
            return false;
        }
        match self.entries.iter().position(|e| e.content == content) {
            Some(0) => return false,
            Some(i) => self.entries[..=i].rotate_right(1),
            None => self.add(0, false, content),
        }
        self.entries[0].time = crate::when::now();
        let (mut count, mut bytes) = (0, 0);
        self.entries.retain(|e| {
            if e.pinned {
                return true;
            }
            count += 1;
            bytes += e.content.size();
            count <= MAX_ENTRIES && bytes <= MAX_BYTES
        });
        true
    }

    /// Returns what must now go on the clipboard, if anything.
    fn apply(&mut self, action: Action) -> Option<Content> {
        match action {
            Action::Restore(id) => {
                let i = self.entries.iter().position(|e| e.id == id)?;
                self.entries[..=i].rotate_right(1);
                return Some(self.entries[0].content.clone());
            }
            Action::Pin(id, pinned) => {
                self.entries.iter_mut().find(|e| e.id == id)?.pinned = pinned;
            }
            Action::Delete(id) => self.entries.retain(|e| e.id != id),
            Action::Clear => self.entries.retain(|e| e.pinned),
            Action::SaveSnippet(new) => {
                match self.snippets.iter_mut().find(|s| s.name == new.name) {
                    Some(old) => *old = new,
                    None => self.snippets.push(new),
                }
            }
            Action::CopySnippet(name) => {
                let s = self.snippets.iter().find(|s| s.name == name)?;
                return Some(Content::Text(s.text.clone()));
            }
            Action::Copy(text) => {
                // Windows reports it as our own copy, which is not read back.
                let content = Content::from_text(text);
                self.push(content.clone());
                return Some(content);
            }
            Action::CopySecret(_) => {}
            Action::DeleteSnippet(name) => self.snippets.retain(|s| s.name != name),
        }
        None
    }

    fn encode(&self) -> Vec<u8> {
        fn number(out: &mut Vec<u8>, n: usize) {
            out.extend((n as u64).to_le_bytes());
        }
        fn block(out: &mut Vec<u8>, bytes: &[u8]) {
            number(out, bytes.len());
            out.extend(bytes);
        }
        let mut out = MAGIC.to_vec();
        number(&mut out, self.entries.len());
        for e in &self.entries {
            out.push(e.pinned as u8);
            match &e.content {
                Content::Text(s) | Content::Link(s) => {
                    out.push(0);
                    block(&mut out, s.as_bytes());
                }
                Content::Image(png) => {
                    out.push(1);
                    block(&mut out, png);
                }
                Content::Files(paths) => {
                    out.push(2);
                    number(&mut out, paths.len());
                    paths.iter().for_each(|p| block(&mut out, p.as_bytes()));
                }
            }
        }
        number(&mut out, self.snippets.len());
        for s in &self.snippets {
            block(&mut out, s.name.as_bytes());
            block(&mut out, s.text.as_bytes());
        }
        out
    }

    fn decode(bytes: &[u8]) -> Option<History> {
        let mut r = Reader(bytes.strip_prefix(MAGIC)?);
        let mut h = History::default();
        // A false count is harmless: nothing is reserved, and reading stops at the end of the data.
        for i in 0..r.number()? {
            let pinned = r.byte()? != 0;
            let content = match r.byte()? {
                0 => Content::from_text(r.string()?),
                1 => Content::Image(Arc::new(r.block()?.to_vec())),
                2 => Content::Files(
                    (0..r.number()?)
                        .map(|_| r.string())
                        .collect::<Option<_>>()?,
                ),
                _ => return None,
            };
            h.add(i, pinned, content);
        }
        for _ in 0..r.number()? {
            h.snippets.push(Snippet {
                name: r.string()?,
                text: r.string()?,
            });
        }
        r.0.is_empty().then_some(h)
    }
}

/// What is left to read.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    fn byte(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    fn number(&mut self) -> Option<usize> {
        u64::from_le_bytes(self.take(8)?.try_into().ok()?)
            .try_into()
            .ok()
    }

    fn block(&mut self) -> Option<&'a [u8]> {
        let n = self.number()?;
        self.take(n)
    }

    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.block()?.to_vec()).ok()
    }
}

/// Reads the saved history. An unreadable file is moved aside, and its new path returned.
/// An error means that the file is still in place: it must not be written over.
fn load(
    path: &Path,
    decrypt: impl Fn(&[u8]) -> Option<Vec<u8>>,
) -> std::io::Result<(History, Option<PathBuf>)> {
    let bytes = std::fs::read(path);
    if bytes
        .as_ref()
        .is_err_and(|e| e.kind() == std::io::ErrorKind::NotFound)
    {
        return Ok((History::default(), None));
    }
    if let Some(h) = bytes
        .ok()
        .and_then(|b| decrypt(&b))
        .and_then(|b| History::decode(&b))
    {
        return Ok((h, None));
    }
    let mut aside = path.with_extension("bad");
    let mut n = 1;
    while aside.try_exists()? {
        n += 1;
        aside = path.with_extension(format!("bad{n}"));
    }
    std::fs::rename(path, &aside)?;
    Ok((History::default(), Some(aside)))
}

/// `can_include` is the value of CanIncludeInClipboardHistory, when that format is present.
fn is_private(marked: bool, can_include: Option<Option<Vec<u8>>>) -> bool {
    // A value that cannot be read counts as a refusal.
    marked || can_include.is_some_and(|v| v.is_none_or(|v| v.iter().take(4).all(|b| *b == 0)))
}

fn text_from_utf16(bytes: &[u8]) -> String {
    let units = bytes.as_chunks().0.iter().map(|b| u16::from_le_bytes(*b));
    char::decode_utf16(units.take_while(|u| *u != 0))
        .map(|c| c.unwrap_or('\u{fffd}'))
        .collect()
}

fn utf16z(text: &str) -> Vec<u8> {
    text.encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect()
}

/// CF_HDROP data: a DROPFILES header (offset of the list, point, fNC, fWide), then the paths.
fn drop_files(paths: &[String]) -> Vec<u8> {
    let mut out: Vec<u8> = [20u32, 0, 0, 0, 1]
        .into_iter()
        .flat_map(u32::to_le_bytes)
        .collect();
    paths.iter().for_each(|p| out.extend(utf16z(p)));
    out.extend([0, 0]);
    out
}

/// Whether the list of CF_HDROP data ends inside the data: DragQueryFileW gets no size to check.
fn drop_list_ends(bytes: &[u8]) -> bool {
    let field = |i: usize| bytes.as_chunks().0.get(i).map(|b| u32::from_le_bytes(*b));
    let (Some(start), Some(wide)) = (field(0), field(4)) else {
        return false;
    };
    let list = bytes.get(start as usize..).unwrap_or_default();
    if wide != 0 {
        let units: &[[u8; 2]] = list.as_chunks().0;
        units.windows(2).any(|w| w == [[0; 2]; 2])
    } else {
        list.windows(2).any(|w| w == [0; 2])
    }
}

/// CF_DIB data from 24-bit rows given top first.
fn dib(w: u32, h: u32, stride: usize, rows: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(40 + rows.len());
    // BITMAPINFOHEADER; the third field holds 1 plane and 24 bits per pixel.
    let header = [40, w, h, 1 | 24 << 16, 0, rows.len() as u32, 0, 0, 0, 0];
    out.extend(header.into_iter().flat_map(u32::to_le_bytes));
    // Bottom row first: some apps do not read the other order.
    rows.chunks(stride.max(1))
        .rev()
        .for_each(|row| out.extend(row));
    out
}

#[cfg(windows)]
pub use win::{Clipboard, crypt, read_text, write};

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::Mutex;
    use std::sync::atomic::{AtomicIsize, Ordering};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use windows::Win32::Foundation::*;
    use windows::Win32::Graphics::Gdi::{HBITMAP, HPALETTE};
    use windows::Win32::Graphics::Imaging::*;
    use windows::Win32::Security::Cryptography::*;
    use windows::Win32::System::Com::*;
    use windows::Win32::System::DataExchange::*;
    use windows::Win32::System::Memory::*;
    use windows::Win32::System::Ole::*;
    use windows::Win32::UI::Shell::{DragQueryFileW, HDROP, SHCreateMemStream};
    use windows::Win32::UI::WindowsAndMessaging::*;
    use windows::core::{Error, PCWSTR, Result, w};

    const WM_ACTION: u32 = WM_APP;

    #[derive(Clone)]
    pub struct Clipboard {
        pub history: Arc<Mutex<History>>,
        tx: Sender<Action>,
        /// The listening window, 0 until it exists.
        window: Arc<AtomicIsize>,
    }

    impl Clipboard {
        /// `notify` runs on the clipboard thread after each change.
        pub fn start(notify: impl Fn() + Send + 'static) -> Clipboard {
            let (tx, rx) = channel();
            let history = Arc::new(Mutex::new(History::default()));
            let window = Arc::new(AtomicIsize::new(0));
            let (shared, hwnd) = (history.clone(), window.clone());
            std::thread::spawn(move || {
                if let Err(e) = run(&shared, &hwnd, rx, notify) {
                    crate::log(&format!("clipboard stopped: {e}"));
                }
            });
            Clipboard {
                history,
                tx,
                window,
            }
        }

        pub fn send(&self, action: Action) {
            let _ = self.tx.send(action);
            let hwnd = self.window.load(Ordering::SeqCst);
            // Before the window exists, the thread picks the action up when it starts to listen.
            if hwnd != 0 {
                let _ =
                    unsafe { PostMessageW(Some(HWND(hwnd as _)), WM_ACTION, WPARAM(0), LPARAM(0)) };
            }
        }
    }

    fn run(
        shared: &Mutex<History>,
        window: &AtomicIsize,
        rx: Receiver<Action>,
        notify: impl Fn(),
    ) -> Result<()> {
        unsafe { CoInitializeEx(None, COINIT_MULTITHREADED).ok()? };
        let mut path = std::env::var_os("APPDATA")
            .map(|folder| Path::new(&folder).join("ilot").join("clipboard.dat"));
        if let Some(p) = &path {
            match load(p, |b| crypt(b, false).ok()) {
                Ok((history, aside)) => {
                    if aside.is_some() {
                        crate::log("clipboard: unreadable history moved aside");
                    }
                    *shared.lock().unwrap() = history;
                }
                Err(e) => {
                    crate::log(&format!(
                        "clipboard: unreadable history, saving is off: {e}"
                    ));
                    path = None;
                }
            }
        }
        let save = || {
            let Some(p) = &path else { return };
            // Copied out, so the interface never waits for the disk.
            let history = shared.lock().unwrap().clone();
            // shortcut: every change writes the whole file, up to 32 MB plus pins; one file per
            // image if the disk writes show.
            let saved = crypt(&history.encode(), true)
                .map_err(std::io::Error::other)
                .and_then(|bytes| replace_file(p, &bytes));
            if let Err(e) = saved {
                crate::log(&format!("clipboard not saved: {e}"));
            }
        };
        notify();

        unsafe {
            // Both messages used here are posted, so the loop sees them: no window class needed.
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                w!("STATIC"),
                PCWSTR::null(),
                WINDOW_STYLE(0),
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                None,
                None,
            )?;
            AddClipboardFormatListener(hwnd)?;
            window.store(hwnd.0 as isize, Ordering::SeqCst);
            PostMessageW(Some(hwnd), WM_ACTION, WPARAM(0), LPARAM(0))?;

            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                match msg.message {
                    // Our own copy: the history already has it.
                    WM_CLIPBOARDUPDATE if GetClipboardOwner().is_ok_and(|o| o == hwnd) => {}
                    WM_CLIPBOARDUPDATE => match read(hwnd) {
                        Ok(Some(content)) => {
                            let changed = shared.lock().unwrap().push(content);
                            if changed {
                                save();
                                notify();
                            }
                        }
                        Ok(None) => {}
                        Err(e) => crate::log(&format!("clipboard not read: {e}")),
                    },
                    WM_ACTION => {
                        while let Ok(action) = rx.try_recv() {
                            if let Action::CopySecret(text) = &action {
                                if let Err(e) = write_secret(hwnd, text) {
                                    crate::log(&format!("clipboard not written: {e}"));
                                }
                                continue;
                            }
                            let content = shared.lock().unwrap().apply(action);
                            if let Some(Err(e)) = content.map(|c| write(hwnd, &c)) {
                                crate::log(&format!("clipboard not written: {e}"));
                            }
                            save();
                            notify();
                        }
                    }
                    _ => {
                        DispatchMessageW(&msg);
                    }
                }
            }
        }
        Ok(())
    }

    /// The open clipboard: other apps cannot use it until this is dropped.
    struct Open;

    impl Open {
        fn new(hwnd: HWND) -> Result<Open> {
            let mut tries = 0;
            loop {
                match unsafe { OpenClipboard(Some(hwnd)) } {
                    Ok(()) => return Ok(Open),
                    Err(e) if tries == 10 => return Err(e),
                    // Another app is using it, usually for a few milliseconds.
                    Err(_) => std::thread::sleep(std::time::Duration::from_millis(20)),
                }
                tries += 1;
            }
        }

        /// None when the format is absent, unreadable, or far too big to be kept.
        fn get(&self, format: u32) -> Option<Vec<u8>> {
            unsafe {
                let h = HGLOBAL(GetClipboardData(format).ok()?.0);
                let size = GlobalSize(h);
                // UTF-16 can take twice the size of the text that is kept.
                if size > MAX_ITEM * 2 {
                    return None;
                }
                let data = GlobalLock(h);
                if data.is_null() {
                    return None;
                }
                let bytes = std::slice::from_raw_parts(data as *const u8, size).to_vec();
                let _ = GlobalUnlock(h);
                Some(bytes)
            }
        }

        fn set(&self, format: u32, bytes: &[u8]) -> Result<()> {
            unsafe {
                let h = GlobalAlloc(GMEM_MOVEABLE, bytes.len())?;
                let data = GlobalLock(h);
                if data.is_null() {
                    let e = Error::from_thread();
                    let _ = GlobalFree(Some(h));
                    return Err(e);
                }
                std::ptr::copy_nonoverlapping(bytes.as_ptr(), data as *mut u8, bytes.len());
                let _ = GlobalUnlock(h);
                // Windows owns the memory once this succeeds.
                if let Err(e) = SetClipboardData(format, Some(HANDLE(h.0))) {
                    let _ = GlobalFree(Some(h));
                    return Err(e);
                }
                Ok(())
            }
        }
    }

    impl Drop for Open {
        fn drop(&mut self) {
            let _ = unsafe { CloseClipboard() };
        }
    }

    fn has(format: u32) -> bool {
        unsafe { IsClipboardFormatAvailable(format).is_ok() }
    }

    fn png_format() -> u32 {
        unsafe { RegisterClipboardFormatW(w!("PNG")) }
    }

    /// The text on the clipboard now, for a paste. `hwnd` is the window that asks.
    pub fn read_text(hwnd: HWND) -> Option<String> {
        let bytes = Open::new(hwnd).ok()?.get(CF_UNICODETEXT.0 as u32)?;
        Some(text_from_utf16(&bytes))
    }

    fn read(hwnd: HWND) -> Result<Option<Content>> {
        let clipboard = Open::new(hwnd)?;
        let (exclude, ignore, include) = unsafe {
            (
                RegisterClipboardFormatW(w!("ExcludeClipboardContentFromMonitorProcessing")),
                RegisterClipboardFormatW(w!("Clipboard Viewer Ignore")),
                RegisterClipboardFormatW(w!("CanIncludeInClipboardHistory")),
            )
        };
        let can_include = has(include).then(|| clipboard.get(include));
        if is_private(has(exclude) || has(ignore), can_include) {
            return Ok(None);
        }
        if has(CF_HDROP.0 as u32) {
            return Ok(read_files(&clipboard)
                .filter(|f| !f.is_empty())
                .map(Content::Files));
        }
        // Text before image: a copied spreadsheet cell offers both.
        if has(CF_UNICODETEXT.0 as u32) {
            let text = clipboard
                .get(CF_UNICODETEXT.0 as u32)
                .map(|b| text_from_utf16(&b));
            return Ok(text
                .filter(|t| !t.trim().is_empty())
                .map(Content::from_text));
        }
        // An app's own PNG keeps the transparency that CF_BITMAP loses.
        if has(png_format())
            && let Some(png) = clipboard.get(png_format()).filter(|b| b.starts_with(PNG))
        {
            return Ok(Some(Content::Image(Arc::new(png))));
        }
        // Windows makes a CF_BITMAP from any other bitmap format.
        if !has(CF_BITMAP.0 as u32) {
            return Ok(None);
        }
        let bitmap = unsafe {
            let h = GetClipboardData(CF_BITMAP.0 as u32)?;
            wic()?.CreateBitmapFromHBITMAP(
                HBITMAP(h.0),
                HPALETTE::default(),
                WICBitmapIgnoreAlpha,
            )?
        };
        // The pixels are copied: free the clipboard before the slow part.
        drop(clipboard);
        Ok(Some(Content::Image(Arc::new(encode_png(&bitmap)?))))
    }

    fn read_files(clipboard: &Open) -> Option<Vec<String>> {
        clipboard
            .get(CF_HDROP.0 as u32)
            .filter(|b| drop_list_ends(b))?;
        unsafe {
            let h = HDROP(GetClipboardData(CF_HDROP.0 as u32).ok()?.0);
            (0..DragQueryFileW(h, u32::MAX, None))
                .map(|i| {
                    let mut name = vec![0; DragQueryFileW(h, i, None) as usize + 1];
                    let len = DragQueryFileW(h, i, Some(&mut name)) as usize;
                    // A path that is not valid text could not be put back as it was.
                    String::from_utf16(name.get(..len)?).ok()
                })
                .collect()
        }
    }

    /// Puts `content` on the clipboard. `hwnd` is a window of the calling thread, which needs COM.
    pub fn write(hwnd: HWND, content: &Content) -> Result<()> {
        // Everything is ready before the current clipboard is emptied.
        let formats = match content {
            Content::Text(s) | Content::Link(s) => vec![(CF_UNICODETEXT.0 as u32, utf16z(s))],
            Content::Files(paths) => vec![(CF_HDROP.0 as u32, drop_files(paths))],
            Content::Image(png) => {
                vec![
                    (CF_DIB.0 as u32, decode_png(png)?),
                    (png_format(), png.to_vec()),
                ]
            }
        };
        let clipboard = Open::new(hwnd)?;
        unsafe { EmptyClipboard()? };
        formats
            .iter()
            .try_for_each(|(format, bytes)| clipboard.set(*format, bytes))
    }

    /// For a login code. Windows is asked to keep it out of its history and of the other devices of
    /// the user, and the programs that keep copies to leave it out.
    fn write_secret(hwnd: HWND, text: &str) -> Result<()> {
        let clipboard = Open::new(hwnd)?;
        unsafe { EmptyClipboard()? };
        // First: better not copied than kept.
        for name in [
            w!("ExcludeClipboardContentFromMonitorProcessing"),
            w!("CanIncludeInClipboardHistory"),
            w!("CanUploadToCloudClipboard"),
        ] {
            clipboard.set(unsafe { RegisterClipboardFormatW(name) }, &[0; 4])?;
        }
        clipboard.set(CF_UNICODETEXT.0 as u32, &utf16z(text))
    }

    fn wic() -> Result<IWICImagingFactory> {
        unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
    }

    fn encode_png(bitmap: &IWICBitmap) -> Result<Vec<u8>> {
        unsafe {
            let stream = SHCreateMemStream(None).ok_or(E_OUTOFMEMORY)?;
            let encoder = wic()?.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
            encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
            let mut frame = None;
            encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
            let frame = frame.ok_or(E_POINTER)?;
            frame.Initialize(None)?;
            // The size comes from the bitmap. Its 32-bit format is not one that PNG accepts.
            let pixels = WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, bitmap)?;
            frame.WriteSource(&pixels, std::ptr::null())?;
            frame.Commit()?;
            encoder.Commit()?;
            let mut size = 0;
            stream.Seek(0, STREAM_SEEK_END, Some(&mut size))?;
            stream.Seek(0, STREAM_SEEK_SET, None)?;
            let mut png = vec![0; size as usize];
            let mut read = 0;
            stream
                .Read(png.as_mut_ptr() as _, size as u32, Some(&mut read))
                .ok()?;
            png.truncate(read as usize);
            Ok(png)
        }
    }

    fn decode_png(png: &[u8]) -> Result<Vec<u8>> {
        // The picture came from another app: refuse an absurd size.
        const MAX: u64 = 512 << 20;
        unsafe {
            let wic = wic()?;
            let stream = wic.CreateStream()?;
            stream.InitializeFromMemory(png)?;
            let decoder = wic.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )?;
            // No alpha here: apps disagree on what it means in CF_DIB. "PNG" carries it.
            let frame =
                WICConvertBitmapSource(&GUID_WICPixelFormat24bppBGR, &decoder.GetFrame(0)?)?;
            let (mut w, mut h) = (0, 0);
            frame.GetSize(&mut w, &mut h)?;
            let stride = (w as u64 * 3).next_multiple_of(4);
            if stride * h as u64 > MAX {
                return Err(E_OUTOFMEMORY.into());
            }
            let mut rows = vec![0; (stride * h as u64) as usize];
            frame.CopyPixels(std::ptr::null(), stride as u32, &mut rows)?;
            Ok(dib(w, h, stride as usize, &rows))
        }
    }

    /// Encrypts or decrypts for the current Windows account.
    pub fn crypt(bytes: &[u8], encrypt: bool) -> Result<Vec<u8>> {
        let input = CRYPT_INTEGER_BLOB {
            cbData: bytes.len().try_into().map_err(|_| E_OUTOFMEMORY)?,
            pbData: bytes.as_ptr() as *mut u8,
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        let flags = CRYPTPROTECT_UI_FORBIDDEN;
        unsafe {
            if encrypt {
                CryptProtectData(&input, None, None, None, None, flags, &mut output)?;
            } else {
                CryptUnprotectData(&input, None, None, None, None, flags, &mut output)?;
            }
            let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(Some(HLOCAL(output.pbData as _)));
            Ok(result)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(s: &str) -> Content {
        Content::from_text(s.into())
    }

    fn image(size: usize, fill: u8) -> Content {
        Content::Image(Arc::new(vec![fill; size]))
    }

    fn sample() -> History {
        let mut h = History::default();
        h.push(text("héllo\r\n"));
        h.push(text("https://example.com"));
        h.push(image(3, 7));
        h.push(Content::Files(vec!["C:\\a.txt".into(), "C:\\é".into()]));
        h.apply(Action::Pin(1, true));
        h.apply(Action::SaveSnippet(Snippet {
            name: "sig".into(),
            text: "Bye".into(),
        }));
        h
    }

    fn same(a: &History, b: &History) -> bool {
        let key = |h: &History| -> Vec<_> {
            h.entries
                .iter()
                .map(|e| (e.pinned, e.content.clone()))
                .collect()
        };
        key(a) == key(b) && a.snippets == b.snippets
    }

    #[test]
    fn links() {
        for s in [
            "https://a.b/c?d=é",
            "HTTP://a.b",
            " https://a.b\r\n",
            "mailto:a@b.c",
        ] {
            assert_eq!(text(s).kind(), Kind::Link, "{s}");
        }
        for s in [
            "",
            "https://",
            "see https://a.b",
            "https://a.b c",
            "a.b",
            "éééééé",
            "C:\\x",
        ] {
            assert_eq!(text(s).kind(), Kind::Text, "{s}");
        }
        assert_eq!(sample().of_kind(Kind::Link).count(), 1);
    }

    #[test]
    fn filter_by_kind() {
        let h = sample();
        let ids = |kind: Option<Kind>| h.of_kind(kind).map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(None), [3, 2, 1, 0]);
        assert_eq!(ids(Some(Kind::Text)), [0]);
        assert_eq!(ids(Some(Kind::Link)), [1]);
        assert_eq!(ids(Some(Kind::Image)), [2]);
        assert_eq!(ids(Some(Kind::Files)), [3]);
    }

    #[test]
    fn a_text_we_copy_enters_the_history() {
        let mut h = History::default();
        let link = "https://example.com";
        assert!(h.apply(Action::Copy(link.into())) == Some(Content::Link(link.into())));
        assert!(h.entries[0].content == Content::Link(link.into()));
    }

    #[test]
    fn same_copy_moves_to_top() {
        let mut h = History::default();
        assert!(h.push(text("a")));
        h.apply(Action::Pin(0, true));
        h.push(text("b"));
        assert!(h.push(text("a")));
        assert!(!h.push(text("a")));
        let ids: Vec<_> = h.entries.iter().map(|e| (e.id, e.pinned)).collect();
        assert_eq!(ids, [(0, true), (1, false)]);
    }

    #[test]
    fn eviction_spares_pins() {
        let mut h = History::default();
        h.push(text("pinned"));
        h.apply(Action::Pin(0, true));
        for i in 0..MAX_ENTRIES + 5 {
            h.push(text(&i.to_string()));
        }
        assert_eq!(h.entries.len(), MAX_ENTRIES + 1);
        assert!(h.entries.last().unwrap().content == text("pinned"));

        for fill in 0..3 {
            h.push(image(MAX_ITEM, fill));
        }
        assert_eq!(h.of_kind(Kind::Image).count(), MAX_BYTES / MAX_ITEM);
        assert!(!h.push(image(MAX_ITEM + 1, 9)));
        assert_eq!(h.entries.len(), 3);
    }

    #[test]
    fn actions() {
        let mut h = sample();
        assert!(h.apply(Action::Restore(0)) == Some(text("héllo\r\n")));
        assert_eq!(h.entries[0].id, 0);
        assert!(h.apply(Action::Restore(99)).is_none());
        h.apply(Action::Delete(2));
        assert_eq!(h.entries.len(), 3);
        h.apply(Action::Clear);
        assert_eq!(h.entries.len(), 1);
        h.apply(Action::SaveSnippet(Snippet {
            name: "sig".into(),
            text: "New".into(),
        }));
        assert_eq!(h.snippets.len(), 1);
        assert!(h.apply(Action::CopySnippet("sig".into())) == Some(text("New")));
        h.apply(Action::DeleteSnippet("sig".into()));
        assert!(h.snippets.is_empty());
    }

    #[test]
    fn round_trip() {
        let h = sample();
        let mut back = History::decode(&h.encode()).unwrap();
        assert!(same(&h, &back));
        back.push(text("new"));
        let mut ids: Vec<_> = back.entries.iter().map(|e| e.id).collect();
        ids.sort();
        ids.dedup();
        assert_eq!(ids.len(), 5);
    }

    #[test]
    fn damaged_data_is_refused() {
        let good = sample().encode();
        for n in 0..good.len() {
            assert!(History::decode(&good[..n]).is_none(), "cut at {n}");
        }
        for i in 0..good.len() {
            let mut bad = good.clone();
            bad[i] = 0xff;
            // Some bytes are free text: the point is that nothing panics.
            let _ = History::decode(&bad);
        }
        assert!(History::decode(&[&good[..], &[0]].concat()).is_none());
        assert!(History::decode(&[MAGIC, &[0xff; 8]].concat()).is_none());
    }

    #[test]
    fn unreadable_file_is_kept_aside() {
        let folder = std::env::temp_dir().join(format!("orbit-clipboard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("clipboard.dat");
        let plain = |b: &[u8]| Some(b.to_vec());
        assert!(load(&path, plain).unwrap().1.is_none());

        replace_file(&path, b"old").unwrap();
        replace_file(&path, &sample().encode()).unwrap();
        let (h, aside) = load(&path, plain).unwrap();
        assert!(same(&h, &sample()) && aside.is_none());

        for bad in ["bad", "bad2"] {
            replace_file(&path, bad.as_bytes()).unwrap();
            let (h, aside) = load(&path, plain).unwrap();
            assert!(h.entries.is_empty() && !path.exists());
            assert_eq!(aside, Some(path.with_extension(bad)));
        }
        assert_eq!(std::fs::read(path.with_extension("bad")).unwrap(), b"bad");
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn private_copies() {
        assert!(!is_private(false, None));
        assert!(is_private(true, None));
        assert!(is_private(false, Some(Some(vec![0; 4]))));
        assert!(is_private(false, Some(None)));
        assert!(!is_private(false, Some(Some(vec![1, 0, 0, 0]))));
    }

    #[test]
    fn clipboard_formats() {
        assert_eq!(
            text_from_utf16(&[utf16z("a😀"), utf16z("after")].concat()),
            "a😀"
        );
        assert_eq!(text_from_utf16(&[0x61, 0, 0x62]), "a");
        let files = drop_files(&["C:\\a".into(), "b".into()]);
        assert_eq!(files.len(), 20 + 10 + 4 + 2);
        assert_eq!((files[0], files[16]), (20, 1));
        assert_eq!(text_from_utf16(&files[20..]), "C:\\a");
        let d = dib(1, 2, 4, &[1, 1, 1, 0, 2, 2, 2, 0]);
        assert_eq!(d[12..16], [1, 0, 24, 0]);
        assert_eq!(d[40..], [2, 2, 2, 0, 1, 1, 1, 0]);
    }

    #[test]
    fn stale_ids_and_names_do_nothing() {
        let mut h = sample();
        for action in [
            Action::Restore(99),
            Action::Pin(99, true),
            Action::Delete(99),
            Action::CopySnippet("none".into()),
            Action::DeleteSnippet("none".into()),
        ] {
            assert!(h.apply(action).is_none());
        }
        assert!(same(&h, &sample()));
    }

    #[test]
    fn unpinned_entries_are_bounded_again() {
        let mut h = History::default();
        for i in 0..MAX_ENTRIES as u64 + 5 {
            h.push(text(&i.to_string()));
            h.apply(Action::Pin(i, true));
        }
        for i in 0..MAX_ENTRIES as u64 + 5 {
            h.apply(Action::Pin(i, false));
        }
        h.push(text("last"));
        assert_eq!(h.entries.len(), MAX_ENTRIES);
        assert!(h.entries[0].content == text("last"));
    }

    #[test]
    fn interrupted_write_is_harmless() {
        let folder = std::env::temp_dir().join(format!("orbit-clip-write-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
        let path = folder.join("clipboard.dat");
        let plain = |b: &[u8]| Some(b.to_vec());
        let good = sample().encode();
        replace_file(&path, &good).unwrap();
        std::fs::write(path.with_extension("tmp"), [7; 5000]).unwrap();
        assert!(same(&load(&path, plain).unwrap().0, &sample()));
        replace_file(&path, &good).unwrap();
        assert!(std::fs::read(&path).unwrap() == good);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn malformed_windows_data() {
        assert_eq!(text_from_utf16(&[0x41]), "");
        assert_eq!(text_from_utf16(&[0, 0xd8]), "\u{fffd}");
        assert!(is_private(false, Some(Some(vec![]))));
        assert_eq!(dib(0, 0, 0, &[]).len(), 40);

        let files = drop_files(&["C:\\a".into(), "b".into()]);
        assert!(drop_list_ends(&files));
        for n in 0..files.len() {
            assert!(!drop_list_ends(&files[..n]), "cut at {n}");
        }
        let mut outside = files.clone();
        outside[..4].fill(0xff);
        assert!(!drop_list_ends(&outside));
        // The older list of single bytes.
        let mut narrow = files[..20].to_vec();
        narrow[16] = 0;
        narrow.extend(b"C:\\a\0");
        assert!(!drop_list_ends(&narrow));
        narrow.push(0);
        assert!(drop_list_ends(&narrow));
    }
}
