//! What is asked to servers, and how their replies are read. Only free services without a key:
//! - Open-Meteo for places, weather and air. Free for a non commercial use, under 10 000 requests a
//!   day, with its name and a link next to the data (CC BY 4.0, https://open-meteo.com/en/terms).
//! - Frankfurter for currencies. Free for any use, without quota (https://frankfurter.dev).

use super::time::day_number;
use crate::json::{Json, object};
use crate::net::encode;

/// A city, found once from the name the user typed.
#[derive(Clone, Debug, PartialEq)]
pub struct Place {
    pub name: String,
    pub latitude: f64,
    pub longitude: f64,
    /// IANA name, empty when unknown.
    pub zone: String,
}

impl Place {
    fn new(name: &str, latitude: f64, longitude: f64, zone: &str) -> Option<Place> {
        let known = latitude.abs() <= 90.0 && longitude.abs() <= 180.0;
        known.then(|| Place {
            name: name.chars().take(100).collect(),
            latitude,
            longitude,
            zone: zone.chars().take(100).collect(),
        })
    }

    pub fn write(&self) -> Json {
        object([
            ("name", self.name.as_str().into()),
            ("latitude", Json::Number(self.latitude)),
            ("longitude", Json::Number(self.longitude)),
            ("timezone", self.zone.as_str().into()),
        ])
    }

    /// From our file, or from the server: both use the same names.
    pub fn read(json: &Json) -> Option<Place> {
        Place::new(
            json.str("name")?,
            json.number("latitude")?,
            json.number("longitude")?,
            json.str("timezone").unwrap_or(""),
        )
    }
}

/// "48.85, 2.35" needs no server.
pub fn coordinates(text: &str) -> Option<Place> {
    let (latitude, longitude) = text.split_once([',', ' '])?;
    let part = |p: &str| p.trim().parse::<f64>().ok();
    Place::new(text.trim(), part(latitude)?, part(longitude)?, "")
}

pub fn place_url(city: &str, fr: bool) -> String {
    format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&language={}&format=json",
        encode(city.trim()),
        if fr { "fr" } else { "en" }
    )
}

/// `None` when there is no such place.
pub fn read_place(json: &Json) -> Option<Place> {
    Place::read(json.list("results").first()?)
}

#[derive(Clone, Debug, PartialEq)]
pub struct Weather {
    pub degrees: f64,
    pub code: u32,
    pub day: bool,
    /// Day number, code, highest and lowest.
    pub days: Vec<(i64, u32, f64, f64)>,
    pub hours: Vec<Hour>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hour {
    /// Hours since 1970 there.
    pub at: i64,
    pub degrees: f64,
    /// What it feels like.
    pub feels: Option<f64>,
    pub code: Option<u32>,
    pub day: bool,
}

fn at(place: &Place) -> String {
    format!(
        "latitude={:.3}&longitude={:.3}&timezone=auto",
        place.latitude, place.longitude
    )
}

pub fn weather_url(place: &Place) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?{}&current=temperature_2m,weather_code,is_day\
         &hourly=temperature_2m,apparent_temperature,weather_code,is_day&forecast_hours=26\
         &daily=weather_code,temperature_2m_max,temperature_2m_min&forecast_days=6",
        at(place)
    )
}

pub fn read_weather(json: &Json) -> Option<Weather> {
    let now = json.get("current")?;
    let daily = json.get("daily")?;
    let number = |list: &str, i: usize| match daily.list(list).get(i) {
        Some(Json::Number(n)) => Some(*n),
        _ => None,
    };
    let read_day = |date: &str| {
        let mut parts = date.split('-').map(|p| p.parse::<i64>().ok());
        let (year, month, day) = (parts.next()??, parts.next()??, parts.next()??);
        let valid =
            (1970..3000).contains(&year) && (1..=12).contains(&month) && (1..=31).contains(&day);
        valid.then(|| day_number(year, month, day))
    };
    let day = |(i, date): (usize, &Json)| {
        let Json::String(date) = date else {
            return None;
        };
        Some((
            read_day(date)?,
            number("weather_code", i)? as u32,
            number("temperature_2m_max", i)?,
            number("temperature_2m_min", i)?,
        ))
    };
    let days = daily.list("time").iter().enumerate().take(16);
    // The widget is worth showing without them.
    let hourly = json.get("hourly");
    let list = |name| hourly.map_or(&[][..], |h| h.list(name));
    let hourly = |name, i: usize| match list(name).get(i) {
        Some(Json::Number(n)) if n.is_finite() => Some(*n),
        _ => None,
    };
    let hour = |(i, time): (usize, &Json)| {
        let Json::String(time) = time else {
            return None;
        };
        let (date, time) = time.split_once('T')?;
        let hour = time.split(':').next()?.parse::<i64>().ok()?;
        (0..24).contains(&hour).then_some(Hour {
            at: read_day(date)? * 24 + hour,
            degrees: hourly("temperature_2m", i)?,
            feels: hourly("apparent_temperature", i),
            code: hourly("weather_code", i).map(|c| c as u32),
            day: hourly("is_day", i) != Some(0.0),
        })
    };
    let hours = list("time").iter().enumerate().take(48);
    Some(Weather {
        degrees: now.number("temperature_2m")?,
        code: now.number("weather_code")? as u32,
        day: now.number("is_day") != Some(0.0),
        days: days.filter_map(day).collect(),
        hours: hours.filter_map(hour).collect(),
    })
}

/// Kilometres per hour, and where it comes from, in degrees from the north to the east.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wind {
    pub speed: f64,
    pub gusts: Option<f64>,
    pub from: f64,
}

pub fn wind_url(place: &Place) -> String {
    format!(
        "https://api.open-meteo.com/v1/forecast?{}\
         &current=wind_speed_10m,wind_gusts_10m,wind_direction_10m",
        at(place)
    )
}

pub fn read_wind(json: &Json) -> Option<Wind> {
    let now = json.get("current")?;
    let speed = |key| now.number(key).filter(|v| (0.0..1000.0).contains(v));
    Some(Wind {
        speed: speed("wind_speed_10m")?,
        gusts: speed("wind_gusts_10m"),
        from: now
            .number("wind_direction_10m")
            .filter(|d| d.is_finite())?
            .rem_euclid(360.0),
    })
}

/// "Nord-ouest", for the wind that comes from there.
pub fn wind_name(from: f64, fr: bool) -> &'static str {
    let names = [
        ("Nord", "North"),
        ("Nord-est", "Northeast"),
        ("Est", "East"),
        ("Sud-est", "Southeast"),
        ("Sud", "South"),
        ("Sud-ouest", "Southwest"),
        ("Ouest", "West"),
        ("Nord-ouest", "Northwest"),
    ];
    let name = names[(from / 45.0).round() as usize % 8];
    if fr { name.0 } else { name.1 }
}

/// The picture and the name of a WMO weather code.
pub fn sky_of(code: u32, day: bool, fr: bool) -> (&'static str, &'static str) {
    let (picture, french, english) = match code {
        0 if day => ("☀️", "Ciel clair", "Clear sky"),
        0 => ("🌙", "Ciel clair", "Clear sky"),
        1 => ("🌤️", "Plutôt clair", "Mostly clear"),
        2 => ("⛅", "Nuages épars", "Partly cloudy"),
        3 => ("☁️", "Couvert", "Overcast"),
        45 | 48 => ("🌫️", "Brouillard", "Fog"),
        51..=57 => ("🌦️", "Bruine", "Drizzle"),
        61..=65 => ("🌧️", "Pluie", "Rain"),
        66 | 67 => ("🌧️", "Pluie verglaçante", "Freezing rain"),
        71..=77 => ("🌨️", "Neige", "Snow"),
        80..=82 => ("🌦️", "Averses", "Showers"),
        85 | 86 => ("🌨️", "Averses de neige", "Snow showers"),
        95..=99 => ("⛈️", "Orage", "Thunderstorm"),
        _ => ("", "", ""),
    };
    (picture, if fr { french } else { english })
}

#[derive(Clone, Debug, PartialEq)]
pub struct Air {
    /// European index, 0 is the best.
    pub index: f64,
    /// Name and micrograms in a cubic meter.
    pub parts: Vec<(&'static str, f64)>,
}

pub fn air_url(place: &Place) -> String {
    format!(
        "https://air-quality-api.open-meteo.com/v1/air-quality?{}\
         &current=european_aqi,pm2_5,pm10,ozone,nitrogen_dioxide",
        at(place)
    )
}

pub fn read_air(json: &Json) -> Option<Air> {
    let now = json.get("current")?;
    let parts = [
        ("PM2,5", "pm2_5"),
        ("PM10", "pm10"),
        ("O₃", "ozone"),
        ("NO₂", "nitrogen_dioxide"),
    ];
    Some(Air {
        index: now.number("european_aqi")?,
        parts: parts
            .iter()
            .filter_map(|(name, key)| Some((*name, now.number(key)?)))
            .collect(),
    })
}

pub fn air_name(index: f64, fr: bool) -> &'static str {
    let names = [
        ("Bon", "Good"),
        ("Correct", "Fair"),
        ("Moyen", "Moderate"),
        ("Mauvais", "Poor"),
        ("Très mauvais", "Very poor"),
        ("Extrêmement mauvais", "Extremely poor"),
    ];
    let name = names[((index / 20.0) as usize).min(5)];
    if fr { name.0 } else { name.1 }
}

/// "100 EUR USD", "EUR/USD" or "100 eur en usd": the amount and the two currencies.
pub fn currencies(text: &str) -> Option<(f64, String, String)> {
    let mut amount = 1.0;
    let mut codes = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || "/=>:".contains(c)) {
        if let Ok(n) = word.replace(',', ".").parse::<f64>() {
            amount = n;
        } else if word.len() == 3 && word.bytes().all(|b| b.is_ascii_alphabetic()) {
            codes.push(word.to_uppercase());
        }
    }
    let valid = codes.len() == 2 && (0.0..1e12).contains(&amount);
    let to = codes.pop()?;
    valid.then_some((amount, codes.pop()?, to))
}

/// The codes come from `currencies`, thus are three letters.
pub fn rate_url(from: &str, to: &str) -> String {
    format!("https://api.frankfurter.dev/v2/rates?base={from}&quotes={to}")
}

/// The rate, and its date as year-month-day.
pub fn read_rate(json: &Json, to: &str) -> Option<(f64, String)> {
    let Json::Array(rates) = json else {
        return None;
    };
    let rate = rates.iter().find(|r| r.str("quote") == Some(to))?;
    let value = rate.number("rate")?;
    let date = rate.str("date")?.chars().take(10).collect();
    (value.is_finite() && value > 0.0).then_some((value, date))
}

/// Two decimals, or four figures for less than one.
pub fn cents(amount: f64) -> f64 {
    let decimals = if amount.abs() >= 1.0 || amount == 0.0 {
        2
    } else {
        3 - amount.abs().log10().floor().max(-15.0) as i32
    };
    let scale = 10f64.powi(decimals);
    (amount * scale).round() / scale
}

/// The name of the machine in an address typed in any form.
pub fn host(text: &str) -> &str {
    let text = text.trim();
    let text = text.split_once("://").map_or(text, |t| t.1);
    let text = text.split(['/', '?', '#']).next().unwrap_or("");
    let text = text.rsplit('@').next().unwrap_or("");
    text.split(':').next().unwrap_or("")
}

/// An address typed without "https://" is still one. `None` for other kinds, such as a file.
pub fn site_url(text: &str) -> Option<String> {
    let text = text.trim();
    let lower = text.to_ascii_lowercase();
    let url = if lower.starts_with("https://") || lower.starts_with("http://") {
        text.to_string()
    } else if text.contains("://") {
        return None;
    } else {
        format!("https://{text}")
    };
    let strange = url.contains(|c: char| c.is_whitespace() || c.is_control());
    let named = host(&url).contains('.') || host(&url).eq_ignore_ascii_case("localhost");
    (!strange && url.len() < 2000 && named).then_some(url)
}

/// Mean gap between two replies in a row, and percents without one.
pub fn steadiness(pings: &[Option<u32>]) -> (u32, usize) {
    let times: Vec<u32> = pings.iter().flatten().copied().collect();
    let gaps: u64 = times.windows(2).map(|w| w[0].abs_diff(w[1]) as u64).sum();
    let jitter = gaps as f64 / (times.len().max(2) - 1) as f64;
    let lost = (pings.len() - times.len()) * 100 / pings.len().max(1);
    (jitter.round() as u32, lost)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pings_are_summed_up() {
        assert_eq!(steadiness(&[]), (0, 0));
        assert_eq!(steadiness(&[None]), (0, 100));
        assert_eq!(steadiness(&[Some(5), Some(9), None, Some(7)]), (3, 25));
    }
    use crate::json::parse_json;

    fn json(text: &str) -> Json {
        parse_json(text.as_bytes()).unwrap()
    }

    const PARIS: &str = r#"{"results":[{"id":1,"name":"Paris","latitude":48.85341,
        "longitude":2.3488,"timezone":"Europe/Paris","country":"France"}]}"#;

    #[test]
    fn places() {
        let paris = read_place(&json(PARIS)).unwrap();
        assert_eq!((&*paris.name, &*paris.zone), ("Paris", "Europe/Paris"));
        assert_eq!(Place::read(&paris.write()), Some(paris));
        assert_eq!(read_place(&json(r#"{"generationtime_ms":0.5}"#)), None);
        let far = r#"{"results":[{"name":"x","latitude":1e9,"longitude":2}]}"#;
        assert_eq!(read_place(&json(far)), None);
        assert_eq!(coordinates("48.85, 2.35").unwrap().longitude, 2.35);
        for text in ["Paris", "Paris, France", "48.85", "91, 0", "nan, nan", ""] {
            assert_eq!(coordinates(text), None, "{text}");
        }
        assert!(place_url(" Saint-Étienne&x", true).contains("name=Saint-%C3%89tienne%26x&"));
    }

    // A real reply, shortened.
    #[test]
    fn weather() {
        let reply = json(
            r#"{"latitude":48.85,"current":{"time":"2026-12-28T16:15","temperature_2m":11.9,
            "weather_code":61,"is_day":1},"daily":{"time":["2026-12-28","2026-12-29","x"],
            "weather_code":[61,80,1],"temperature_2m_max":[12.2,10.5,1],
            "temperature_2m_min":[9.1,null,1]}}"#,
        );
        let weather = read_weather(&reply).unwrap();
        assert_eq!(
            (weather.degrees, weather.code, weather.day),
            (11.9, 61, true)
        );
        assert_eq!(weather.days, [(20_815, 61, 12.2, 9.1)]);
        assert!(weather.hours.is_empty(), "the rest shows without them");
        let hours = json(
            r#"{"current":{"temperature_2m":1,"weather_code":0},"daily":{},"hourly":{"time":
            ["2026-12-28T16:00","2026-12-28T25:00","2026-12-28","2026-12-28T19:00"],
            "temperature_2m":[7.7,8,8,-1.5],"weather_code":[61,1,1],"is_day":[1,1,1,0],
            "apparent_temperature":[5.2]}}"#,
        );
        let hours = read_weather(&hours).unwrap().hours;
        let first = Hour {
            at: 20_815 * 24 + 16,
            degrees: 7.7,
            feels: Some(5.2),
            code: Some(61),
            day: true,
        };
        let last = Hour {
            at: 20_815 * 24 + 19,
            degrees: -1.5,
            feels: None,
            code: None,
            day: false,
        };
        assert_eq!(hours, [first, last]);
        assert_eq!(sky_of(61, true, true).1, "Pluie");
        assert_eq!(read_weather(&json(r#"{"error":true}"#)), None);
    }

    #[test]
    fn air() {
        let reply = json(r#"{"current":{"european_aqi":37,"pm2_5":6.1,"pm10":null,"ozone":59}}"#);
        let air = read_air(&reply).unwrap();
        assert_eq!(air.parts, [("PM2,5", 6.1), ("O₃", 59.0)]);
        assert_eq!(air_name(air.index, false), "Fair");
        assert_eq!(air_name(-5.0, false), "Good");
        assert_eq!(air_name(1e9, false), "Extremely poor");
    }

    #[test]
    fn wind() {
        let reply = json(
            r#"{"current":{"wind_speed_10m":23.4,"wind_gusts_10m":null,
            "wind_direction_10m":338}}"#,
        );
        let wind = read_wind(&reply).unwrap();
        assert_eq!((wind.speed, wind.gusts), (23.4, None));
        assert_eq!(wind_name(wind.from, false), "North");
        assert_eq!(wind_name(225.0, true), "Sud-ouest");
        assert_eq!(
            read_wind(&json(r#"{"current":{"wind_speed_10m":-3}}"#)),
            None
        );
    }

    #[test]
    fn currency() {
        let read = |amount, from: &str, to: &str| Some((amount, from.into(), to.into()));
        assert_eq!(currencies("100 EUR USD"), read(100.0, "EUR", "USD"));
        assert_eq!(currencies("eur/jpy"), read(1.0, "EUR", "JPY"));
        assert_eq!(currencies("12,5 eur en usd"), read(12.5, "EUR", "USD"));
        for text in ["", "EUR", "100", "EUR USD GBP", "-5 EUR USD", "nan EUR"] {
            assert_eq!(currencies(text), None, "{text}");
        }
        let reply = json(r#"[{"date":"2026-12-28","base":"EUR","quote":"USD","rate":1.0693}]"#);
        assert_eq!(
            read_rate(&reply, "USD"),
            Some((1.0693, "2026-12-28".into()))
        );
        assert_eq!(read_rate(&reply, "GBP"), None);
        assert_eq!(read_rate(&json("{}"), "USD"), None);
        assert_eq!(cents(106.9349), 106.93);
        assert_eq!(cents(0.005_678_9), 0.005_679);
        assert_eq!(cents(0.0), 0.0);
    }

    #[test]
    fn addresses() {
        assert_eq!(host("https://me@example.com:8080/a?b"), "example.com");
        assert_eq!(host(" 1.1.1.1 "), "1.1.1.1");
        assert_eq!(
            site_url("example.com/a").as_deref(),
            Some("https://example.com/a")
        );
        assert_eq!(site_url("HTTP://a.b").as_deref(), Some("HTTP://a.b"));
        assert_eq!(
            site_url("http://localhost:3000").as_deref(),
            Some("http://localhost:3000")
        );
        for text in ["", "file:///c:/x", "a b.com", "hello"] {
            assert_eq!(site_url(text), None, "{text}");
        }
    }
}
