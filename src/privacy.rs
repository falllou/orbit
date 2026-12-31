//! Tells which apps are using the microphone, the camera or a screen capture.

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sensor {
    Microphone,
    Camera,
    ScreenCapture,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Use {
    pub sensor: Sensor,
    pub app: String,
}

/// App name from a classic app's key: its full path, with '#' in place of '\'.
// shortcut: file name only ("chrome"), read the version resource if the island needs "Google Chrome"
fn classic_app_name(key: &str) -> &str {
    let file = key.rsplit('#').next().unwrap_or(key);
    match file
        .len()
        .checked_sub(4)
        .and_then(|n| file.split_at_checked(n))
    {
        Some((stem, end)) if !stem.is_empty() && end.eq_ignore_ascii_case(".exe") => stem,
        _ => file,
    }
}

/// App name from a package family name such as "Microsoft.WindowsCamera_8wekyb3d8bbwe".
// shortcut: identity name only, ask the package for its display name if the island needs it
fn packaged_app_name(key: &str) -> &str {
    let name = key.rsplit_once('_').map_or(key, |(name, _)| name);
    name.rsplit('.').next().unwrap_or(name)
}

#[cfg(windows)]
pub use win::Privacy;

#[cfg(windows)]
mod win {
    use super::*;
    use std::sync::{Arc, Mutex};
    use windows::Win32::Foundation::{HANDLE, WAIT_OBJECT_0};
    use windows::Win32::System::Registry::*;
    use windows::Win32::System::Threading::{CreateEventW, INFINITE, WaitForSingleObject};
    use windows::core::{Error, HSTRING, Owned, PWSTR, Result, w};

    // Observed behaviour of Windows 10 and 11, not a documented API.
    const STORE: &str =
        r"Software\Microsoft\Windows\CurrentVersion\CapabilityAccessManager\ConsentStore";
    const CAPABILITIES: [(&str, Sensor); 4] = [
        ("microphone", Sensor::Microphone),
        ("webcam", Sensor::Camera),
        ("graphicsCaptureProgrammatic", Sensor::ScreenCapture),
        ("graphicsCaptureWithoutBorder", Sensor::ScreenCapture),
    ];
    const CLASSIC: &str = "NonPackaged";

    pub struct Privacy {
        pub uses: Arc<Mutex<Vec<Use>>>,
    }

    impl Privacy {
        /// `notify` runs on the privacy thread after each change, and at start if one is in use.
        pub fn start(notify: impl Fn() + Send + 'static) -> Privacy {
            let uses = Arc::new(Mutex::new(Vec::new()));
            let shared = uses.clone();
            std::thread::spawn(move || {
                if let Err(e) = run(&shared, notify) {
                    crate::log(&format!("privacy stopped: {e}"));
                }
            });
            Privacy { uses }
        }
    }

    fn run(shared: &Mutex<Vec<Use>>, notify: impl Fn()) -> Result<()> {
        let store = open(HKEY_CURRENT_USER, STORE)?;
        let changed: Owned<HANDLE> = unsafe { Owned::new(CreateEventW(None, false, false, None)?) };
        loop {
            // Arm before reading, so that no change falls in between.
            let filter = REG_NOTIFY_CHANGE_NAME | REG_NOTIFY_CHANGE_LAST_SET;
            unsafe { RegNotifyChangeKeyValue(*store, true, filter, Some(*changed), true) }.ok()?;
            let uses = read_uses(*store);
            let different = *shared.lock().unwrap() != uses;
            if different {
                *shared.lock().unwrap() = uses;
                notify();
            }
            if unsafe { WaitForSingleObject(*changed, INFINITE) } != WAIT_OBJECT_0 {
                return Err(Error::from_thread());
            }
        }
    }

    fn open(parent: HKEY, path: &str) -> Result<Owned<HKEY>> {
        let mut key = HKEY::default();
        unsafe {
            RegOpenKeyExW(parent, &HSTRING::from(path), None, KEY_READ, &mut key).ok()?;
            Ok(Owned::new(key))
        }
    }

    // shortcut: an app that crashed while recording may stay listed, compare with its process if seen
    fn read_uses(store: HKEY) -> Vec<Use> {
        let mut uses = Vec::new();
        for (capability, sensor) in CAPABILITIES {
            // A capability that was never used has no key.
            let Ok(key) = open(store, capability) else {
                continue;
            };
            let mut add = |app: &str| {
                let found = Use {
                    sensor,
                    app: app.to_string(),
                };
                if !uses.contains(&found) {
                    uses.push(found);
                }
            };
            active_keys(*key)
                .iter()
                .for_each(|k| add(packaged_app_name(k)));
            if let Ok(classic) = open(*key, CLASSIC) {
                active_keys(*classic)
                    .iter()
                    .for_each(|k| add(classic_app_name(k)));
            }
        }
        uses
    }

    /// Names of the subkeys whose last use has a start but no end yet.
    fn active_keys(key: HKEY) -> Vec<String> {
        let mut names = Vec::new();
        for index in 0.. {
            // Windows limits a key name to 255 characters.
            let mut name = [0u16; 256];
            let mut len = name.len() as u32;
            let status = unsafe {
                RegEnumKeyExW(
                    key,
                    index,
                    Some(PWSTR(name.as_mut_ptr())),
                    &mut len,
                    None,
                    None,
                    None,
                    None,
                )
            };
            if status.is_err() {
                break;
            }
            let name = String::from_utf16_lossy(&name[..len as usize]);
            if last_stop(key, &name) == Some(0) {
                names.push(name);
            }
        }
        names
    }

    fn last_stop(key: HKEY, name: &str) -> Option<u64> {
        let (mut value, mut size) = (0u64, size_of::<u64>() as u32);
        unsafe {
            RegGetValueW(
                key,
                &HSTRING::from(name),
                w!("LastUsedTimeStop"),
                RRF_RT_REG_QWORD,
                None,
                Some((&raw mut value).cast()),
                Some(&mut size),
            )
        }
        .ok()
        .ok()?;
        Some(value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_names() {
        assert_eq!(
            classic_app_name("C:#Program Files#Zoom#bin#Zoom.exe"),
            "Zoom"
        );
        assert_eq!(classic_app_name("C:#Apps#OBS Studio#obs64.EXE"), "obs64");
        assert_eq!(classic_app_name("C:#Jeux#Été.exe"), "Été");
        assert_eq!(
            classic_app_name("C:#x#aé文"),
            "aé文",
            "no cut inside a character"
        );
        assert_eq!(classic_app_name("tool"), "tool");
        assert_eq!(classic_app_name(""), "");
    }

    #[test]
    fn packaged_names() {
        assert_eq!(
            packaged_app_name("Microsoft.WindowsCamera_8wekyb3d8bbwe"),
            "WindowsCamera"
        );
        assert_eq!(packaged_app_name("MSTeams_8wekyb3d8bbwe"), "MSTeams");
        assert_eq!(packaged_app_name("odd"), "odd");
    }

    #[test]
    fn odd_names_do_not_panic() {
        for key in ["", "#", "_", ".", ".exe", "é", "éé.é", "C:#", "日本.exe"] {
            classic_app_name(key);
            packaged_app_name(key);
        }
        assert_eq!(classic_app_name("C:#Apps#my.app.v2.exe"), "my.app.v2");
    }
}
