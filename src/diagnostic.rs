//! `orbit.exe --diagnostic` and the button of the settings: %TEMP%\orbit-diagnostic.txt, to help
//! find a problem. It holds nothing about the person: what may be a name is taken out of the log.

/// Lines of the log that are kept.
const LINES: usize = 60;

/// The words of a name, to be recognised in a line. A single letter or a number tells nobody.
fn words(name: &str) -> impl Iterator<Item = String> {
    let all = name.split(|c: char| !c.is_alphanumeric());
    all.filter(|w| w.chars().count() > 1 && w.chars().any(char::is_alphabetic))
        .map(str::to_lowercase)
}

/// A line of the log without what may tell who uses the PC: quoted texts, paths, addresses, and
/// the words of `names`.
fn clean(line: &str, names: &[String]) -> String {
    let mut line = line.to_string();
    // From the first quote to the last: a quoted text may hold quotes.
    if let (Some(a), Some(b)) = (line.find('"'), line.rfind('"'))
        && a < b
    {
        line.replace_range(a + 1..b, "…");
    }
    // A path may hold spaces: nothing after its start is kept.
    let bytes = line.as_bytes();
    let path = (0..bytes.len()).find(|&i| {
        let rest = &bytes[i..];
        rest.starts_with(b"\\\\")
            || (rest.len() > 2
                && rest[0].is_ascii_alphabetic()
                && rest[1] == b':'
                && matches!(rest[2], b'\\' | b'/')
                // Not the end of "https:/".
                && !(i > 0 && bytes[i - 1].is_ascii_alphanumeric()))
    });
    if let Some(at) = path {
        line.truncate(at);
        line.push('…');
    }
    let private = |w: &str| w.contains("://") || w.contains('@');
    let line: Vec<&str> = (line.split(' '))
        .map(|w| if private(w) { "…" } else { w })
        .collect();
    let line = line.join(" ");
    let mut out = String::new();
    let mut rest = line.as_str();
    while let Some(c) = rest.chars().next() {
        let end = rest.find(|c: char| !c.is_alphanumeric());
        let word = &rest[..end.unwrap_or(rest.len())];
        if word.is_empty() {
            out.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let known = names.contains(&word.to_lowercase());
        out += if known { "…" } else { word };
        rest = &rest[word.len()..];
    }
    out.chars().take(300).collect()
}

#[cfg(windows)]
pub use win::*;

#[cfg(windows)]
mod win {
    use super::*;
    use crate::config::{self, Config};
    use crate::widgets::Widgets;
    use crate::{band, extras, obs, store, taskbar, wallpaper};
    use std::fmt::Write;
    use std::io::{Read, Seek, SeekFrom};
    use std::path::PathBuf;
    use windows::Win32::Foundation::POINT;
    use windows::Win32::Graphics::Dxgi::*;
    use windows::Win32::Graphics::Gdi::*;
    use windows::Win32::System::Registry::*;
    use windows::Win32::UI::HiDpi::{GetDpiForMonitor, MDT_EFFECTIVE_DPI};
    use windows::core::{Interface, PCWSTR, w};

    /// Writes the file and gives its path.
    pub fn write() -> std::io::Result<PathBuf> {
        let path = std::env::temp_dir().join("orbit-diagnostic.txt");
        // Windows shows it to anyone, some editors only read it well with the mark at the start.
        std::fs::write(&path, format!("\u{feff}{}", text()).replace('\n', "\r\n"))?;
        Ok(path)
    }

    pub fn failed(french: bool) -> &'static str {
        if french {
            "Fichier non créé"
        } else {
            "The file could not be created"
        }
    }

    fn text() -> String {
        let config = Config::load(store::path(""));
        let mut out = format!("ORBIT {}\n", env!("CARGO_PKG_VERSION"));
        // Writing to a String cannot fail.
        let _ = writeln!(out, "Windows {}", windows_version());
        for d in wallpaper::displays() {
            let [left, top, right, bottom] = d.area;
            let (scale, hertz) = scale_and_hertz(left, top);
            let _ = writeln!(
                out,
                "Screen {}: {}x{}, {scale} %, {hertz} Hz",
                d.number,
                right - left,
                bottom - top,
            );
        }
        for card in cards().unwrap_or_default() {
            let _ = writeln!(out, "Graphics: {card}");
        }
        let i = config.island();
        let _ = writeln!(
            out,
            "Island: theme {}, notch {}, at rest {}, line in full screen {}, still {}",
            i.theme.id(),
            i.notch,
            i.rest.id(),
            i.line,
            i.still,
        );
        let on: Vec<&str> = modules(&config)
            .into_iter()
            .filter_map(|(name, on)| on.then_some(name))
            .collect();
        let _ = writeln!(out, "On: {}", on.join(", "));
        out += "\nLog:\n";
        let names: Vec<String> = ["USERNAME", "COMPUTERNAME", "USERPROFILE"]
            .into_iter()
            .filter_map(|v| std::env::var(v).ok())
            .flat_map(|v| words(v.rsplit('\\').next().unwrap_or("")).collect::<Vec<_>>())
            .collect();
        let log = log_end().unwrap_or_default();
        let lines: Vec<&str> = log.lines().collect();
        for line in &lines[lines.len().saturating_sub(LINES)..] {
            out += &clean(line, &names);
            out.push('\n');
        }
        out
    }

    fn modules(config: &Config) -> [(&'static str, bool); 15] {
        let on = |id| config.bool(id, false);
        [
            ("lyrics", on(config::LYRICS)),
            ("screenshots", on(config::SCREENSHOTS)),
            ("notifications", config.notices_on()),
            ("scripts", on(config::SCRIPTS)),
            ("agents", on(config::AGENTS)),
            ("chat", on(config::CHAT)),
            ("widgets", Widgets::any_saved()),
            ("band", band::Settings::load().on),
            ("obs", obs::Settings::load().on),
            ("exports", crate::export::folder().is_some()),
            ("wallpaper", wallpaper::Settings::load().on),
            ("switcher", extras::load_style().is_some()),
            ("taskbar", taskbar::Settings::load().on),
            ("drawer", crate::drawer::Drawer::load(false, || {}).is_on()),
            (
                "phone",
                store::path(extras::PHONE).is_some_and(|p| p.exists()),
            ),
        ]
    }

    /// "11 25H2, build 26300.1234, x86_64"
    fn windows_version() -> String {
        let key = w!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion");
        let text = |name: PCWSTR| {
            let mut value = [0u16; 64];
            let mut size = size_of_val(&value) as u32;
            let read = unsafe {
                RegGetValueW(
                    HKEY_LOCAL_MACHINE,
                    key,
                    name,
                    RRF_RT_REG_SZ,
                    None,
                    Some(value.as_mut_ptr().cast()),
                    Some(&mut size),
                )
            };
            let end = value.iter().position(|c| *c == 0).unwrap_or(0);
            read.ok()
                .map_or(String::new(), |_| String::from_utf16_lossy(&value[..end]))
        };
        let (mut patch, mut size) = (0u32, 4u32);
        let _ = unsafe {
            RegGetValueW(
                HKEY_LOCAL_MACHINE,
                key,
                w!("UBR"),
                RRF_RT_REG_DWORD,
                None,
                Some((&raw mut patch).cast()),
                Some(&mut size),
            )
        };
        let build = text(w!("CurrentBuildNumber"));
        // The registry still says "Windows 10" on Windows 11.
        let new = build.parse::<u32>().is_ok_and(|b| b >= 22_000);
        format!(
            "{} {}, build {build}.{patch}, {}",
            if new { 11 } else { 10 },
            text(w!("DisplayVersion")),
            std::env::consts::ARCH,
        )
    }

    /// Of the screen with this corner: percent, and pictures a second.
    fn scale_and_hertz(x: i32, y: i32) -> (u32, u32) {
        let mut info = MONITORINFOEXW::default();
        info.monitorInfo.cbSize = size_of::<MONITORINFOEXW>() as u32;
        let mut mode = DEVMODEW {
            dmSize: size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let (mut dpi, mut same) = (96, 96);
        unsafe {
            let m = MonitorFromPoint(POINT { x, y }, MONITOR_DEFAULTTONEAREST);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            if GetMonitorInfoW(m, (&raw mut info).cast()).as_bool() {
                let name = PCWSTR(info.szDevice.as_ptr());
                let _ = EnumDisplaySettingsW(name, ENUM_CURRENT_SETTINGS, &mut mode);
            }
        }
        (dpi * 100 / 96, mode.dmDisplayFrequency)
    }

    /// Name, memory and driver of each graphics card.
    fn cards() -> windows::core::Result<Vec<String>> {
        let mut all = vec![];
        unsafe {
            let factory: IDXGIFactory1 = CreateDXGIFactory1()?;
            while let Ok(card) = factory.EnumAdapters1(all.len() as u32) {
                let d = card.GetDesc1()?;
                let end = d.Description.iter().position(|c| *c == 0);
                let name = String::from_utf16_lossy(&d.Description[..end.unwrap_or(128)]);
                let v = card.CheckInterfaceSupport(&IDXGIDevice::IID).unwrap_or(0) as u64;
                all.push(format!(
                    "{name}, {} MB, driver {}.{}.{}.{}",
                    d.DedicatedVideoMemory >> 20,
                    v >> 48,
                    v >> 32 & 0xffff,
                    v >> 16 & 0xffff,
                    v & 0xffff,
                ));
            }
        }
        Ok(all)
    }

    /// The log is never emptied: only its end is read.
    fn log_end() -> std::io::Result<String> {
        const SIZE: u64 = 64 << 10;
        let mut file = std::fs::File::open(std::env::temp_dir().join("orbit.log"))?;
        let start = file.metadata()?.len().saturating_sub(SIZE);
        file.seek(SeekFrom::Start(start))?;
        let mut bytes = vec![];
        file.take(SIZE).read_to_end(&mut bytes)?;
        let text = String::from_utf8_lossy(&bytes);
        // The first line may be cut, in the middle of what `clean` looks for.
        let whole = if start > 0 {
            text.split_once('\n')
        } else {
            None
        };
        Ok(whole.map_or(&*text, |t| t.1).into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_log_tells_nobody() {
        let names: Vec<String> = ["Zoé Martin", "PC-ZOE", "DESKTOP-4", "x"]
            .into_iter()
            .flat_map(words)
            .collect();
        for (line, kept) in [
            (
                "draw: Accès refusé. (0x80070005)",
                "draw: Accès refusé. (0x80070005)",
            ),
            (
                "wallpaper: Screen { video: \"C:\\\\a b\\\\c.mp4\" }",
                "wallpaper: Screen { video: \"…\" }",
            ),
            ("not found: C:\\Users\\Zoé Martin\\a.txt", "not found: …"),
            ("share \\\\nas\\films", "share …"),
            ("casque de ZOÉ, zoéline", "casque de …, zoéline"),
            ("host pc-zoe 4", "host …-… 4"),
            ("asked https://me.example/secret now", "asked … now"),
            ("mail a@b.fr", "mail …"),
            ("title \"a \"b\" c\"", "title \"…\""),
            ("one \" only", "one \" only"),
        ] {
            assert_eq!(clean(line, &names), kept);
        }
        assert_eq!(clean(&"é".repeat(1000), &names).chars().count(), 300);
    }
}
