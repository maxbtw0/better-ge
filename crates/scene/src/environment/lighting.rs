//! Lichtkurven aus `environment.lighting` und ihre Auswertung zu einem Zeitpunkt, dazu die Farbkorrektur
//! (`colorGrading*.xml`).

use glam::Vec3;
use i3dxml::{Document, NodeId};

use super::sun::{self, Daylight};

/// Stützstellen (Stunde, Werte); dazwischen linear. Zwei Stützstellen zur selben Zeit sind ein Sprung. [H: linear]
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Curve(Vec<(f32, [f32; 3])>);

impl Curve {
    pub fn new(keys: &[(f32, [f32; 3])]) -> Curve {
        let mut keys = keys.to_vec();
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        Curve(keys)
    }

    /// `<key time value>` eines Elements; fehlende Komponenten sind 0.
    fn read(doc: &Document, el: NodeId) -> Option<Curve> {
        let keys: Vec<_> = doc
            .children(el)
            .filter(|&k| doc.tag(k) == "key")
            .filter_map(|k| {
                let time: f32 = doc.get_raw(k, "time")?.trim().parse().ok()?;
                let mut v = [0.0; 3];
                for (o, s) in v.iter_mut().zip(doc.get_raw(k, "value")?.split_ascii_whitespace()) {
                    *o = s.parse().ok()?;
                }
                (time.is_finite() && v.iter().all(|x: &f32| x.is_finite())).then_some((time, v))
            })
            .collect();
        (!keys.is_empty()).then(|| Curve::new(&keys))
    }

    /// Wert zur Stunde `t`. An einem Sprung gilt schon der neue Wert, vor der ersten und nach der letzten Stützstelle
    /// deren Wert.
    pub fn at(&self, t: f32) -> [f32; 3] {
        let i = self.0.partition_point(|k| k.0 <= t);
        match (i.checked_sub(1).map(|i| self.0[i]), self.0.get(i)) {
            (Some((t0, a)), Some(&(t1, b))) => {
                let f = (t - t0) / (t1 - t0);
                std::array::from_fn(|i| a[i] + (b[i] - a[i]) * f)
            }
            (Some((_, v)), None) | (None, Some(&(_, v))) => v,
            (None, None) => [0.0; 3],
        }
    }

    fn vec(&self, t: f32) -> Vec3 {
        Vec3::from_array(self.at(t))
    }
}

/// Farbkorrektur eines Helligkeitsbereichs: Farbe mal Faktor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GradingRange {
    pub saturation: Vec3,
    pub contrast: Vec3,
    pub gamma: Vec3,
    pub gain: Vec3,
}

impl Default for GradingRange {
    fn default() -> Self {
        Self { saturation: Vec3::ONE, contrast: Vec3::ONE, gamma: Vec3::ONE, gain: Vec3::ONE }
    }
}

impl GradingRange {
    fn zip(self, o: Self, f: impl Fn(Vec3, Vec3) -> Vec3) -> Self {
        Self { saturation: f(self.saturation, o.saturation), contrast: f(self.contrast, o.contrast), gamma: f(self.gamma, o.gamma), gain: f(self.gain, o.gain) }
    }
}

/// Inhalt einer `colorGrading*.xml`. Die Bereiche enthalten die globalen Werte schon.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grading {
    pub shadows: GradingRange,
    pub midtones: GradingRange,
    pub highlights: GradingRange,
    pub shadows_max: f32,
    pub highlights_min: f32,
}

impl Default for Grading {
    fn default() -> Self {
        Self { shadows: Default::default(), midtones: Default::default(), highlights: Default::default(), shadows_max: 0.09, highlights_min: 0.5 }
    }
}

impl Grading {
    pub fn read(doc: &Document) -> Option<Grading> {
        let root = doc.root();
        if doc.tag(root) != "colorGrading" {
            return None;
        }
        let num = |name: &str, default: f32| doc.get_raw(root, name).and_then(|v| v.trim().parse().ok()).unwrap_or(default);
        let range = |tag: &str| {
            let value = |name: &str| {
                let el = doc.find(doc.find(root, tag)?, name)?;
                let rgb: Vec<f32> = doc.get_raw(el, "rgb")?.split_ascii_whitespace().filter_map(|v| v.parse().ok()).collect();
                let scale: f32 = doc.get_raw(el, "scale").and_then(|v| v.trim().parse().ok()).unwrap_or(1.0);
                (rgb.len() == 3).then(|| Vec3::from_slice(&rgb) * scale)
            };
            let v = |name| value(name).unwrap_or(Vec3::ONE);
            GradingRange { saturation: v("saturation"), contrast: v("contrast"), gamma: v("gamma"), gain: v("gain") }
        };
        let global = range("global");
        let all = |tag| range(tag).zip(global, |a, b| a * b);
        let d = Grading::default();
        Some(Grading {
            shadows: all("shadows"),
            midtones: all("midtones"),
            highlights: all("highlights"),
            shadows_max: num("shadowsMaxLuminance", d.shadows_max),
            highlights_min: num("highlightsMinLuminance", d.highlights_min),
        })
    }

    pub fn lerp(&self, o: &Grading, t: f32) -> Grading {
        let r = |a: GradingRange, b: GradingRange| a.zip(b, |a, b| a.lerp(b, t));
        let f = |a: f32, b: f32| a + (b - a) * t;
        Grading {
            shadows: r(self.shadows, o.shadows),
            midtones: r(self.midtones, o.midtones),
            highlights: r(self.highlights, o.highlights),
            shadows_max: f(self.shadows_max, o.shadows_max),
            highlights_min: f(self.highlights_min, o.highlights_min),
        }
    }
}

/// Grenzen, damit die tiefe Sonne keine endlosen Schatten wirft (Attribute von `sunRotation`, Grad).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RotationLimit {
    pub limit: f32,
    pub start: f32,
    pub end: f32,
}

impl RotationLimit {
    /// Zwischen `start` und `end` wird die Drehung auf `start` bis `limit` gestaucht. [H]
    pub fn apply(&self, degrees: f32) -> f32 {
        let a = degrees.abs();
        if a <= self.start || self.end <= self.start {
            return degrees;
        }
        let t = ((a - self.start) / (self.end - self.start)).min(1.0);
        (self.start + (self.limit - self.start) * t).copysign(degrees)
    }
}

/// `environment.lighting`, soweit die Vorschau es auswertet. [`Default`] gilt für fehlende Elemente.
#[derive(Clone, Debug, PartialEq)]
pub struct Lighting {
    pub rotation: Curve,
    pub rotation_limit: RotationLimit,
    /// Drehung der Himmelskörper: x = Hauptlicht, y = der andere.
    pub body_rotation: Curve,
    pub dynamic_scale: Curve,
    pub primary_color: Curve,
    pub sun_is_primary: Curve,
    /// Mittlere Helligkeit, kleinste und größte Belichtung (Blendenstufen).
    pub auto_exposure: Curve,
    pub sun_brightness: Curve,
    pub moon_brightness: Curve,
    /// Stunde und Farbkorrektur.
    pub grading: Vec<(f32, Grading)>,
}

/// Mond und Sonne wechseln in den Standardwerten zu diesen Zeiten.
const RISE: f32 = 6.0;
const SET: f32 = 20.0;

impl Default for Lighting {
    /// Eigene, einfache Kurven für Szenen ohne `environment.xml`.
    fn default() -> Self {
        let one = |v: f32| [v, 0.0, 0.0];
        let grey = |v: f32| [v; 3];
        let night = [0.05, 0.07, 0.1];
        Self {
            rotation: Curve::new(&[(0.0, one(0.0)), (RISE, one(80.0)), (RISE, one(-80.0)), (13.0, one(0.0)), (SET, one(80.0)), (SET, one(-80.0)), (24.0, one(0.0))]),
            rotation_limit: RotationLimit { limit: 60.0, start: 55.0, end: 80.0 },
            body_rotation: Curve::new(&[
                (0.0, [0.0, -180.0, 0.0]), (RISE, [80.0, -80.0, 0.0]), (RISE, [-80.0, 80.0, 0.0]), (13.0, [0.0, 180.0, 0.0]),
                (13.0, [0.0, -180.0, 0.0]), (SET, [80.0, -80.0, 0.0]), (SET, [-80.0, 80.0, 0.0]), (24.0, [0.0, 180.0, 0.0]),
            ]),
            dynamic_scale: Curve::new(&[(0.0, one(1.0)), (5.7, one(1.0)), (RISE, one(0.0)), (6.5, one(1.0)), (19.5, one(1.0)), (SET, one(0.0)), (20.3, one(1.0))]),
            primary_color: Curve::new(&[(0.0, night), (RISE, night), (6.5, grey(1.0)), (19.5, grey(1.0)), (SET, night)]),
            sun_is_primary: Curve::new(&[(0.0, one(0.0)), (RISE, one(0.0)), (RISE, one(1.0)), (SET, one(1.0)), (SET, one(0.0))]),
            auto_exposure: Curve::new(&[(0.0, [0.15, -0.5, 1.2]), (5.0, [0.15, -1.0, 1.5]), (8.0, [0.18, -0.5, 0.7]), (18.0, [0.18, -1.0, 0.8]), (21.0, [0.15, -1.0, 1.5]), (24.0, [0.15, -0.5, 1.2])]),
            sun_brightness: Curve::new(&[(5.5, one(0.0)), (8.0, one(2.0)), (13.0, one(8.0)), (18.0, one(2.0)), (20.5, one(0.0))]),
            moon_brightness: Curve::new(&[(0.0, one(1.0)), (7.5, one(0.0)), (18.5, one(0.0)), (24.0, one(1.0))]),
            grading: Vec::new(),
        }
    }
}

/// Elemente, ohne die das Map Toolkit des GE Fehler meldet. [V MapToolkitEnvironment.lua]
const REQUIRED: [&str; 13] = [
    "sunRotation", "moonBrightnessScale", "moonSizeScale", "sunIsPrimary", "sunBrightnessScale", "sunSizeScale", "asymmetryFactor",
    "primaryExtraterrestrialColor", "secondaryExtraterrestrialColor", "primaryDynamicLightingScale", "lightScatteringRotation", "autoExposure", "colorGrading",
];

impl Lighting {
    /// Liest `<lighting>`. `grading` lädt eine Farbkorrektur über ihren Dateinamen. Zweiter Wert: fehlende Pflichtelemente.
    pub fn read(doc: &Document, mut grading: impl FnMut(&str) -> Option<Grading>) -> (Lighting, Vec<&'static str>) {
        let mut out = Lighting::default();
        let lighting = doc.find(doc.root(), "lighting");
        let element = |tag: &str| lighting.and_then(|l| doc.find(l, tag));
        let missing = REQUIRED.into_iter().filter(|t| !element(t).is_some_and(|e| doc.find(e, "key").is_some())).collect();
        for (tag, curve) in [
            ("sunRotation", &mut out.rotation),
            ("lightScatteringRotation", &mut out.body_rotation),
            ("primaryDynamicLightingScale", &mut out.dynamic_scale),
            ("primaryExtraterrestrialColor", &mut out.primary_color),
            ("sunIsPrimary", &mut out.sun_is_primary),
            ("autoExposure", &mut out.auto_exposure),
            ("sunBrightnessScale", &mut out.sun_brightness),
            ("moonBrightnessScale", &mut out.moon_brightness),
        ] {
            if let Some(c) = element(tag).and_then(|e| Curve::read(doc, e)) {
                *curve = c;
            }
        }
        if let Some(e) = element("sunRotation") {
            let num = |name| doc.get_raw(e, name).and_then(|v| v.trim().parse::<f32>().ok());
            let all = (num("heightAngleLimitRotation"), num("heightAngleLimitRotationStart"), num("heightAngleLimitRotationEnd"));
            out.rotation_limit = match all {
                (Some(limit), Some(start), Some(end)) => RotationLimit { limit, start, end },
                _ => RotationLimit { limit: 90.0, start: 90.0, end: 90.0 },
            };
        }
        if let Some(e) = element("colorGrading") {
            let mut files = std::collections::HashMap::new();
            for k in doc.children(e).filter(|&k| doc.tag(k) == "key") {
                let time = doc.get_raw(k, "timeHours").and_then(|v| v.trim().parse::<f32>().ok());
                let (Some(time), Some(name)) = (time, doc.get(k, "filename")) else { continue };
                if let Some(g) = *files.entry(name.to_string()).or_insert_with(|| grading(&name)) {
                    out.grading.push((time, g));
                }
            }
            out.grading.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        (out, missing)
    }

    fn grading_at(&self, t: f32) -> Grading {
        let i = self.grading.partition_point(|k| k.0 <= t);
        match (i.checked_sub(1).map(|i| self.grading[i]), self.grading.get(i)) {
            (Some((t0, a)), Some((t1, b))) => a.lerp(b, (t - t0) / (t1 - t0)),
            (Some((_, g)), None) | (None, Some(&(_, g))) => g,
            (None, None) => Grading::default(),
        }
    }

    /// Licht an einem Tag des Jahres zur Uhrzeit `hour`. `cloud_light`: Anteil des Lichts, den die Wolken durchlassen.
    pub fn at(&self, hour: f32, day: u32, latitude: f32, cloud_light: f32) -> LightState {
        let t = Daylight::new(day, latitude).curve_hour(hour);
        let tilt = sun::tilt(day, latitude);
        let is_sun = self.sun_is_primary.at(t)[0] > 0.5;
        let [first, second, _] = self.body_rotation.at(t);
        let bodies = [sun::direction(tilt, first), sun::direction(tilt, second)];
        let light = sun::direction(tilt, self.rotation_limit.apply(self.rotation.at(t)[0]));
        let extraterrestrial = self.primary_color.vec(t).max(Vec3::ZERO);
        // Durch die Atmosphäre scheint die wahre Stellung, nicht die begrenzte.
        let color = extraterrestrial * sun::transmittance(bodies[0].y.clamp(-1.0, 1.0).asin()) * self.dynamic_scale.at(t)[0].max(0.0) * cloud_light;
        let [key, min, max] = self.auto_exposure.at(t);
        LightState {
            curve_hour: t,
            is_sun,
            light,
            color,
            sun: bodies[usize::from(!is_sun)],
            moon: bodies[usize::from(is_sun)],
            sun_brightness: self.sun_brightness.at(t)[0],
            moon_brightness: self.moon_brightness.at(t)[0],
            exposure: exposure(scene_luminance(extraterrestrial, color, light.y, cloud_light), key, min, max),
            auto_exposure: [key, min, max],
            grading: self.grading_at(t),
        }
    }
}

fn luminance(c: Vec3) -> f32 {
    c.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// Mittlere Helligkeit einer Landschaft mit 14 % Rückstrahlung (Wald und Acker). Das Himmelslicht beträgt in den Umgebungsbildern von
/// mapUS zu jeder Tageszeit rund 17 % des Hauptlichts über der Atmosphäre, unter Wolken bis zum Anderthalbfachen.
/// Gilt, bis der Renderer das fertige Bild gemessen hat. [H]
fn scene_luminance(extraterrestrial: Vec3, light: Vec3, height: f32, cloud_light: f32) -> f32 {
    let sky = 0.17 * luminance(extraterrestrial) * (1.5 - 0.5 * cloud_light);
    0.14 * (sky + luminance(light) * height.max(0.0))
}

/// Belichtungsfaktor: die Szene auf die mittlere Helligkeit `key` bringen, höchstens um `min` bis `max` Blendenstufen. [H]
fn exposure(luminance: f32, key: f32, min: f32, max: f32) -> f32 {
    let stops = (key.max(1e-4) / luminance.max(1e-6)).log2();
    stops.clamp(min.min(max), max.max(min)).exp2()
}

/// Ergebnis von [`Lighting::at`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LightState {
    /// Zeit auf den Kurven (7 = Tagesbeginn, 19 = Tagesende).
    pub curve_hour: f32,
    /// Hauptlicht ist die Sonne (sonst der Mond).
    pub is_sun: bool,
    /// Richtung zum Hauptlicht, für Schatten in der Höhe begrenzt.
    pub light: Vec3,
    /// Farbe des Hauptlichts am Boden (linear).
    pub color: Vec3,
    /// Wahre Richtung zu Sonne und Mond (auch unter dem Horizont).
    pub sun: Vec3,
    pub moon: Vec3,
    pub sun_brightness: f32,
    pub moon_brightness: f32,
    /// Faktor auf die Helligkeit des Bildes, geschätzt.
    pub exposure: f32,
    /// Zielhelligkeit, kleinste und größte Belichtung (Blendenstufen).
    pub auto_exposure: [f32; 3],
    pub grading: Grading,
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Übersicht zum Nachsehen: `cargo test -p scene --lib light_table -- --ignored --nocapture`.
    #[test]
    #[ignore = "nur Ausgabe"]
    fn light_table() {
        let path = crate::PathConfig::default().data_dir.join("maps/mapUS/config/environment.xml");
        let (l, _) = Lighting::read(&crate::document::load_xml(&path).unwrap(), |_| None);
        for i in 0..48 {
            let h = i as f32 / 2.0;
            let s = l.at(h, 196, 40.6, 1.0);
            println!("{h:4.1} Kurve {:5.2} Sonne {:5} Licht {:.4} Höhe {:5.2} Sonnenhöhe {:5.2} Belichtung {:7.2} {:?}", s.curve_hour, s.is_sun, luminance(s.color), s.light.y, s.sun.y, s.exposure, l.auto_exposure.at(s.curve_hour));
        }
    }

    #[test]
    fn curves_interpolate_and_jump() {
        let c = Curve::new(&[(24.0, [0.0; 3]), (0.0, [0.0; 3]), (6.0, [80.0, 1.0, 0.0]), (6.0, [-80.0, 1.0, 0.0]), (12.0, [0.0; 3])]);
        assert_eq!(c.at(3.0), [40.0, 0.5, 0.0]);
        assert_eq!(c.at(5.9999)[0].round(), 80.0);
        assert_eq!(c.at(6.0), [-80.0, 1.0, 0.0]);
        assert_eq!(c.at(9.0)[0], -40.0);
        assert_eq!((c.at(-1.0), c.at(30.0)), ([0.0; 3], [0.0; 3]));
        assert_eq!(Curve::default().at(5.0), [0.0; 3]);
        let one = Curve::new(&[(8.0, [2.0, 3.0, 4.0])]);
        assert_eq!((one.at(0.0), one.at(8.0), one.at(23.0)), ([2.0, 3.0, 4.0], [2.0, 3.0, 4.0], [2.0, 3.0, 4.0]));
    }

    #[test]
    fn limit_keeps_shadows_short() {
        let l = RotationLimit { limit: 60.0, start: 56.0, end: 80.0 };
        assert_eq!([0.0, 56.0, -40.0].map(|v| l.apply(v)), [0.0, 56.0, -40.0]);
        assert_eq!((l.apply(80.0), l.apply(-80.0), l.apply(-68.0), l.apply(90.0)), (60.0, -60.0, -58.0, 60.0));
    }

    #[test]
    fn default_day_has_bright_noon_dark_night_and_no_light_jumps() {
        let l = Lighting::default();
        for day in [15, 100, 196, 300] {
            let at = |h: f32| l.at(h, day, 40.6, 1.0);
            let (noon, night) = (at(13.0), at(0.0));
            assert!(noon.is_sun && !night.is_sun);
            assert!(luminance(noon.color) > 10.0 * luminance(night.color));
            assert!(night.color.z > night.color.x, "Mondlicht ist bläulich");
            assert!(night.exposure > noon.exposure && night.exposure <= 1.2f32.exp2() + 1e-4);
            assert!(noon.sun.y > 0.3 && night.sun.y < 0.0 && night.moon.y > 0.3);
            // Beim Wechsel des Hauptlichts ist es aus, sonst springt der Schatten sichtbar.
            let mut before = at(0.0);
            for i in 1..=2400 {
                let now = at(i as f32 * 0.01);
                assert!((now.color - before.color).abs().max_element() < 0.12, "{day} {}", i as f32 * 0.01);
                if now.is_sun != before.is_sun {
                    assert!(luminance(now.color) < 0.02);
                }
                assert!(now.light.y > 0.0 && now.exposure.is_finite());
                before = now;
            }
        }
        assert!(l.at(13.0, 172, 40.6, 1.0).sun.y > l.at(13.0, 355, 40.6, 1.0).sun.y, "Sommersonne steht höher");
        assert!(luminance(l.at(13.0, 172, 40.6, 0.2).color) < 0.3 * luminance(l.at(13.0, 172, 40.6, 1.0).color));
    }

    #[test]
    fn xml_replaces_defaults_and_reports_missing_elements() {
        let doc = Document::parse(
            r#"<environment><lighting>
            <sunRotation heightAngleLimitRotation="50" heightAngleLimitRotationStart="40" heightAngleLimitRotationEnd="70"><key value="10" time="0"/><key value="30" time="24"/></sunRotation>
            <primaryExtraterrestrialColor><key value="1 0.5 0.25" time="0"/><key value="kaputt" time="3"/></primaryExtraterrestrialColor>
            <colorGrading><key timeHours="6" filename="b"/><key timeHours="0" filename="a"/><key timeHours="12" filename="weg"/></colorGrading>
            </lighting></environment>"#,
        )
        .unwrap();
        let mut asked = Vec::new();
        let (l, missing) = Lighting::read(&doc, |n| {
            asked.push(n.to_string());
            (n != "weg").then(|| Grading { shadows_max: if n == "a" { 0.0 } else { 0.6 }, ..Default::default() })
        });
        assert_eq!(asked, ["b", "a", "weg"]);
        assert_eq!(l.rotation.at(12.0)[0], 20.0);
        assert_eq!(l.rotation_limit, RotationLimit { limit: 50.0, start: 40.0, end: 70.0 });
        assert_eq!(l.primary_color.at(3.0), [1.0, 0.5, 0.25]);
        assert_eq!(l.sun_is_primary, Lighting::default().sun_is_primary);
        assert!((l.grading_at(3.0).shadows_max - 0.3).abs() < 1e-6 && l.grading_at(20.0).shadows_max == 0.6);
        assert_eq!(missing.len(), 10);
        assert!(missing.contains(&"autoExposure") && !missing.contains(&"sunRotation"));
    }

    #[test]
    fn grading_multiplies_global_values() {
        let doc = Document::parse(
            r#"<colorGrading shadowsMaxLuminance = "0.04" highlightsMinLuminance = "0.85"><global><saturation rgb="1 1 0.5" scale="0.5"/></global>
            <shadows><saturation rgb="2 1 1" scale="1"/><gain rgb="1 1 1" scale="1.12"/></shadows></colorGrading>"#,
        )
        .unwrap();
        let g = Grading::read(&doc).unwrap();
        assert_eq!((g.shadows_max, g.highlights_min), (0.04, 0.85));
        assert_eq!((g.shadows.saturation, g.midtones.saturation), (Vec3::new(1.0, 0.5, 0.25), Vec3::new(0.5, 0.5, 0.25)));
        assert_eq!((g.shadows.gain, g.shadows.contrast), (Vec3::splat(1.12), Vec3::ONE));
        assert!(Grading::read(&Document::parse("<x/>").unwrap()).is_none());
    }
}
