//! Dates without a library. "Local" is what a clock on the wall shows, "UTC" is an instant; both
//! are seconds counted from 1 January 1970.

pub const DAY: i64 = 86_400;

/// Days from 1 January 1970 to a date of the Gregorian calendar.
pub fn days(year: i64, month: i64, day: i64) -> i64 {
    // Years start in March here, so that the leap day comes last.
    let y = if month <= 2 { year - 1 } else { year };
    let era = y.div_euclid(400);
    let year_of_era = y.rem_euclid(400);
    let day_of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year - 719_468
}

/// Year, month and day of a number of days.
pub fn date(days: i64) -> (i64, i64, i64) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let day_of_era = z.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let m = (5 * day_of_year + 2) / 153;
    let month = if m < 10 { m + 3 } else { m - 9 };
    let year = era * 400 + year_of_era + i64::from(month <= 2);
    (year, month, day_of_year - (153 * m + 2) / 5 + 1)
}

pub fn month_length(year: i64, month: i64) -> i64 {
    let (y, m) = if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    };
    days(y, m, 1) - days(year, month, 1)
}

/// 0 is Monday.
pub fn weekday(days: i64) -> i64 {
    (days + 3).rem_euclid(7)
}

/// `offset` gives local minus UTC at an instant. A time that a clock change skips keeps the
/// offset from before the change; one that happens twice is the first.
pub fn to_utc(local: i64, offset: &dyn Fn(i64) -> i64) -> i64 {
    let before = local - offset(local - DAY);
    if before + offset(before) == local {
        return before;
    }
    let after = local - offset(local + DAY);
    if after + offset(after) == local {
        after
    } else {
        before
    }
}

pub fn now() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() as i64)
}

const UNITS_PER_SECOND: i64 = 10_000_000;
/// From 1601, where Windows starts to count, to 1970.
const WINDOWS_EPOCH: i64 = 11_644_473_600;

/// A FILETIME in one number.
pub fn windows_time(utc: i64) -> i64 {
    utc.saturating_add(WINDOWS_EPOCH)
        .saturating_mul(UNITS_PER_SECOND)
}

/// The instant of a FILETIME in one number.
pub fn from_windows_time(time: i64) -> i64 {
    time.div_euclid(UNITS_PER_SECOND) - WINDOWS_EPOCH
}

/// Local minus UTC at an instant, with the time zone Windows is set to now.
#[cfg(windows)]
pub fn offset(utc: i64) -> i64 {
    use windows::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows::Win32::System::Time::*;
    let t = windows_time(utc);
    let utc_file = FILETIME {
        dwLowDateTime: t as u32,
        dwHighDateTime: (t >> 32) as u32,
    };
    let (mut utc_time, mut local_time) = (SYSTEMTIME::default(), SYSTEMTIME::default());
    let mut local_file = FILETIME::default();
    let converted = || -> windows::core::Result<()> {
        unsafe {
            FileTimeToSystemTime(&utc_file, &mut utc_time)?;
            SystemTimeToTzSpecificLocalTimeEx(None, &utc_time, &mut local_time)?;
            SystemTimeToFileTime(&local_time, &mut local_file)
        }
    }();
    if converted.is_err() {
        return 0;
    }
    let local = (local_file.dwHighDateTime as i64) << 32 | local_file.dwLowDateTime as i64;
    // SYSTEMTIME stops at milliseconds, and `t` holds whole seconds: nothing is lost.
    (local - t) / UNITS_PER_SECOND
}

#[cfg(windows)]
pub fn french() -> bool {
    // The low ten bits hold the language; 0x0c is French.
    unsafe { windows::Win32::Globalization::GetUserDefaultUILanguage() & 0x3ff == 0x0c }
}

/// "18:30"
pub fn clock(local: i64) -> String {
    let minutes = local.rem_euclid(DAY) / 60;
    format!("{:02}:{:02}", minutes / 60, minutes % 60)
}

/// "Demain", "lun. 4 janv."
pub fn day_name(day: i64, today: i64, french: bool) -> String {
    let near = match (day - today, french) {
        (-1, true) => "Hier",
        (0, true) => "Aujourd'hui",
        (1, true) => "Demain",
        (-1, false) => "Yesterday",
        (0, false) => "Today",
        (1, false) => "Tomorrow",
        _ => "",
    };
    if !near.is_empty() {
        return near.into();
    }
    let (_, month, date) = date(day);
    let (weekday, month) = (weekday(day) as usize, month as usize - 1);
    if french {
        let days = ["lun.", "mar.", "mer.", "jeu.", "ven.", "sam.", "dim."];
        let months = [
            "janv.", "févr.", "mars", "avr.", "mai", "juin", "juil.", "août", "sept.", "oct.",
            "nov.", "déc.",
        ];
        format!("{} {date} {}", days[weekday], months[month])
    } else {
        let days = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
        let months = [
            "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
        ];
        format!("{} {} {date}", days[weekday], months[month])
    }
}

/// "18:30" today, "Demain 18:30" another day.
pub fn moment(local: i64, now_local: i64, french: bool) -> String {
    let (day, today) = (local.div_euclid(DAY), now_local.div_euclid(DAY));
    if day == today {
        clock(local)
    } else {
        format!("{} {}", day_name(day, today, french), clock(local))
    }
}

#[cfg(test)]
pub mod tests {
    use super::*;

    pub fn at(y: i64, m: i64, d: i64, hour: i64, minute: i64) -> i64 {
        days(y, m, d) * DAY + hour * 3600 + minute * 60
    }

    /// Paris in 2026.
    pub fn paris(utc: i64) -> i64 {
        let summer = at(2026, 3, 29, 1, 0)..at(2026, 10, 25, 1, 0);
        if summer.contains(&utc) { 7200 } else { 3600 }
    }

    #[test]
    fn dates() {
        assert_eq!(days(1970, 1, 1), 0);
        assert_eq!(days(2000, 3, 1), 11_017);
        for d in [-800_000, -1, 0, 58, 59, 60, 11_016, 20_000, 3_000_000] {
            let (y, m, day) = date(d);
            assert_eq!(days(y, m, day), d);
        }
        assert_eq!(date(days(2024, 2, 29)), (2024, 2, 29));
        assert_eq!(month_length(2024, 2), 29);
        assert_eq!(month_length(2100, 2), 28);
        assert_eq!(month_length(2026, 12), 31);
        assert_eq!(weekday(days(2026, 12, 28)), 0);
        assert_eq!(windows_time(0), 116_444_736_000_000_000);
        assert_eq!(from_windows_time(windows_time(-5) + 9), -5);
    }

    #[test]
    fn clock_changes() {
        let utc = |local| to_utc(local, &paris);
        assert_eq!(utc(at(2026, 1, 5, 9, 0)), at(2026, 1, 5, 8, 0));
        assert_eq!(utc(at(2026, 7, 5, 9, 0)), at(2026, 7, 5, 7, 0));
        // 02:30 does not exist: 03:30 on the clock.
        assert_eq!(utc(at(2026, 3, 29, 2, 30)), at(2026, 3, 29, 1, 30));
        assert_eq!(utc(at(2026, 3, 29, 3, 0)), at(2026, 3, 29, 1, 0));
        // 02:30 happens twice.
        assert_eq!(utc(at(2026, 10, 25, 2, 30)), at(2026, 10, 25, 0, 30));
        assert_eq!(utc(at(2026, 10, 25, 3, 0)), at(2026, 10, 25, 2, 0));
    }

    #[test]
    fn names() {
        let now = at(2026, 12, 28, 10, 0);
        assert_eq!(moment(at(2026, 12, 28, 18, 5), now, true), "18:05");
        assert_eq!(moment(at(2026, 12, 29, 9, 0), now, true), "Demain 09:00");
        assert_eq!(
            moment(at(2027, 1, 4, 9, 0), now, true),
            "lun. 4 janv. 09:00"
        );
        assert_eq!(moment(at(2027, 1, 4, 9, 0), now, false), "Mon Jan 4 09:00");
    }
}
