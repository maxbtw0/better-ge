//! Sonnenstand und Kalender als reine Funktionen: Tageslänge aus Tag und Breitengrad, Umrechnung der Uhrzeit auf die
//! Zeitachse der Lichtkurven, Richtung zu Sonne und Mond.

use glam::Vec3;

const MONTH_DAYS: [u32; 12] = [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Season {
    Spring,
    Summer,
    Autumn,
    Winter,
}

impl Season {
    pub const ALL: [Season; 4] = [Season::Spring, Season::Summer, Season::Autumn, Season::Winter];

    /// `name` in `<season name>`.
    pub fn key(self) -> &'static str {
        match self {
            Season::Spring => "spring",
            Season::Summer => "summer",
            Season::Autumn => "autumn",
            Season::Winter => "winter",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Season::Spring => t!("Spring"),
            Season::Summer => t!("Summer"),
            Season::Autumn => t!("Autumn"),
            Season::Winter => t!("Winter"),
        }
    }
}

/// (Monat 1–12, Tag 1–31) eines Jahrestags (1–365).
pub fn month_day(day_of_year: u32) -> (u32, u32) {
    let mut day = day_of_year.clamp(1, 365);
    for (i, &n) in MONTH_DAYS.iter().enumerate() {
        if day <= n {
            return (i as u32 + 1, day);
        }
        day -= n;
    }
    unreachable!("365 Tage")
}

pub fn days_in_month(month: u32) -> u32 {
    MONTH_DAYS[month.clamp(1, 12) as usize - 1]
}

/// Jahrestag (1–365) aus Monat und Tag.
pub fn day_of_year(month: u32, day: u32) -> u32 {
    let m = month.clamp(1, 12);
    MONTH_DAYS[..m as usize - 1].iter().sum::<u32>() + day.clamp(1, days_in_month(m))
}

/// März bis Mai = Frühling usw.
pub fn season(day: u32) -> Season {
    match month_day(day).0 {
        3..=5 => Season::Spring,
        6..=8 => Season::Summer,
        9..=11 => Season::Autumn,
        _ => Season::Winter,
    }
}

/// Jahreszeitwert der Shader (`cShared3`): 0 = 1. Juni, 1 = September, 2 = Dezember, 3 = März, unter 4. [V SeasonControl]
pub fn season_state(day: u32) -> f32 {
    let (m, d) = month_day(day);
    (((m + 6) % 12) as f32 + (d - 1) as f32 / days_in_month(m) as f32) / 3.0
}

/// Deklination der Sonne in Rad (Modell von Forsythe u. a. 1995). [H: dieselbe Formel wie im Spiel]
pub fn declination(day: u32) -> f32 {
    let theta = 0.2163108 + 2.0 * (0.9671396 * (0.00860 * (day as f32 - 186.0)).tan()).atan();
    (0.39795 * theta.cos()).asin()
}

/// Stunden, in denen die Sonne höher als `depression` Grad unter dem Horizont steht.
pub fn day_length(day: u32, latitude: f32, depression: f32) -> f32 {
    let (lat, dec) = (latitude.clamp(-89.9, 89.9).to_radians(), declination(day));
    let x = (depression.to_radians().sin() + lat.sin() * dec.sin()) / (lat.cos() * dec.cos());
    24.0 - 24.0 / std::f32::consts::PI * x.clamp(-1.0, 1.0).acos()
}

/// Dämmerungszeiten eines Tages in Stunden.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Daylight {
    pub night_end: f32,
    pub day_start: f32,
    pub day_end: f32,
    pub night_start: f32,
}

/// Mitte des hellen Tages. Die Lichtkurven des Basegames liegen symmetrisch um 13 Uhr (Sommerzeit). [H]
const NOON: f32 = 13.0;
/// Zeitpunkte der Lichtkurven für Nachtende, Tagesbeginn, Tagesende und Nachtbeginn. [V Kommentar in environment.xml]
const CURVE: [f32; 4] = [6.0, 7.0, 19.0, 20.0];

impl Daylight {
    /// Tag = Sonnenauf- bis Sonnenuntergang, Nacht ab der bürgerlichen Dämmerung (6°). [H: Winkel]
    pub fn new(day: u32, latitude: f32) -> Daylight {
        let light = (day_length(day, latitude, 0.8333) * 0.5).clamp(0.5, 10.5);
        let dusk = (day_length(day, latitude, 6.0) * 0.5).clamp(light + 0.1, 10.9);
        Daylight { night_end: NOON - dusk, day_start: NOON - light, day_end: NOON + light, night_start: NOON + dusk }
    }

    /// Uhrzeit → Zeit auf den Lichtkurven (stückweise linear zwischen den vier Zeitpunkten). [H]
    pub fn curve_hour(&self, hour: f32) -> f32 {
        let h = hour.clamp(0.0, 24.0);
        let from = [0.0, self.night_end, self.day_start, self.day_end, self.night_start, 24.0];
        let to = [0.0, CURVE[0], CURVE[1], CURVE[2], CURVE[3], 24.0];
        let i = (1..5).find(|&i| h < from[i]).unwrap_or(5);
        to[i - 1] + (h - from[i - 1]) / (from[i] - from[i - 1]).max(1e-3) * (to[i] - to[i - 1])
    }
}

/// Neigung der Sonnenbahn gegen den Zenit (Breitengrad − Deklination) in Rad.
pub fn tilt(day: u32, latitude: f32) -> f32 {
    (latitude.to_radians() - declination(day)).clamp(-1.5, 1.5)
}

/// Richtung *zu* Sonne oder Mond bei der Drehung `degrees` aus `sunRotation`/`lightScatteringRotation`: ein Kegel um die
/// Nord-Süd-Achse (z), 0° = Höchststand im Süden (+z), negativ = Osten (+x).
///
/// [V] Der Kegel: Monde in den Umgebungsbildern von mapUS liegen auf 0,2° genau darauf, die gespeicherten Sonnen von
/// mapUS und mapEU haben denselben z-Anteil (0,598). [H] Vorzeichen von x (Sonnenaufgang im Osten).
pub fn direction(tilt: f32, degrees: f32) -> Vec3 {
    let (s, c) = degrees.to_radians().sin_cos();
    Vec3::new(-tilt.cos() * s, tilt.cos() * c, tilt.sin())
}

/// Anteil des Lichts, der durch die Atmosphäre kommt (Rayleigh, Ozon und Dunst auf dem Weg zur Sonne in Höhe
/// `elevation`, Rad). [H: Näherung der Engine-Atmosphäre]
pub fn transmittance(elevation: f32) -> Vec3 {
    let deg = elevation.to_degrees().max(0.0);
    let air = 1.0 / ((deg.to_radians()).sin() + 0.50572 * (deg + 6.07995).powf(-1.6364));
    let depth = Vec3::new(0.046, 0.108, 0.24) + Vec3::splat(0.03);
    (-depth * air).exp()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn calendar_matches_the_shader_seasons() {
        assert_eq!((month_day(1), month_day(59), month_day(60), month_day(365)), ((1, 1), (2, 28), (3, 1), (12, 31)));
        for d in 1..=365 {
            let (m, t) = month_day(d);
            assert_eq!(day_of_year(m, t), d);
        }
        // Tooltips im SeasonControl: Juni 0, September 1, Dezember 2, März 3
        for (month, state) in [(6, 0.0), (9, 1.0), (12, 2.0), (3, 3.0), (5, 11.0 / 3.0)] {
            assert!((season_state(day_of_year(month, 1)) - state).abs() < 1e-5, "{month}");
        }
        assert!((1..=365).all(|d| (0.0..4.0).contains(&season_state(d))));
        assert_eq!([60, 200, 300, 10].map(season), [Season::Spring, Season::Summer, Season::Autumn, Season::Winter]);
    }

    #[test]
    fn day_length_follows_season_and_latitude() {
        // Almanachwerte für 40,6° Nord: 15,1 h zur Sonnenwende im Juni, 9,2 h im Dezember
        assert!((day_length(172, 40.6, 0.8333) - 15.1).abs() < 0.15);
        assert!((day_length(355, 40.6, 0.8333) - 9.25).abs() < 0.15);
        assert!((day_length(80, 0.0, 0.0) - 12.0).abs() < 0.05);
        assert!((declination(172).to_degrees() - 23.44).abs() < 0.2);
        // Am Polartag und in der Polarnacht bleibt alles endlich
        assert_eq!((day_length(172, 80.0, 0.8), day_length(355, 80.0, 0.8)), (24.0, 0.0));
    }

    #[test]
    fn clock_maps_monotonically_onto_the_curves() {
        for day in [1, 90, 172, 355] {
            for lat in [0.0, 40.6, 70.0] {
                let d = Daylight::new(day, lat);
                assert!(0.0 < d.night_end && d.night_end < d.day_start && d.day_start < d.day_end && d.day_end < d.night_start && d.night_start < 24.0, "{day} {lat} {d:?}");
                for (h, c) in [(0.0, 0.0), (d.night_end, 6.0), (d.day_start, 7.0), (d.day_end, 19.0), (d.night_start, 20.0), (24.0, 24.0)] {
                    assert!((d.curve_hour(h) - c).abs() < 1e-3, "{h} → {}", d.curve_hour(h));
                }
                assert!((0..240).all(|i| d.curve_hour(i as f32 * 0.1) < d.curve_hour(i as f32 * 0.1 + 0.1)));
            }
        }
        let equinox = Daylight::new(90, 40.6);
        assert!((equinox.day_start - 7.0).abs() < 0.5 && (equinox.night_start - 20.0).abs() < 0.5, "{equinox:?}");
    }

    #[test]
    fn sun_rises_in_the_east_and_stands_in_the_south_at_noon() {
        let t = tilt(90, 40.6);
        let noon = direction(t, 0.0);
        assert!(noon.x.abs() < 1e-6 && noon.z > 0.5 && noon.y > 0.7);
        // z-Anteil der gespeicherten Sonne von mapUS und mapEU
        assert!((noon.z - 0.598).abs() < 0.01, "{noon}");
        let (rise, set) = (direction(t, -80.0), direction(t, 80.0));
        assert!(rise.x > 0.5 && set.x < -0.5 && (rise.y - set.y).abs() < 1e-6 && rise.y > 0.0);
        assert!(direction(t, 180.0).y < -0.7);
        assert!((direction(t, 33.0).length() - 1.0).abs() < 1e-6);
    }

    #[test]
    fn low_sun_is_dimmer_and_redder() {
        let (high, low) = (transmittance(1.2), transmittance(0.05));
        assert!(high.min_element() > 0.6 && high.max_element() < 1.0);
        assert!(low.x < high.x && low.x / low.z > 3.0 * high.x / high.z);
        assert!(transmittance(-0.3).is_finite());
    }
}
