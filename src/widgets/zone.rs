//! Time zones from the tables of Windows: nothing is asked to a server.

use super::typed::fold;
use windows::Win32::Globalization::*;
use windows::Win32::System::Registry::*;
use windows::Win32::System::Time::{DYNAMIC_TIME_ZONE_INFORMATION, EnumDynamicTimeZoneInformation};
use windows::core::{HSTRING, PCSTR, PCWSTR, PWSTR, w};

/// The IANA name of the zone of a city, such as "Asia/Tokyo". Knows the cities that have their own
/// zone, and those that Windows names in the language of the user.
pub fn find(city: &str) -> Option<String> {
    let city = fold(city);
    let mut found = None;
    let mut status = UErrorCode(0);
    // SAFETY: the list is closed once, and each name is copied before the next call.
    unsafe {
        let any = UCAL_ZONE_TYPE_ANY;
        let names =
            ucal_openTimeZoneIDEnumeration(any, PCSTR::null(), std::ptr::null(), &mut status);
        while found.is_none() && !names.is_null() && status.0 <= 0 {
            let mut length = 0;
            let name = uenum_unext(names, &mut length, &mut status);
            if name.is_null() {
                break;
            }
            let units = std::slice::from_raw_parts(name, length.max(0) as usize);
            let name = String::from_utf16_lossy(units);
            let last = name.rsplit('/').next().unwrap_or_default();
            if name.contains('/') && !name.starts_with("Etc/") && fold(last) == city {
                found = Some(name);
            }
        }
        if !names.is_null() {
            uenum_close(names);
        }
    }
    found.or_else(|| find_in_windows(&city))
}

fn find_in_windows(city: &str) -> Option<String> {
    for i in 0.. {
        let mut zone = DYNAMIC_TIME_ZONE_INFORMATION::default();
        if unsafe { EnumDynamicTimeZoneInformation(i, &mut zone) } != 0 {
            return None;
        }
        let key = &zone.TimeZoneKeyName;
        let end = key.iter().position(|c| *c == 0).unwrap_or(key.len());
        let key = String::from_utf16_lossy(&key[..end]);
        // "(UTC+01:00) Bruxelles, Copenhague, Madrid, Paris"
        let name = display_name(&key).unwrap_or_default();
        let cities = name.split_once(')').map_or("", |n| n.1);
        if cities.split(',').any(|c| fold(c) == city) {
            let key: Vec<u16> = key.encode_utf16().collect();
            let mut id = [0u16; 128];
            let mut status = UErrorCode(0);
            let n = unsafe {
                ucal_getTimeZoneIDForWindowsID(
                    key.as_ptr(),
                    key.len() as i32,
                    PCSTR::null(),
                    id.as_mut_ptr(),
                    id.len() as i32,
                    &mut status,
                )
            };
            let id = id.get(..n.max(0) as usize)?;
            return (status.0 <= 0 && n > 0).then(|| String::from_utf16_lossy(id));
        }
    }
    None
}

fn display_name(key: &str) -> Option<String> {
    let path = format!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\Time Zones\\{key}");
    let mut opened = HKEY::default();
    let mut text = [0u16; 256];
    let read = unsafe {
        let path = HSTRING::from(path);
        RegOpenKeyExW(HKEY_LOCAL_MACHINE, &path, None, KEY_READ, &mut opened)
            .ok()
            .ok()?;
        let read = RegLoadMUIStringW(
            opened,
            w!("MUI_Display"),
            Some(PWSTR(text.as_mut_ptr())),
            size_of_val(&text) as u32,
            None,
            0,
            PCWSTR::null(),
        );
        let _ = RegCloseKey(opened);
        read
    };
    read.ok().ok()?;
    let end = text.iter().position(|c| *c == 0)?;
    Some(String::from_utf16_lossy(&text[..end]))
}

/// Seconds to add to UTC in a zone, at a time in seconds from 1970.
pub fn offset(zone: &str, now: f64) -> Option<f64> {
    let zone: Vec<u16> = zone.encode_utf16().collect();
    let mut status = UErrorCode(0);
    // SAFETY: the calendar is used between its opening and its close.
    unsafe {
        let calendar = ucal_open(
            zone.as_ptr(),
            zone.len() as i32,
            PCSTR::null(),
            UCAL_GREGORIAN,
            &mut status,
        );
        if calendar.is_null() {
            return None;
        }
        ucal_setMillis(calendar, now * 1000.0, &mut status);
        let part = |field, status: &mut _| ucal_get(calendar as _, field, status) as f64;
        let ms = part(UCAL_ZONE_OFFSET, &mut status) + part(UCAL_DST_OFFSET, &mut status);
        ucal_close(calendar);
        (status.0 <= 0).then_some(ms / 1000.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_change_their_hour_when_they_do() {
        // 15 January, then 15 July of 2026.
        let hours = |city: &str| {
            let zone = find(city).unwrap();
            [1_768_478_400.0, 1_784_116_800.0].map(|t| offset(&zone, t).unwrap() / 3600.0)
        };
        assert_eq!(hours("Tokyo"), [9.0, 9.0]);
        assert_eq!(hours("New York"), [-5.0, -4.0]);
        assert_eq!(hours("Sydney"), [11.0, 10.0]);
        assert_eq!(hours("London"), [0.0, 1.0]);
    }
}
