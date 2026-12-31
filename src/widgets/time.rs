//! Dates, without a library. Local times are seconds from 1970 on the clock of the place.

pub const DAY: f64 = 86_400.0;

/// Days from 1970 of a date of the Gregorian calendar.
pub fn day_number(year: i64, month: i64, day: i64) -> i64 {
    // The year starts in March, so that the leap day comes last.
    let year = year - (month <= 2) as i64;
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * ((month + 9) % 12) + 2) / 5 + day - 1;
    era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468
}

/// Year, month and day of a number of days from 1970.
pub fn date(number: i64) -> (i64, i64, i64) {
    let number = number + 719_468;
    let era = number.div_euclid(146_097);
    let of_era = number.rem_euclid(146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let month = if month < 10 { month + 3 } else { month - 9 };
    (year + era * 400 + (month <= 2) as i64, month, day)
}

/// Of the month of this day: the column of its first day, in a week that starts on `monday` or on
/// Sunday, and how many days it has.
pub fn month(today: i64, monday: bool) -> (usize, usize) {
    let (year, month, _) = date(today);
    let first = day_number(year, month, 1);
    let next = day_number(year + month / 12, month % 12 + 1, 1);
    // 1970 started on a Thursday.
    let column = (first + if monday { 3 } else { 4 }).rem_euclid(7);
    (column as usize, (next - first) as usize)
}

/// Hours and minutes of a local time.
pub fn hm(local: f64) -> (u32, u32) {
    let minutes = (local.rem_euclid(DAY) / 60.0) as u32;
    (minutes / 60, minutes % 60)
}

pub fn clock(local: f64) -> String {
    let (h, m) = hm(local);
    format!("{h:02}:{m:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_both_ways() {
        for (d, n) in [
            ((1970, 1, 1), 0),
            ((2000, 2, 29), 11_016),
            ((2026, 12, 28), 20_815),
            ((1969, 12, 31), -1),
        ] {
            assert_eq!(day_number(d.0, d.1, d.2), n);
            assert_eq!(date(n), d);
        }
        for n in (-200_000..200_000).step_by(17) {
            let (y, m, d) = date(n);
            assert_eq!(day_number(y, m, d), n);
        }
    }

    #[test]
    fn months() {
        let of = |y, m, d, monday| month(day_number(y, m, d), monday);
        assert_eq!(of(2026, 12, 31, true), (1, 31), "a Tuesday");
        assert_eq!(of(2026, 12, 1, false), (2, 31));
        assert_eq!(of(2026, 2, 28, true), (6, 28), "a Sunday");
        assert_eq!(of(2026, 2, 1, false), (0, 28));
        assert_eq!(of(2028, 2, 10, true), (1, 29));
    }

    #[test]
    fn hours() {
        assert_eq!(clock(20_815.0 * DAY + 59_999.0), "16:39");
        assert_eq!(clock(-60.0), "23:59");
    }
}
