//! The state of this PC: load, power, screen, and the active app.

use super::{Row, t, usage};
use crate::panel::Waker;
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::*;
use windows::Win32::System::Power::*;
use windows::Win32::System::SystemInformation::{GlobalMemoryStatusEx, MEMORYSTATUSEX};
use windows::Win32::System::SystemServices::{
    GUID_ACDC_POWER_SOURCE, GUID_BATTERY_PERCENTAGE_REMAINING, GUID_SESSION_DISPLAY_STATUS,
};
use windows::Win32::System::Threading::*;
use windows::Win32::UI::Shell::{QUNS_RUNNING_D3D_FULL_SCREEN, SHQueryUserNotificationState};
use windows::Win32::UI::WindowsAndMessaging::{
    DEVICE_NOTIFY_CALLBACK, GetForegroundWindow, GetWindowThreadProcessId,
};
use windows::core::{PWSTR, Result};

/// Idle and total time of all processors, since the start of the PC.
pub fn processors() -> Option<(u64, u64)> {
    let (mut idle, mut kernel, mut user) = Default::default();
    unsafe { GetSystemTimes(Some(&mut idle), Some(&mut kernel), Some(&mut user)) }.ok()?;
    let ticks = |t: FILETIME| (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64;
    // The time of the kernel already holds the idle one.
    Some((ticks(idle), ticks(kernel) + ticks(user)))
}

/// Used memory, from 0 to 1.
pub fn memory() -> f32 {
    let mut m = MEMORYSTATUSEX {
        dwLength: size_of::<MEMORYSTATUSEX>() as u32,
        ..Default::default()
    };
    let _ = unsafe { GlobalMemoryStatusEx(&mut m) };
    m.dwMemoryLoad.min(100) as f32 / 100.0
}

/// `None` on a PC without a battery.
pub fn battery(fr: bool) -> Option<Row> {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.ok()?;
    // 128 is no battery, and 255 is unknown, for both.
    if s.BatteryFlag >= 128 || s.BatteryLifePercent > 100 {
        return None;
    }
    let plug = if s.ACLineStatus == 1 { "⚡ " } else { "" };
    Some(Row {
        label: t(fr, "Ce PC", "This PC").into(),
        value: format!("{plug}{} %", s.BatteryLifePercent),
        gauge: Some(s.BatteryLifePercent as f32 / 100.0),
    })
}

/// Off the mains, on a PC that has a battery.
pub fn on_battery() -> bool {
    let mut s = SYSTEM_POWER_STATUS::default();
    unsafe { GetSystemPowerStatus(&mut s) }.is_ok() && s.ACLineStatus == 0
}

/// The program of the active window, and whether it is a game. `None` when the PC is locked.
// shortcut: Store apps share the name of the program that hosts them, look inside their window if
// users ask for each
pub fn active_app() -> Option<(String, bool)> {
    let mut id = 0;
    let mut path = [0; 1024];
    let mut n = path.len() as u32;
    unsafe {
        GetWindowThreadProcessId(GetForegroundWindow(), Some(&mut id));
        if id == 0 {
            return None;
        }
        let process = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, id).ok()?;
        let read = QueryFullProcessImageNameW(
            process,
            PROCESS_NAME_WIN32,
            PWSTR(path.as_mut_ptr()),
            &mut n,
        );
        let _ = CloseHandle(process);
        read.ok()?;
    }
    let path = String::from_utf16_lossy(&path[..n as usize]);
    let name = path.rsplit('\\').next().unwrap_or(&path);
    let name = name.strip_suffix(".exe").unwrap_or(name).to_string();
    if ["LockApp", "LogonUI"].contains(&name.as_str()) {
        return None;
    }
    let alone = unsafe { SHQueryUserNotificationState() } == Ok(QUNS_RUNNING_D3D_FULL_SCREEN);
    Some((name, usage::is_game(&path) || alone))
}

struct Heard {
    waker: Waker,
    screen_off: AtomicBool,
    battery: AtomicBool,
}

/// Hears about the screen and the battery until dropped.
pub struct Power {
    heard: &'static Heard,
    registrations: Vec<*mut c_void>,
}

impl Power {
    pub fn watch(waker: Waker) -> Result<Power> {
        // Leaked on purpose: Windows may still be calling when this is dropped.
        let heard = Box::leak(Box::new(Heard {
            waker,
            screen_off: AtomicBool::new(false),
            battery: AtomicBool::new(false),
        }));
        let subscription = Box::leak(Box::new(DEVICE_NOTIFY_SUBSCRIBE_PARAMETERS {
            Callback: Some(on_power),
            Context: (&raw mut *heard).cast(),
        }));
        let recipient = HANDLE((&raw mut *subscription).cast());
        let mut power = Power {
            heard,
            registrations: Vec::new(),
        };
        for setting in [
            &GUID_SESSION_DISPLAY_STATUS,
            &GUID_ACDC_POWER_SOURCE,
            &GUID_BATTERY_PERCENTAGE_REMAINING,
        ] {
            let mut registration = std::ptr::null_mut();
            let flags = DEVICE_NOTIFY_CALLBACK;
            unsafe {
                PowerSettingRegisterNotification(setting, flags, recipient, &mut registration)
                    .ok()?
            };
            power.registrations.push(registration);
        }
        Ok(power)
    }

    pub fn screen_off(&self) -> bool {
        self.heard.screen_off.load(Ordering::Relaxed)
    }

    /// True once after each change.
    pub fn battery_changed(&self) -> bool {
        self.heard.battery.swap(false, Ordering::Relaxed)
    }
}

impl Drop for Power {
    fn drop(&mut self) {
        for r in &self.registrations {
            let _ = unsafe { PowerSettingUnregisterNotification(HPOWERNOTIFY(*r as _)) };
        }
    }
}

unsafe extern "system" fn on_power(context: *const c_void, _: u32, setting: *const c_void) -> u32 {
    // SAFETY: the context is never freed, and Windows gives a setting with this event.
    let heard = unsafe { &*(context as *const Heard) };
    let Some(setting) = (unsafe { (setting as *const POWERBROADCAST_SETTING).as_ref() }) else {
        return 0;
    };
    if setting.PowerSetting == GUID_SESSION_DISPLAY_STATUS {
        // 0 is off, 1 is on, 2 is dimmed.
        heard
            .screen_off
            .store(setting.Data[0] == 0, Ordering::Relaxed);
    } else {
        heard.battery.store(true, Ordering::Relaxed);
    }
    heard.waker.wake();
    0
}
