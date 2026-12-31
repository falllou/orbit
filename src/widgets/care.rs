//! What the performance widget does when it is clicked, and the measures of the PC that take time.
//!
//! Memory: Windows takes back what the apps of the user are not using right now. They ask for it
//! again when they need it. Temporary files: only in the %TEMP% of the user, older than a day, not
//! in use, and never through a link.

use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

/// How old a temporary file has to be.
const OLD: Duration = Duration::from_secs(86_400);
/// Far more than there are, unless something is wrong.
const MOST: usize = 1_000_000;

#[cfg(windows)]
fn is_link(meta: &std::fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const REPARSE_POINT: u32 = 0x400;
    meta.file_attributes() & REPARSE_POINT != 0
}

#[cfg(not(windows))]
fn is_link(meta: &std::fs::Metadata) -> bool {
    meta.is_symlink()
}

/// Gives `each` the files of a folder that are old enough, with their size.
fn old_files(
    folder: &Path,
    now: SystemTime,
    wanted: &dyn Fn() -> bool,
    each: &mut dyn FnMut(&Path, u64),
) {
    let mut folders = vec![folder.to_path_buf()];
    let mut seen = 0;
    while let Some(folder) = folders.pop() {
        let Ok(files) = std::fs::read_dir(&folder) else {
            continue;
        };
        for file in files.flatten() {
            seen += 1;
            if seen > MOST || !wanted() {
                return;
            }
            let path = file.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            if is_link(&meta) {
                continue;
            }
            if meta.is_dir() {
                folders.push(path);
                continue;
            }
            // A file just taken out of an archive may keep the date it had there.
            let dates = [meta.modified().ok(), meta.created().ok()];
            let last = dates.into_iter().flatten().max();
            let age = last.and_then(|t| now.duration_since(t).ok());
            if meta.is_file() && age.is_some_and(|a| a > OLD) {
                each(&path, meta.len());
            }
        }
    }
}

/// The temporary folder, unless its variable leads to something that does not look like one.
pub fn temp_folder() -> Option<PathBuf> {
    let folder = std::fs::canonicalize(std::env::temp_dir()).ok()?;
    looks_temporary(&folder).then_some(folder)
}

fn looks_temporary(folder: &Path) -> bool {
    let known = |name: &str| ["temp", "tmp"].contains(&name.to_lowercase().as_str());
    folder
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .any(known)
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use std::ffi::c_void;
    use std::os::windows::fs::OpenOptionsExt;
    use windows::Win32::Foundation::*;
    use windows::Win32::Security::*;
    use windows::Win32::Storage::FileSystem::*;
    use windows::Win32::System::Diagnostics::ToolHelp::*;
    use windows::Win32::System::IO::DeviceIoControl;
    use windows::Win32::System::Ioctl::*;
    use windows::Win32::System::LibraryLoader::*;
    use windows::Win32::System::ProcessStatus::EmptyWorkingSet;
    use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
    use windows::Win32::System::Threading::*;
    use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
    use windows::core::{HSTRING, Owned, PCSTR, s, w};

    /// Bytes of temporary files that `clean_temp` would erase.
    pub fn temp_size(wanted: &dyn Fn() -> bool) -> u64 {
        let mut total = 0;
        if let Some(folder) = temp_folder() {
            old_files(&folder, SystemTime::now(), wanted, &mut |_, size| {
                total += size;
            });
        }
        total
    }

    /// Bytes erased.
    pub fn clean_temp(wanted: &dyn Fn() -> bool) -> u64 {
        temp_folder().map_or(0, |folder| clean(&folder, SystemTime::now(), wanted))
    }

    pub(super) fn clean(folder: &Path, now: SystemTime, wanted: &dyn Fn() -> bool) -> u64 {
        let mut total = 0;
        old_files(folder, now, wanted, &mut |path, size| {
            // Opened for nobody else, a file in use is refused. It goes when closed, just below.
            let open = std::fs::OpenOptions::new()
                .access_mode(DELETE.0)
                .share_mode(0)
                .custom_flags((FILE_FLAG_DELETE_ON_CLOSE | FILE_FLAG_OPEN_REPARSE_POINT).0)
                .open(path);
            if open.is_ok() {
                total += size;
            }
        });
        total
    }

    /// Bytes of memory: free, then all.
    pub fn memory() -> (u64, u64) {
        let mut m = MEMORYSTATUSEX {
            dwLength: size_of::<MEMORYSTATUSEX>() as u32,
            ..Default::default()
        };
        let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
        (m.ullAvailPhys, m.ullTotalPhys)
    }

    /// The user a process runs for.
    fn owner(process: HANDLE) -> Option<[u64; 32]> {
        let mut token = HANDLE::default();
        // u64 for the alignment of TOKEN_USER, which its identifier follows.
        let mut buffer = [0u64; 32];
        unsafe {
            OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
            let token = Owned::new(token);
            let (out, room) = (buffer.as_mut_ptr().cast(), size_of_val(&buffer) as u32);
            GetTokenInformation(*token, TokenUser, Some(out), room, &mut 0).ok()?;
        }
        Some(buffer)
    }

    /// Bytes that Windows got back from the apps of the user, but the one they are using.
    pub fn free_memory() -> u64 {
        let before = memory().0;
        // SAFETY: each handle is closed once, and each buffer has the size given.
        unsafe {
            let mut front = 0;
            GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut front));
            let me = owner(GetCurrentProcess());
            let Ok(list) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
                return 0;
            };
            let list = Owned::new(list);
            let mut one = PROCESSENTRY32W {
                dwSize: size_of::<PROCESSENTRY32W>() as u32,
                ..Default::default()
            };
            let mut all = Vec::new();
            let mut more = Process32FirstW(*list, &mut one).is_ok();
            while more {
                all.push((one.th32ProcessID, one.szExeFile));
                more = Process32NextW(*list, &mut one).is_ok();
            }
            // A browser works in many processes.
            let front = all.iter().find(|p| p.0 == front).map(|p| p.1);
            for (id, name) in all {
                if Some(name) == front || id == GetCurrentProcessId() {
                    continue;
                }
                let rights = PROCESS_QUERY_LIMITED_INFORMATION | PROCESS_SET_QUOTA;
                let Ok(process) = OpenProcess(rights, false, id) else {
                    continue;
                };
                let process = Owned::new(process);
                let same = me.zip(owner(*process)).is_some_and(|(a, b)| {
                    let sid = |b: &[u64; 32]| (*b.as_ptr().cast::<TOKEN_USER>()).User.Sid;
                    EqualSid(sid(&a), sid(&b)).is_ok()
                });
                if same {
                    let _ = EmptyWorkingSet(*process);
                }
            }
        }
        memory().0.saturating_sub(before)
    }

    /// The number of each disk that says its temperature, in °C. Opened without any right, which
    /// Windows grants to everyone.
    pub fn disks_heat() -> Vec<(u32, i16)> {
        let heat = |i: u32| {
            let name = HSTRING::from(format!(r"\\.\PhysicalDrive{i}"));
            let share = FILE_SHARE_READ | FILE_SHARE_WRITE;
            let query = STORAGE_PROPERTY_QUERY {
                PropertyId: StorageDeviceTemperatureProperty,
                QueryType: PropertyStandardQuery,
                ..Default::default()
            };
            // Several sensors may follow the first, which is the one of the whole disk.
            let mut out = [0u64; 64];
            // SAFETY: both buffers have the size given, and the second one is aligned for its type.
            unsafe {
                let none = FILE_FLAGS_AND_ATTRIBUTES(0);
                let disk = CreateFileW(&name, 0, share, None, OPEN_EXISTING, none, None).ok()?;
                let disk = Owned::new(disk);
                let mut read = 0;
                DeviceIoControl(
                    *disk,
                    IOCTL_STORAGE_QUERY_PROPERTY,
                    Some((&raw const query).cast::<c_void>()),
                    size_of_val(&query) as u32,
                    Some(out.as_mut_ptr().cast()),
                    size_of_val(&out) as u32,
                    Some(&mut read),
                    None,
                )
                .ok()?;
                let said = &*out.as_ptr().cast::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>();
                let whole = size_of::<STORAGE_TEMPERATURE_DATA_DESCRIPTOR>();
                let known = read as usize >= whole && said.InfoCount > 0;
                let heat = said.TemperatureInfo[0].Temperature;
                // 0 and the lowest number both say that it is not known.
                (known && (1..150).contains(&heat)).then_some((i, heat))
            }
        };
        (0..16).filter_map(heat).collect()
    }

    /// Percents of the fans of the first NVIDIA card, from its own library when the driver put one
    /// in Windows.
    pub struct Nvidia {
        library: HMODULE,
        device: *mut c_void,
    }

    type Plain = unsafe extern "C" fn() -> i32;
    type Pick = unsafe extern "C" fn(u32, *mut *mut c_void) -> i32;
    type Read = unsafe extern "C" fn(*mut c_void, *mut u32) -> i32;

    impl Nvidia {
        pub fn open() -> Option<Nvidia> {
            // SAFETY: only from the system folder. These functions have had these shapes since the
            // first version of the library, and 0 says that they did their work.
            unsafe {
                let place = LOAD_LIBRARY_SEARCH_SYSTEM32;
                let library = LoadLibraryExW(w!("nvml.dll"), None, place).ok()?;
                let mut card = Nvidia {
                    library,
                    device: std::ptr::null_mut(),
                };
                let start: Plain = std::mem::transmute(card.function(s!("nvmlInit_v2"))?);
                if start() != 0 {
                    return None;
                }
                let pick = card.function(s!("nvmlDeviceGetHandleByIndex_v2"))?;
                let pick: Pick = std::mem::transmute(pick);
                let mut device = std::ptr::null_mut();
                (pick(0, &mut device) == 0).then(|| {
                    card.device = device;
                    card
                })
            }
        }

        fn function(&self, name: PCSTR) -> FARPROC {
            unsafe { GetProcAddress(self.library, name) }
        }

        /// `None` for a card without fans of its own.
        pub fn fan(&self) -> Option<u32> {
            let mut percent = 0;
            // SAFETY: as above, with the card that the library gave.
            unsafe {
                let read = self.function(s!("nvmlDeviceGetFanSpeed"))?;
                let read: Read = std::mem::transmute(read);
                (read(self.device, &mut percent) == 0).then_some(percent)
            }
        }
    }

    impl Drop for Nvidia {
        fn drop(&mut self) {
            unsafe {
                if let Some(stop) = self.function(s!("nvmlShutdown")) {
                    let stop: Plain = std::mem::transmute(stop);
                    stop();
                }
                let _ = FreeLibrary(self.library);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_old_files_of_the_folder_itself() {
        let root = std::env::temp_dir().join(format!("orbit-care-{}", std::process::id()));
        let (inside, outside) = (root.join("in/deep"), root.join("out"));
        std::fs::create_dir_all(&inside).unwrap();
        std::fs::create_dir_all(&outside).unwrap();
        std::fs::write(inside.join("old"), b"12345").unwrap();
        std::fs::write(outside.join("precious"), b"1").unwrap();
        // Two days from now, all that is there is old, but for one written an hour before.
        let now = SystemTime::now() + 2 * OLD;
        let recent = std::fs::File::create(inside.join("recent")).unwrap();
        recent.set_modified(now - OLD / 24).unwrap();
        drop(recent);
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, root.join("in/folder")).unwrap();
            std::os::unix::fs::symlink(outside.join("precious"), root.join("in/file")).unwrap();
        }
        let find = |now| {
            let mut found = Vec::new();
            old_files(&root.join("in"), now, &|| true, &mut |path, size| {
                found.push((path.to_path_buf(), size));
            });
            found
        };
        let (later, today) = (find(now), find(SystemTime::now()));
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!(later, [(inside.join("old"), 5)]);
        assert_eq!(today, []);
    }

    #[cfg(windows)]
    #[test]
    fn files_in_use_stay() {
        let root = std::env::temp_dir().join(format!("orbit-clean-{}", std::process::id()));
        std::fs::create_dir_all(root.join("deep")).unwrap();
        let files = ["old", "deep/old", "used"].map(|f| root.join(f));
        for file in &files {
            std::fs::write(file, b"12345").unwrap();
        }
        let used = std::fs::File::open(&files[2]).unwrap();
        let young = win::clean(&root, SystemTime::now(), &|| true);
        let old = win::clean(&root, SystemTime::now() + 2 * OLD, &|| true);
        let left = files.map(|f| f.exists());
        drop(used);
        std::fs::remove_dir_all(&root).unwrap();
        assert_eq!((young, old, left), (0, 10, [false, false, true]));
    }

    #[test]
    fn a_strange_folder_is_left_alone() {
        assert!(looks_temporary(Path::new("/home/me/AppData/Local/Temp")));
        assert!(looks_temporary(Path::new("/d/TMP/2")));
        assert!(!looks_temporary(Path::new("/home/me/Documents")));
        assert!(!looks_temporary(Path::new("/")));
    }
}
