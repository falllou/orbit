//! The globe of the world clock: where the land is, where the cities are, and what is seen of them
//! from far away.
//!
//! `land.bin` was made from Natural Earth and `zones.txt` from the time zone database, both in the
//! public domain.

/// One bit every 3 degrees, from the north west, line after line.
const LAND: &[u8; 900] = include_bytes!("land.bin");
/// A zone, then the latitude and the longitude of its city.
const ZONES: &str = include_str!("zones.txt");

/// Latitude and longitude, in degrees.
pub type Spot = (f32, f32);

/// The city that gives its name to a zone.
pub fn city(zone: &str) -> Option<Spot> {
    let line = ZONES.lines().find_map(|l| l.strip_prefix(zone))?;
    let (latitude, longitude) = line.strip_prefix(' ')?.split_once(' ')?;
    Some((latitude.parse().ok()?, longitude.parse().ok()?))
}

fn is_land((latitude, longitude): Spot) -> bool {
    let line = ((90.0 - latitude) / 3.0).clamp(0.0, 59.0) as usize;
    let column = ((longitude + 180.0).rem_euclid(360.0) / 3.0) as usize % 120;
    let bit = line * 120 + column;
    LAND[bit / 8] >> (bit % 8) & 1 == 1
}

/// The land as dots that are as far from each other everywhere.
pub fn land() -> impl Iterator<Item = Spot> {
    const STEP: f32 = 4.5;
    (0..40).flat_map(|line| {
        let latitude = 87.75 - line as f32 * STEP;
        let count = (360.0 / STEP * latitude.to_radians().cos())
            .round()
            .max(1.0);
        let dot = move |i| (latitude, -180.0 + 360.0 * (i as f32 + 0.5) / count);
        (0..count as usize).map(dot).filter(|s| is_land(*s))
    })
}

fn vector((latitude, longitude): Spot) -> [f32; 3] {
    let (latitude, longitude) = (latitude.to_radians(), longitude.to_radians());
    let round = latitude.cos();
    [
        round * longitude.sin(),
        latitude.sin(),
        round * longitude.cos(),
    ]
}

/// The cosine of the angle between two places: under zero, one cannot see the other's sky.
pub fn facing(a: Spot, b: Spot) -> f32 {
    let (a, b) = (vector(a), vector(b));
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

/// Which way a place is on the globe, seen or not.
pub fn toward(spot: Spot, center: Spot) -> (f32, f32) {
    let [x, y, z] = vector((spot.0, spot.1 - center.1));
    let (sin, cos) = center.0.to_radians().sin_cos();
    (x, z * sin - y * cos)
}

/// Where a place is on a globe of radius 1 turned to `center`, down being positive. `None` behind.
pub fn project(spot: Spot, center: Spot) -> Option<(f32, f32)> {
    (facing(spot, center) > 0.0).then(|| toward(spot, center))
}

/// The side of the globe that shows the most of these places, a little above the equator.
pub fn best_side(places: &[Spot]) -> Spot {
    let seen = |center: &Spot| places.iter().filter(|p| facing(**p, *center) > 0.2).count();
    let sides = (0..36).map(|i| (15.0, i as f32 * 10.0 - 180.0));
    // Among the equal ones, the nearest to the first place, or to Africa and Europe without any.
    let first = places.first().copied().unwrap_or((15.0, 10.0));
    let near = |center: &Spot| facing(first, *center);
    sides
        .max_by(|a, b| seen(a).cmp(&seen(b)).then(near(a).total_cmp(&near(b))))
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cities_and_land() {
        assert_eq!(city("Europe/Paris"), Some((48.9, 2.3)));
        assert_eq!(city("Europe/Pari"), None);
        assert_eq!(city(""), None);
        for line in ZONES.lines() {
            let zone = line.split(' ').next().unwrap();
            let (latitude, longitude) = city(zone).unwrap();
            assert!(latitude.abs() <= 90.0 && longitude.abs() <= 180.0, "{zone}");
        }
        // Brazil, the Sahara and Siberia, then three oceans.
        assert!(
            [(-10.0, -52.0), (22.0, 10.0), (62.0, 100.0)]
                .into_iter()
                .all(is_land)
        );
        assert!(
            ![
                (0.0, -25.0),
                (30.0, -160.0),
                (-30.0, 80.0),
                (-16.5, -140.0),
                (4.5, 65.0)
            ]
            .into_iter()
            .any(is_land)
        );
        assert!((300..900).contains(&land().count()), "{}", land().count());
    }

    #[test]
    fn a_globe_seen_from_far() {
        let near = |a: Option<(f32, f32)>, b: (f32, f32)| {
            let a = a.unwrap();
            assert!(
                (a.0 - b.0).abs() < 1e-5 && (a.1 - b.1).abs() < 1e-5,
                "{a:?}"
            );
        };
        near(project((20.0, 30.0), (20.0, 30.0)), (0.0, 0.0));
        near(project((0.0, 30.0), (0.0, 0.0)), (0.5, 0.0));
        // North is up.
        assert!(project((60.0, 0.0), (15.0, 0.0)).unwrap().1 < 0.0);
        assert_eq!(project((-20.0, -150.0), (20.0, 30.0)), None);
        let places = [(35.7, 139.7), (-33.9, 151.2), (40.7, -74.0)];
        let side = best_side(&places);
        assert_eq!(
            places
                .iter()
                .filter(|p| project(**p, side).is_some())
                .count(),
            3
        );
        assert_eq!(best_side(&[]), (15.0, 10.0));
    }
}
