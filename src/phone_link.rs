//! Keeps the phone apps of Windows closed (Phone Link and Cross Device, about 40 MB), which run
//! even with their automatic start turned off. Nothing of Windows is changed, so they work again
//! by themselves as soon as the island ends, for any reason.

use std::sync::mpsc::{RecvTimeoutError, Sender, channel};
use std::time::Duration;
use windows::Win32::Foundation::CloseHandle;
use windows::Win32::System::Diagnostics::ToolHelp::*;
use windows::Win32::System::Threading::*;

const PROGRAMS: [&str; 3] = [
    "PhoneExperienceHost.exe",
    "CrossDeviceService.exe",
    "CrossDeviceResume.exe",
];
/// Windows tells only administrators that a program starts. A look takes a few milliseconds.
const EVERY: Duration = Duration::from_secs(60);

/// Closes them while it lives.
pub struct PhoneLink {
    _stop: Sender<()>,
}

impl PhoneLink {
    pub fn close() -> PhoneLink {
        let (stop, stopped) = channel::<()>();
        std::thread::spawn(move || {
            loop {
                close_all();
                if stopped.recv_timeout(EVERY) != Err(RecvTimeoutError::Timeout) {
                    return;
                }
            }
        });
        PhoneLink { _stop: stop }
    }
}

fn close_all() {
    unsafe {
        let Ok(all) = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0) else {
            return;
        };
        let mut entry = PROCESSENTRY32W {
            dwSize: size_of::<PROCESSENTRY32W>() as u32,
            ..Default::default()
        };
        let mut more = Process32FirstW(all, &mut entry);
        while more.is_ok() {
            let len = entry.szExeFile.iter().position(|c| *c == 0).unwrap_or(0);
            let name = String::from_utf16_lossy(&entry.szExeFile[..len]);
            if PROGRAMS.iter().any(|p| p.eq_ignore_ascii_case(&name))
                // Those of another user are refused here.
                && let Ok(process) = OpenProcess(PROCESS_TERMINATE, false, entry.th32ProcessID)
            {
                let _ = TerminateProcess(process, 0);
                let _ = CloseHandle(process);
            }
            more = Process32NextW(all, &mut entry);
        }
        let _ = CloseHandle(all);
    }
}
