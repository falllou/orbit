//! Sun and moon, computed here: nothing is asked to a server.

/// Seconds from 1970, UTC.
pub type Seconds = f64;

const DAY: f64 = 86_400.0;

/// Days from noon UTC of 1 January 2000.
fn since_2000(t: Seconds) -> f64 {
    t / DAY - 10_957.5
}

/// Longitude along the path of the sun, in degrees.
fn sun_longitude(days: f64) -> f64 {
    let anomaly = (357.5291 + 0.985_600_28 * days).to_radians();
    let center =
        1.9148 * anomaly.sin() + 0.02 * (2.0 * anomaly).sin() + 0.0003 * (3.0 * anomaly).sin();
    // From the equinox of the date, which moves too.
    357.5291 + 0.985_647_36 * days + center + 102.9372 + 180.0
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Sun {
    Day { rise: Seconds, set: Seconds },
    AlwaysUp,
    AlwaysDown,
}

/// The sunrise equation, right within a minute or two away from the poles. `noon` is 12:00 of the
/// wanted day, in the local time of the place.
pub fn sun(noon: Seconds, latitude: f64, longitude: f64) -> Sun {
    let west = -longitude / 360.0;
    // The transit of the sun nearest to that noon.
    let cycle = (since_2000(noon) - 0.0009 - west).round();
    let days = cycle + 0.0009 + west;
    let path = sun_longitude(days).to_radians();
    let anomaly = (357.5291 + 0.985_600_28 * days).to_radians();
    let transit = days + 0.0053 * anomaly.sin() - 0.0069 * (2.0 * path).sin();
    let declination = (path.sin() * 23.4397f64.to_radians().sin()).asin();
    let latitude = latitude.to_radians();
    // The edge of the disc shows while its center is 0.833 degree under the horizon.
    let angle = ((-0.833f64).to_radians().sin() - latitude.sin() * declination.sin())
        / (latitude.cos() * declination.cos());
    if angle < -1.0 {
        return Sun::AlwaysUp;
    }
    if angle > 1.0 {
        return Sun::AlwaysDown;
    }
    let half = angle.acos() / std::f64::consts::TAU;
    let time = |days: f64| (days + 10_957.5) * DAY;
    Sun::Day {
        rise: time(transit - half),
        set: time(transit + half),
    }
}

/// Where on Earth the sun is right overhead: latitude and longitude, in degrees.
pub fn overhead(t: Seconds) -> (f64, f64) {
    let days = since_2000(t);
    let path = sun_longitude(days).to_radians();
    let tilt = 23.4397f64.to_radians();
    let east = (tilt.cos() * path.sin()).atan2(path.cos()).to_degrees();
    // How far the Earth has turned.
    let turned = 280.460_618 + 360.985_647_366 * days;
    let longitude = (east - turned + 180.0).rem_euclid(360.0) - 180.0;
    ((tilt.sin() * path.sin()).asin().to_degrees(), longitude)
}

/// Degrees from the horizon to the sun, under zero at night.
pub fn sun_height(t: Seconds, latitude: f64, longitude: f64) -> f64 {
    let (sun_latitude, sun_longitude) = overhead(t);
    let (a, b) = (latitude.to_radians(), sun_latitude.to_radians());
    let away = (longitude - sun_longitude).to_radians();
    (a.sin() * b.sin() + a.cos() * b.cos() * away.cos())
        .asin()
        .to_degrees()
}

/// The next time the moon is at this phase.
pub fn next_moon(now: Seconds, phase: f64) -> Seconds {
    const MONTH: f64 = 29.530_59 * DAY;
    let mut t = now + (phase - moon(now)).rem_euclid(1.0) * MONTH;
    for _ in 0..4 {
        t += ((phase - moon(t) + 0.5).rem_euclid(1.0) - 0.5) * MONTH;
    }
    // Corrected to just before now: it was this one that ended.
    if t < now {
        next_moon(now + DAY, phase)
    } else {
        t
    }
}

/// How far the moon is in its cycle: 0 new, 0.25 first quarter, 0.5 full, 0.75 last quarter.
pub fn moon(t: Seconds) -> f64 {
    let d = since_2000(t);
    let sin = |degrees: f64| degrees.to_radians().sin();
    // The largest terms of the motion of the moon, right within half a degree: one hour.
    let anomaly = 134.963 + 13.064993 * d;
    let sun_anomaly = 357.529 + 0.985_600_28 * d;
    let away = 297.850 + 12.190749 * d;
    let from_node = 93.272 + 13.229350 * d;
    let moon = 218.316
        + 13.176396 * d
        + 6.289 * sin(anomaly)
        + 1.274 * sin(2.0 * away - anomaly)
        + 0.658 * sin(2.0 * away)
        + 0.214 * sin(2.0 * anomaly)
        - 0.186 * sin(sun_anomaly)
        - 0.114 * sin(2.0 * from_node);
    (moon - sun_longitude(d)).rem_euclid(360.0) / 360.0
}

/// The phase to draw, by whole percents: nothing to draw again in between. From the south, the moon
/// fills from the left.
pub fn moon_seen(phase: f64, south: bool) -> f32 {
    let seen = if south { 1.0 - phase } else { phase };
    (seen * 100.0).round() as f32 / 100.0
}

/// Lit part of the disc, from 0 to 1.
pub fn lit(phase: f64) -> f64 {
    (1.0 - (phase * std::f64::consts::TAU).cos()) / 2.0
}

pub fn phase_name(phase: f64, fr: bool) -> &'static str {
    let names = [
        ("Nouvelle lune", "New moon"),
        ("Premier croissant", "Waxing crescent"),
        ("Premier quartier", "First quarter"),
        ("Gibbeuse croissante", "Waxing gibbous"),
        ("Pleine lune", "Full moon"),
        ("Gibbeuse décroissante", "Waning gibbous"),
        ("Dernier quartier", "Last quarter"),
        ("Dernier croissant", "Waning crescent"),
    ];
    // The four main phases last about two days, the others the time between them.
    let near = (phase * 4.0).round();
    let i = if (phase * 4.0 - near).abs() < 0.14 {
        near as usize * 2 % 8
    } else {
        (phase * 4.0) as usize * 2 % 8 + 1
    };
    if fr { names[i].0 } else { names[i].1 }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Seconds of a UTC date in 2026, by its day of the year.
    fn t(day: u32, hour: f64) -> Seconds {
        1_767_225_600.0 + (day as f64 - 1.0) * DAY + hour * 3600.0
    }

    #[test]
    fn sun_in_paris() {
        // 21 June: up at 03:47, down at 19:58, UTC. 21 December: 07:41 and 15:56.
        for (day, rise, set) in [
            (172, 3.0 + 47.0 / 60.0, 19.0 + 58.0 / 60.0),
            (355, 7.0 + 41.0 / 60.0, 15.0 + 56.0 / 60.0),
        ] {
            let Sun::Day { rise: r, set: s } = sun(t(day, 11.0), 48.8566, 2.3522) else {
                panic!()
            };
            assert!(
                (r - t(day, rise)).abs() < 180.0,
                "{}",
                (r - t(day, 0.0)) / 3600.0
            );
            assert!(
                (s - t(day, set)).abs() < 180.0,
                "{}",
                (s - t(day, 0.0)) / 3600.0
            );
        }
    }

    #[test]
    fn sun_far_from_greenwich_and_near_the_pole() {
        // Auckland, noon of 21 June is 00:00 UTC: the sunrise is on the 20th in UTC, at 19:33.
        let Sun::Day { rise, .. } = sun(t(172, 0.0), -36.85, 174.76) else {
            panic!()
        };
        assert!((rise - t(171, 19.55)).abs() < 300.0);
        assert_eq!(sun(t(172, 11.0), 78.2, 15.6), Sun::AlwaysUp);
        assert_eq!(sun(t(355, 11.0), 78.2, 15.6), Sun::AlwaysDown);
    }

    #[test]
    fn sun_in_the_southern_summer() {
        // Sydney, 21 December: 05:41 and 20:05 there, 11 hours ahead of UTC. Cape Town: 05:32 and
        // 19:57, 2 hours ahead.
        for (latitude, longitude, noon, rise, set) in [
            (-33.87, 151.21, t(355, 1.0), t(354, 18.68), t(355, 9.08)),
            (-33.92, 18.42, t(355, 10.0), t(355, 3.53), t(355, 17.95)),
        ] {
            let Sun::Day { rise: r, set: s } = sun(noon, latitude, longitude) else {
                panic!()
            };
            assert!((r - rise).abs() < 180.0, "{}", r - rise);
            assert!((s - set).abs() < 180.0, "{}", s - set);
        }
    }

    #[test]
    fn moon_at_its_phases() {
        // Published for January and December of 2026, in UTC.
        for (day, hour, phase) in [
            (3, 10.05, 0.5),
            (10, 15.8, 0.75),
            (18, 19.87, 1.0),
            (26, 4.78, 0.25),
            (358, 1.47, 0.5),
            (364, 18.98, 0.75),
        ] {
            let away = (moon(t(day, hour)) - phase + 0.5).rem_euclid(1.0) - 0.5;
            assert!(away.abs() < 0.004, "{day}: {away}");
        }
        // A first quarter is lit on the right, or on the left for those in the south.
        assert_eq!(
            (moon_seen(0.251, false), moon_seen(0.251, true)),
            (0.25, 0.75)
        );
    }

    #[test]
    fn moon_at_the_eclipses_of_2026() {
        // Total of the moon on 3 March at 11:38, of the sun on 12 August at 17:37.
        assert!((moon(t(62, 11.63)) - 0.5).abs() < 0.004);
        let new = moon(t(224, 17.61));
        assert!(!(0.004..0.996).contains(&new), "{new}");
        assert!(lit(0.5) > 0.999 && lit(0.0) < 0.001);
    }

    #[test]
    fn the_sun_over_the_day() {
        // Solstice of June: over the tropic, and over Greenwich two minutes after noon.
        let (latitude, longitude) = overhead(t(172, 12.0));
        assert!((latitude - 23.44).abs() < 0.05, "{latitude}");
        assert!((longitude - 0.45).abs() < 0.3, "{longitude}");
        let Sun::Day { rise, set } = sun(t(80, 11.0), 48.8566, 2.3522) else {
            panic!()
        };
        for edge in [rise, set] {
            let height = sun_height(edge, 48.8566, 2.3522);
            assert!((height + 0.833).abs() < 0.3, "{height}");
        }
        assert!(sun_height(t(355, 11.0), 78.2, 15.6) < 0.0);
    }

    #[test]
    fn moons_to_come() {
        // Full on 3 March 2026 at 11:38, new on 12 August at 17:37.
        assert!((next_moon(t(45, 0.0), 0.5) - t(62, 11.63)).abs() < 3.0 * 3600.0);
        assert!((next_moon(t(200, 0.0), 0.0) - t(224, 17.61)).abs() < 3.0 * 3600.0);
        for i in 0..60 {
            let now = t(1 + i, 5.0);
            let next = next_moon(now, 0.5) - now;
            assert!((0.0..31.0 * DAY).contains(&next), "{i}: {}", next / DAY);
        }
    }

    #[test]
    fn names_of_phases() {
        for (phase, name) in [
            (0.0, "New moon"),
            (0.99, "New moon"),
            (0.1, "Waxing crescent"),
            (0.25, "First quarter"),
            (0.4, "Waxing gibbous"),
            (0.5, "Full moon"),
            (0.6, "Waning gibbous"),
            (0.75, "Last quarter"),
            (0.9, "Waning crescent"),
        ] {
            assert_eq!(phase_name(phase, false), name);
        }
    }
}
