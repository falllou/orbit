//! What users type in widgets, read with tolerance.

use super::time::{date, day_number};

/// Without case, accents and signs, to compare names of cities.
pub fn fold(text: &str) -> String {
    let plain = |c: char| match c {
        'à' | 'á' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'è' | 'é' | 'ê' | 'ë' => 'e',
        'ì' | 'í' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ò' | 'ó' | 'ô' | 'õ' | 'ö' => 'o',
        'ù' | 'ú' | 'û' | 'ü' => 'u',
        '_' | '-' | '’' | '\'' => ' ',
        c => c,
    };
    text.trim().to_lowercase().chars().map(plain).collect()
}

/// Cities of the world clock, separated by commas.
pub fn cities(text: &str) -> Vec<String> {
    let names = text.split([',', ';', '\n']).map(str::trim);
    let names = names.filter(|n| !n.is_empty()).take(12);
    names.map(String::from).collect()
}

/// Seconds of "5" (minutes), "4:30" or "1:00:00".
pub fn duration(text: &str) -> Option<f64> {
    let parts: Vec<u32> = text
        .trim()
        .split(':')
        .map(|p| p.trim().parse().ok().filter(|n| *n < 6000))
        .collect::<Option<_>>()?;
    let seconds = match parts[..] {
        [m] => m * 60,
        [m, s] => m * 60 + s,
        [h, m, s] => h * 3600 + m * 60 + s,
        _ => return None,
    };
    (1..=99 * 3600).contains(&seconds).then_some(seconds as f64)
}

pub fn show_duration(seconds: f64) -> String {
    let s = seconds.max(0.0).ceil() as u64;
    match s / 3600 {
        0 => format!("{}:{:02}", s / 60, s % 60),
        h => format!("{h}:{:02}:{:02}", s / 60 % 60, s % 60),
    }
}

/// Day number and name of "25/12/2027 Noël" or "2027-12-25 Noël". Without a year, the next one
/// from `today`. In English, the month comes first with slashes.
pub fn target(text: &str, today: i64, fr: bool) -> Option<(i64, String)> {
    let text = text.trim();
    let (first, name) = text.split_once(char::is_whitespace).unwrap_or((text, ""));
    let numbers = |sign| -> Option<Vec<i64>> {
        let part = |p: &str| p.parse().ok().filter(|n| (1..=9999).contains(n));
        first.split(sign).map(part).collect()
    };
    let (year, month, day) = match (numbers('-').as_deref(), numbers('/').as_deref()) {
        (Some([y, m, d]), _) => (Some(*y), *m, *d),
        (_, Some([d, m, y])) if fr => (Some(*y), *m, *d),
        (_, Some([m, d, y])) => (Some(*y), *m, *d),
        (_, Some([d, m])) if fr => (None, *m, *d),
        (_, Some([m, d])) => (None, *m, *d),
        _ => return None,
    };
    let valid = |year| {
        let n = (month <= 12).then(|| day_number(year, month, day))?;
        (date(n) == (year, month, day)).then_some(n)
    };
    let number = match year {
        Some(year) => valid(year)?,
        // Up to eight years without a 29 February.
        None => (date(today).0..)
            .take(9)
            .filter_map(valid)
            .find(|n| *n >= today)?,
    };
    Some((number, name.trim().to_string()))
}

/// One task per line, "x " in front of those that are done and "- " of the others.
pub fn tasks(text: &str) -> Vec<(bool, String)> {
    let lines = text.lines().filter(|l| !l.trim().is_empty());
    lines
        .map(|l| match l.strip_prefix("x ") {
            Some(task) => (true, task.to_string()),
            None => (false, l.strip_prefix("- ").unwrap_or(l).to_string()),
        })
        .collect()
}

pub fn write_tasks(tasks: &[(bool, String)]) -> String {
    let line = |(done, task): &(bool, String)| {
        let task = task.replace(['\r', '\n'], " ");
        format!("{} {}\n", if *done { 'x' } else { '-' }, task.trim())
    };
    tasks.iter().map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_compare_without_accents() {
        assert_eq!(fold(" Montréal"), fold("montreal"));
        assert_eq!(fold("New York"), fold("New_York"));
        assert_eq!(cities("Tokyo, New York ,,"), ["Tokyo", "New York"]);
    }

    #[test]
    fn durations() {
        for (text, seconds) in [("5", 300.0), (" 4:30 ", 270.0), ("1:00:00", 3600.0)] {
            assert_eq!(duration(text), Some(seconds));
        }
        for text in [
            "",
            "0",
            "-5",
            "a",
            "1:2:3:4",
            "99999999999",
            "5:",
            "5999:0:0",
        ] {
            assert_eq!(duration(text), None, "{text}");
        }
        assert_eq!(show_duration(269.2), "4:30");
        assert_eq!(show_duration(3600.0), "1:00:00");
        assert_eq!(show_duration(-1.0), "0:00");
    }

    #[test]
    fn dates_to_come() {
        let day = day_number;
        let today = day(2026, 12, 28);
        let read = |text, fr| target(text, today, fr);
        let new_year = Some((day(2027, 1, 2), "Le jour J".to_string()));
        assert_eq!(read("2/1/2027 Le jour J", true), new_year);
        assert_eq!(read(" 1/2 Le jour J ", false), new_year);
        assert_eq!(read("2027-01-02  Le jour J", true), new_year);
        assert_eq!(read("28/12", true), Some((today, String::new())));
        assert_eq!(
            read("27/12", true),
            Some((day(2027, 12, 27), String::new()))
        );
        assert_eq!(read("29/2", true), Some((day(2028, 2, 29), String::new())));
        for text in [
            "",
            "Noël",
            "30/2/2027",
            "30/2",
            "1/13/2027",
            "0/1/2027",
            "1/1/1/1",
            "1/1/-5",
        ] {
            assert_eq!(read(text, true), None, "{text}");
        }
    }

    #[test]
    fn tasks_both_ways() {
        let all = vec![(true, "a".to_string()), (false, "x b".to_string())];
        assert_eq!(tasks(&write_tasks(&all)), all);
        assert_eq!(tasks("plain\n\n"), [(false, "plain".to_string())]);
        assert_eq!(write_tasks(&[(false, " a\r\nb ".into())]), "- a  b\n");
    }
}
