//! Turns off the Start menu of Windows (`StartMenuExperienceHost.exe`, about 40 MB) while the
//! island has its own, and its search: see `windows_search`. Windows starts them again when they
//! are only closed: nobody may run their file.
//!
//! That takes an administrator, but they have to come back when the island crashes, with nobody
//! there to agree. So the administrator agrees once, to tasks of Windows whose commands never
//! change: for each program, one turns it off, the other brings it back. The guard of the
//! taskbar runs them: it outlives the island. Each sign-in brings them back too, in case the
//! guard was killed or the PC lost power; the island then turns them off again.

use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{ERROR_ACCESS_DENIED, MAX_PATH};
use windows::Win32::Storage::FileSystem::FILE_EXECUTE;
use windows::Win32::System::SystemInformation::GetWindowsDirectoryW;
use windows::Win32::System::Threading::CREATE_NO_WINDOW;

/// A program of Windows that can be turned off.
pub struct Program {
    file: &'static str,
    /// The names of its two tasks.
    off: &'static str,
    back: &'static str,
    /// Turned off by this process, even if Windows is slow to do it.
    asked: AtomicBool,
}

pub static START: Program = Program {
    file: r"Microsoft.Windows.StartMenuExperienceHost_cw5n1h2txyewy\StartMenuExperienceHost.exe",
    off: "Ilot start menu off",
    back: "Ilot start menu back",
    asked: AtomicBool::new(false),
};
pub static SEARCH: Program = Program {
    file: r"MicrosoftWindows.Client.CBS_cw5n1h2txyewy\SearchHost.exe",
    off: "Ilot search off",
    back: "Ilot search back",
    asked: AtomicBool::new(false),
};
const TRUSTED_INSTALLER: &str = "*S-1-5-80-956008885-3418522649-1831038044-1853292631-2271478464";

impl Program {
    fn path(&self) -> Option<PathBuf> {
        let file = windows_folder()?.join("SystemApps").join(self.file);
        // Unquoted in the commands below.
        let plain = !file.to_str()?.contains([' ', '\'', '"', '$', '`']);
        (plain && file.is_file()).then_some(file)
    }

    /// `None` on a Windows without this program.
    pub fn blocked(&self) -> Option<bool> {
        Some(refused(&self.path()?))
    }

    fn run(&self, off: bool) {
        let task = if off { self.off } else { self.back };
        if !tasks(&["/run", "/tn", task]) {
            return crate::log(&format!("{task}: not started"));
        }
        let end = Instant::now() + Duration::from_secs(5);
        while self.blocked() == Some(!off) {
            if Instant::now() > end {
                return crate::log(&format!("{task}: no effect"));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub fn turn_off(&self) {
        if self.blocked() == Some(false) {
            self.asked.store(true, Ordering::Relaxed);
            self.run(true);
        }
    }

    pub fn bring_back(&self) {
        if self.asked.swap(false, Ordering::Relaxed) || self.blocked() == Some(true) {
            self.run(false);
        }
    }
}

fn windows_folder() -> Option<PathBuf> {
    let mut path = [0; MAX_PATH as usize];
    let len = unsafe { GetWindowsDirectoryW(Some(&mut path)) } as usize;
    Some(String::from_utf16(path.get(..len)?).ok()?.into())
}

/// Nobody may run this program.
fn refused(program: &Path) -> bool {
    let open = std::fs::OpenOptions::new()
        .access_mode(FILE_EXECUTE.0)
        .open(program);
    open.is_err_and(|e| e.raw_os_error() == Some(ERROR_ACCESS_DENIED.0 as i32))
}

/// Those this Windows has, with their file.
fn programs() -> impl Iterator<Item = (&'static Program, PathBuf)> {
    [&START, &SEARCH]
        .into_iter()
        .filter_map(|p| Some((p, p.path()?)))
}

fn tasks(arguments: &[&str]) -> bool {
    let Some(folder) = windows_folder() else {
        return false;
    };
    let done = Command::new(folder.join(r"System32\schtasks.exe"))
        .args(arguments)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW.0)
        .status();
    done.is_ok_and(|s| s.success())
}

fn allowed() -> bool {
    programs().all(|(p, _)| [p.off, p.back].iter().all(|t| tasks(&["/query", "/tn", t])))
}

/// The last command of each list is the one `blocked` sees: all is done by then, except closing
/// the program. By identifier: the names of the groups are translated.
fn commands(file: &str) -> [Vec<(&'static str, String)>; 2] {
    let exe = file.rsplit('\\').next().unwrap_or(file);
    [
        vec![
            ("takeown.exe", format!("/a /f {file}")),
            (
                "icacls.exe",
                format!("{file} /grant *S-1-5-32-544:F /deny *S-1-1-0:(X)"),
            ),
            ("taskkill.exe", format!("/f /im {exe}")),
        ],
        vec![
            (
                "icacls.exe",
                format!("{file} /setowner {TRUSTED_INSTALLER}"),
            ),
            (
                "icacls.exe",
                format!("{file} /remove:d *S-1-1-0 /grant:r *S-1-5-32-544:RX"),
            ),
        ],
    ]
}

/// The user may run the tasks, and not change them: they run as Windows itself.
fn script(user: &str) -> String {
    let mut script = format!(
        "$ErrorActionPreference = 'Stop'; $s = New-Object -ComObject Schedule.Service; $s.Connect(); \
         function Add-One($name, $commands, $signin) {{ \
         $t = $s.NewTask(0); $t.Settings.DisallowStartIfOnBatteries = $false; \
         $t.Settings.StopIfGoingOnBatteries = $false; $t.Settings.ExecutionTimeLimit = 'PT1M'; \
         foreach ($c in $commands) {{ $a = $t.Actions.Create(0); \
         $a.Path = [Environment]::SystemDirectory + '\\' + $c[0]; $a.Arguments = $c[1] }}; \
         if ($signin) {{ [void]$t.Triggers.Create(9) }}; \
         [void]$s.GetFolder('\\').RegisterTaskDefinition($name, $t, 6, 'S-1-5-18', $null, 5, \
         'D:P(A;;FA;;;SY)(A;;FA;;;BA)(A;;FRFX;;;{user})') }}"
    );
    for (program, file) in programs() {
        let [off, back] = commands(&file.to_string_lossy()).map(|list| {
            let list = list
                .iter()
                .map(|(exe, args)| format!("@('{exe}','{args}')"));
            list.collect::<Vec<_>>().join(",")
        });
        script += &format!(
            "; Add-One '{}' @({off}) $false; Add-One '{}' @({back}) $true",
            program.off, program.back
        );
    }
    script
}

/// Blocks while Windows asks for the administrator, once for all the programs. Changes nothing
/// yet.
pub fn allow() -> bool {
    let asked = || {
        let user = crate::perf::user_sid().ok()?;
        crate::perf::as_administrator(&script(&user))
            .inspect_err(|e| crate::log(&format!("tasks of Windows: {e}")))
            .ok()
    };
    allowed() || (asked() == Some(true) && allowed())
}

/// The Start menu and the search, when the island ends or crashed.
pub fn bring_all_back() {
    START.bring_back();
    SEARCH.bring_back();
}

/// When the island is uninstalled.
pub fn forget() {
    bring_all_back();
    let names = programs().flat_map(|(p, _)| [p.off, p.back]);
    let there: Vec<_> = names
        .filter(|t| tasks(&["/query", "/tn", t]))
        .map(|t| format!("'{t}'"))
        .collect();
    if !there.is_empty() {
        let script = format!(
            "foreach ($n in {}) {{ Unregister-ScheduledTask -TaskName $n -Confirm:$false }}",
            there.join(", ")
        );
        if let Err(e) = crate::perf::as_administrator(&script) {
            crate::log(&format!("tasks of Windows: {e}"));
        }
    }
}

/// `--probe-windows-start`: only looks.
pub fn probe() {
    crate::log(&format!(
        "start menu of Windows: blocked {:?}, search: {:?}, tasks there {}",
        START.blocked(),
        SEARCH.blocked(),
        allowed()
    ));
}
