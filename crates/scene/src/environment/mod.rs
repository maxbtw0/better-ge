//! Umgebung einer Map: Uhrzeit, Jahreszeit und Wetter als reine Vorschau (Fenster „Umgebung“).
//!
//! [`Preview`] sind die gewählten Werte, [`EnvironmentState`] verbindet sie mit der `environment.xml` der Map
//! ([`xml`], [`lighting`]), und [`EnvironmentState::view`] rechnet daraus aus, was der Renderer zeigt. Nichts davon
//! ändert die i3d oder ihren Undo-Verlauf. In die XML kommen nur die bearbeiteten Voreinstellungen, und nur beim
//! ausdrücklichen Speichern.

pub mod lighting;
pub mod sun;
pub mod xml;

use std::path::{Path, PathBuf};

use glam::{Vec2, Vec3};
use serde::{Deserialize, Serialize};

use crate::{MapDocument, PathConfig};
use lighting::{Grading, LightState, Lighting};
use sun::Season;
use xml::{EnvironmentXml, PresetKind};

/// Bits aus `shared/visibilityConditionFlags.xml`.
mod flag {
    pub const WEATHER: u32 = 0b1_1111;
    pub const DAY: u32 = 1 << 5;
    pub const NIGHT: u32 = 1 << 6;
    pub const SPRING: u32 = 1 << 7;
    pub const SUMMER: u32 = 1 << 8;
    pub const AUTUMN: u32 = 1 << 9;
    pub const WINTER: u32 = 1 << 10;
}

/// Sonniger Sommertag: gilt ohne Vorschau, wie im GIANTS Editor.
pub const DEFAULT_CONDITIONS: u32 = 1 | flag::DAY | flag::SUMMER;

/// `weatherRequiredMask` und `weatherPreventMask` einer Node.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ConditionMasks {
    pub required: u32,
    pub prevent: u32,
}

impl ConditionMasks {
    pub fn is_empty(self) -> bool {
        self == Self::default()
    }

    /// Bits, an denen die Bedingung scheitert (0 = erfüllt).
    ///
    /// Verboten ist jedes Bit. Verlangt wird aus Wetter, Tageszeit und Jahreszeit je mindestens eines der genannten:
    /// mapUS hat Nodes mit `SUN|CLOUDY|DAY` und `RAIN|HAIL`, die sonst nie sichtbar wären. [H]
    pub fn failing(self, current: u32) -> u32 {
        let groups = [flag::WEATHER, flag::DAY | flag::NIGHT, flag::SPRING | flag::SUMMER | flag::AUTUMN | flag::WINTER];
        let missing: u32 = groups.iter().map(|g| self.required & g).filter(|r| r & current == 0).sum();
        missing | self.prevent & current
    }
}

/// Scheitert eine Bedingung nur an der Tageszeit, bleibt die Node sichtbar und ihr Shader schaltet das Leuchten aus:
/// So sind Fensterscheiben und Lampengläser (`NIGHT`) auch am Tag da. Sonst wird sie ausgeblendet. [H]
pub fn hides_node(failing: u32) -> bool {
    failing & !(flag::DAY | flag::NIGHT) != 0
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Weather {
    #[default]
    Sun,
    Cloudy,
    Rain,
    Hail,
    Snow,
}

impl Weather {
    pub const ALL: [Weather; 5] = [Weather::Sun, Weather::Cloudy, Weather::Rain, Weather::Hail, Weather::Snow];

    /// `typeName` in der environment.xml und Name in der Python-API.
    pub fn key(self) -> &'static str {
        match self {
            Weather::Sun => "SUN",
            Weather::Cloudy => "CLOUDY",
            Weather::Rain => "RAIN",
            Weather::Hail => "HAIL",
            Weather::Snow => "SNOW",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Weather::Sun => "Sonnig",
            Weather::Cloudy => "Bewölkt",
            Weather::Rain => "Regen",
            Weather::Hail => "Hagel",
            Weather::Snow => "Schnee",
        }
    }

    fn bit(self) -> u32 {
        match self {
            Weather::Sun => 1,
            Weather::Rain => 1 << 1,
            Weather::Hail => 1 << 2,
            Weather::Snow => 1 << 3,
            Weather::Cloudy => 1 << 4,
        }
    }
}

/// Zwei Voreinstellungen und der Anteil der zweiten. Leerer Name = keine.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Blend {
    pub from: String,
    pub to: String,
    pub mix: f32,
}

impl Blend {
    fn parts(&self) -> [(&str, f32); 2] {
        let t = self.mix.clamp(0.0, 1.0);
        [(&self.from, 1.0 - t), (&self.to, t)]
    }
}

/// Gewählte Umgebung. Wird mit den Einstellungen gespeichert, bis auf den Schalter: Better GE startet ohne Vorschau.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Preview {
    #[serde(skip)]
    pub enabled: bool,
    /// Uhrzeit in Stunden (0–24).
    pub hour: f32,
    /// Tag des Jahres (1–365).
    pub day: u32,
    pub weather: Weather,
    pub clouds: Blend,
    pub rain: Blend,
    /// Stärke des Höhennebels (0–1).
    pub fog: f32,
    /// Himmelsrichtung, in die der Wind weht (Grad, 0 = +z, 90 = +x).
    pub wind_direction: f32,
    /// Wind, Schnee und Nässe der Shader (0–1) wirken auch ohne Vorschau.
    pub wind: f32,
    pub snow: f32,
    pub wetness: f32,
}

impl Default for Preview {
    fn default() -> Self {
        Self {
            enabled: false,
            hour: 12.0,
            day: 196,
            weather: Weather::Sun,
            clouds: Blend::default(),
            rain: Blend::default(),
            fog: 0.0,
            wind_direction: 90.0,
            wind: 0.3,
            snow: 0.0,
            wetness: 0.0,
        }
    }
}

impl Preview {
    pub fn season(&self) -> Season {
        sun::season(self.day)
    }

    /// Anderer Monat, derselbe Tag im Monat.
    pub fn set_month(&mut self, month: u32) {
        self.day = sun::day_of_year(month, sun::month_day(self.day).1);
    }
}

/// Herkunft der Umgebungswerte.
#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    /// Noch nicht gesucht.
    Pending,
    /// Datei der Map.
    Map(PathBuf),
    /// Datei im Spielordner, nur lesbar: die der Map oder ein Ersatz.
    Basegame(PathBuf),
    /// Eigene Standardwerte.
    Builtin,
}

#[derive(Clone)]
pub struct EnvironmentState {
    pub preview: Preview,
    pub xml: Option<EnvironmentXml>,
    pub source: Source,
    /// Warum die Datei der Map nicht gilt, oder fehlende Pflichtelemente.
    pub problems: Vec<String>,
    lighting: Lighting,
    /// Umgebungsbilder: (Stunde, Wolkenbild ab 1, Datei), nach Stunde sortiert.
    probes: Vec<(f32, u32, PathBuf)>,
}

impl Default for EnvironmentState {
    fn default() -> Self {
        Self { preview: Preview::default(), xml: None, source: Source::Pending, problems: Vec::new(), lighting: Lighting::default(), probes: Vec::new() }
    }
}

/// Regen, Hagel oder Schnee in der Luft.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Precipitation {
    /// Anteil der möglichen Tropfen (0 = nichts).
    pub amount: f32,
    /// Fallrichtung und Geschwindigkeit (m/s) samt Wind.
    pub velocity: Vec3,
    /// Flocken und Körner statt Striche.
    pub flakes: bool,
    pub turbulence: f32,
}

/// Was der Renderer zum gewählten Zeitpunkt zeigt.
#[derive(Clone, Debug, PartialEq)]
pub struct View {
    pub light: LightState,
    pub conditions: u32,
    pub season_state: f32,
    pub wind_direction: Vec2,
    /// Abschwächung je Meter am Boden und Oberkante (m).
    pub fog: (f32, f32),
    /// Umgebungsbilder mit Anteil (zusammen 1), leer ohne Dateien.
    pub probes: Vec<(PathBuf, f32)>,
    /// Grenzen der Wolkenbedeckung (`combinedNoise`) und Anteil des wolkenlosen Himmels in `probes`.
    pub cloud_edges: (f32, f32),
    pub clear_sky: f32,
    pub precipitation: Precipitation,
}

/// Lichtdämpfung des Höhennebels je Meter bei Dichte 1. Die Einheit im Spiel ist unbekannt. [H]
const FOG_SCALE: f32 = 0.01;
/// Windgeschwindigkeit bei Windstärke 1. [V SeasonControl.lua]
const MAX_WIND: f32 = 28.0;

impl EnvironmentState {
    pub fn is_dirty(&self) -> bool {
        self.xml.as_ref().is_some_and(EnvironmentXml::is_dirty)
    }

    /// Nur die Datei der Map lässt sich speichern.
    pub fn can_save(&self) -> bool {
        matches!(self.source, Source::Map(_)) && self.xml.is_some()
    }

    fn set_xml(&mut self, xml: EnvironmentXml, paths: &PathConfig, base: &Path) {
        let resolve = |name: &str| crate::fields::config::resolve_config_path(paths, base, name);
        let (lighting, missing) = Lighting::read(xml.doc(), |name| Grading::read(&crate::document::load_xml(&resolve(name)).ok()?));
        self.lighting = lighting;
        self.problems.extend(missing.iter().map(|m| format!("<{m}> fehlt in environment.xml, das Spiel erwartet es")));
        self.probes = xml.probes().map(|(dir, times)| probe_files(&resolve(&dir), &times)).unwrap_or_default();
        self.xml = Some(xml);
        let has = |b: &Blend, kind| b.parts().iter().all(|(id, _)| id.is_empty() || self.xml.as_ref().is_some_and(|x| x.presets(kind).iter().any(|p| p == id)));
        if self.preview.clouds.from.is_empty() || !has(&self.preview.clouds, PresetKind::Clouds) || !has(&self.preview.rain, PresetKind::Rain) {
            // Der Wind gilt auch ohne Vorschau: Laden allein darf das Bild nicht ändern.
            let wind = self.preview.wind;
            self.apply_presets();
            self.preview.wind = wind;
        }
    }

    /// Wolken und Niederschlag passend zu Wetter und Jahreszeit wählen, Wind dazu.
    fn apply_presets(&mut self) -> bool {
        let Some(xml) = &self.xml else { return false };
        let p = &mut self.preview;
        let found = xml.weather(p.season(), p.weather);
        let known = |kind, id: &str| if xml.presets(kind).iter().any(|x| x == id) { id.to_string() } else { String::new() };
        let v = found.clone().unwrap_or(xml::WeatherVariation { clouds: String::new(), rain: String::new(), wind: 0.0 });
        let first = || xml.presets(PresetKind::Clouds).into_iter().next().unwrap_or_default();
        let clouds = Some(known(PresetKind::Clouds, &v.clouds)).filter(|c| !c.is_empty()).unwrap_or_else(first);
        let rain = known(PresetKind::Rain, &v.rain);
        p.clouds = Blend { to: clouds.clone(), from: clouds, mix: 0.0 };
        p.rain = Blend { to: rain.clone(), from: rain, mix: 0.0 };
        if found.is_some() {
            p.wind = (v.wind / 3.6 / MAX_WIND).clamp(0.0, 1.0);
        }
        found.is_some()
    }

    /// Wetter wechseln: Voreinstellungen aus der environment.xml, Nässe und Schnee dazu. `false`, wenn die Datei dieses
    /// Wetter nicht kennt.
    pub fn set_weather(&mut self, weather: Weather) -> bool {
        self.preview.weather = weather;
        self.preview.wetness = if matches!(weather, Weather::Rain | Weather::Hail) { 1.0 } else { 0.0 };
        self.preview.snow = if weather == Weather::Snow { 1.0 } else { 0.0 };
        self.apply_presets()
    }

    fn cloud_value(&self, key: &str) -> f32 {
        let field = PresetKind::Clouds.fields().iter().find(|f| f.key == key).expect("bekanntes Feld");
        let value = |id: &str| self.xml.as_ref().and_then(|x| x.value(PresetKind::Clouds, id, field)).unwrap_or(field.default);
        self.preview.clouds.parts().iter().filter(|p| p.1 > 0.0).map(|(id, w)| value(id) * w).sum()
    }

    fn precipitation(&self, wind: Vec2) -> Precipitation {
        let Some(xml) = &self.xml else { return Precipitation::default() };
        let mut out = Precipitation::default();
        let mut flakes = 0.0;
        for (id, weight) in self.preview.rain.parts() {
            let Some(kind) = xml.preset_attribute(PresetKind::Rain, id, "typeId") else { continue };
            // Staub in der Luft ist so fein, dass die Vorschau ihn weglässt.
            if weight <= 0.0 || kind == "DUST" {
                continue;
            }
            let value = |key: &str| {
                let field = PresetKind::Rain.fields().iter().find(|f| f.key == key).expect("bekanntes Feld");
                xml.value(PresetKind::Rain, id, field).unwrap_or(field.default)
            };
            let amount = weight * value("maxDropsMultiplier");
            out.amount += amount;
            out.velocity += amount * Vec3::new(value("spawnVelocityX"), value("spawnVelocityY"), value("spawnVelocityZ"));
            out.turbulence += amount * value("turbulence");
            flakes += if kind == "RAIN" { 0.0 } else { amount };
        }
        if out.amount <= 0.0 {
            return Precipitation::default();
        }
        out.velocity /= out.amount;
        out.turbulence /= out.amount;
        out.flakes = flakes > 0.5 * out.amount;
        // Schnee und Regen treiben mit dem Wind, ein Teil geht durch die Trägheit verloren. [H]
        out.velocity += Vec3::new(wind.x, 0.0, wind.y) * self.preview.wind * MAX_WIND * 0.3;
        out
    }

    /// Lichtanteil, den die gewählten Wolken durchlassen. [H: aus Bedeckung und Dichte geschätzt]
    pub fn cloud_light(&self) -> f32 {
        if self.xml.is_none() {
            return if matches!(self.preview.weather, Weather::Sun) { 1.0 } else { 0.3 };
        }
        let cover = 1.0 - 0.5 * (self.cloud_value("combinedNoiseEdge0") + self.cloud_value("combinedNoiseEdge1"));
        (-0.9 * cover.clamp(0.0, 1.0) * self.cloud_value("densityScale").max(0.0) / 0.01).exp()
    }

    pub fn conditions(&self) -> u32 {
        let p = &self.preview;
        let t = sun::Daylight::new(p.day, self.latitude()).curve_hour(p.hour);
        // Vorschau des Map Toolkits: Tag von 5:40 bis 19:00 Uhr
        let time = if (17.0 / 3.0..19.0).contains(&t) { flag::DAY } else { flag::NIGHT };
        let season = match p.season() {
            Season::Spring => flag::SPRING,
            Season::Summer => flag::SUMMER,
            Season::Autumn => flag::AUTUMN,
            Season::Winter => flag::WINTER,
        };
        p.weather.bit() | time | season
    }

    pub fn latitude(&self) -> f32 {
        self.xml.as_ref().and_then(EnvironmentXml::latitude).unwrap_or(48.0)
    }

    pub fn view(&self) -> View {
        let p = &self.preview;
        let light = self.lighting.at(p.hour, p.day, self.latitude(), self.cloud_light());
        let (s, c) = p.wind_direction.to_radians().sin_cos();
        let wind = Vec2::new(s, c);
        let fog = self.xml.as_ref().and_then(|x| x.height_fog(p.season()));
        let span = |(a, b): (f32, f32)| a + (b - a) * p.fog.clamp(0.0, 1.0);
        let density = if p.fog > 0.0 { span(fog.map_or((0.05, 0.2), |f| f.density)).max(0.0) * FOG_SCALE } else { 0.0 };
        let index = |id: &str| -> u32 {
            let attribute = self.xml.as_ref().and_then(|x| x.preset_attribute(PresetKind::Clouds, id, "envMapCloudProbeIndex"));
            attribute.and_then(|v| v.trim().parse().ok()).unwrap_or(1)
        };
        let mut probes: Vec<(PathBuf, f32)> = Vec::new();
        let mut clear_sky = 0.0;
        for (id, weight) in p.clouds.parts() {
            let i = index(id);
            clear_sky += if i == 1 { weight } else { 0.0 };
            for (path, w) in self.probes_at(light.curve_hour, i) {
                let w = w * weight;
                match probes.iter_mut().find(|q| q.0 == path) {
                    Some(q) => q.1 += w,
                    None if w > 0.0 => probes.push((path, w)),
                    None => {}
                }
            }
        }
        View {
            light,
            conditions: self.conditions(),
            season_state: sun::season_state(p.day),
            wind_direction: wind,
            fog: (density, span(fog.and_then(|f| f.max_height).unwrap_or((420.0, 600.0)))),
            probes,
            cloud_edges: (self.cloud_value("combinedNoiseEdge0"), self.cloud_value("combinedNoiseEdge1")),
            clear_sky,
            precipitation: self.precipitation(wind),
        }
    }

    /// Die beiden Umgebungsbilder um die Stunde `t` (über Mitternacht hinweg) mit ihrem Anteil.
    fn probes_at(&self, t: f32, cloud: u32) -> Vec<(PathBuf, f32)> {
        let of: Vec<_> = self.probes.iter().filter(|p| p.1 == cloud).collect();
        let Some(last) = of.last() else { return Vec::new() };
        let i = of.partition_point(|p| p.0 <= t);
        let (a, from) = if i == 0 { (last, last.0 - 24.0) } else { (&of[i - 1], of[i - 1].0) };
        let (b, to) = of.get(i).map_or((&of[0], of[0].0 + 24.0), |p| (p, p.0));
        let f = if to > from { (t - from) / (to - from) } else { 0.0 };
        vec![(a.2.clone(), 1.0 - f), (b.2.clone(), f)]
    }
}

/// Umgebungsbilder eines Ordners: `<Stunde>_<Minute>_<Sekunde>_C<Wolkenbild>.dds`. Die Sekunden sind im Basegame aus
/// ungenauen Kommazahlen entstanden (6,1 h → `6_5_59`), deshalb zählt die nächste Datei.
fn probe_files(dir: &Path, times: &[f32]) -> Vec<(f32, u32, PathBuf)> {
    let mut out = Vec::new();
    for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = e.file_name().to_string_lossy().to_ascii_lowercase();
        let Some((time, cloud)) = name.strip_suffix(".dds").and_then(|n| n.split_once("_c")) else { continue };
        let parts: Vec<f32> = time.split('_').filter_map(|v| v.parse().ok()).collect();
        let (&[h, m, s], Ok(cloud)) = (parts.as_slice(), cloud.parse::<u32>()) else { continue };
        let file = h + m / 60.0 + s / 3600.0;
        if let Some(&t) = times.iter().find(|&&t| (t - file).abs() < 2.0 / 3600.0) {
            out.push((t, cloud, e.path()));
        }
    }
    out.sort_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)));
    out
}

/// Datei des Basegames, deren Werte gelten, wenn die Map keine hat.
const FALLBACK: &str = "$data/maps/mapUS/config/environment.xml";

impl MapDocument {
    pub fn environment(&self) -> &EnvironmentState {
        &self.environment
    }

    /// Vorschau und XML ändern. Zählt nicht als Änderung der Map.
    pub fn environment_mut(&mut self) -> &mut EnvironmentState {
        &mut self.environment
    }

    /// Wie [`Self::load_environment`], aber nur beim ersten Mal.
    pub fn ensure_environment(&mut self) {
        if self.environment.source == Source::Pending {
            self.load_environment();
        }
    }

    /// Sucht und liest die `environment.xml` der Map (neu). Die gewählte Vorschau bleibt, ungespeicherte Änderungen der
    /// Voreinstellungen gehen verloren.
    pub fn load_environment(&mut self) {
        let mut st = EnvironmentState { preview: self.environment.preview.clone(), source: Source::Builtin, ..Default::default() };
        let paths = self.path_config().clone();
        match crate::fields::config::find_map_config(self, "environment") {
            Some((map_xml, path)) => match EnvironmentXml::load(&path) {
                Ok(xml) => {
                    // Eine Kopie einer Basegame-Map benutzt die geschützte Datei im Spielordner.
                    st.source = if paths.is_protected(&path) { Source::Basegame(path) } else { Source::Map(path) };
                    st.set_xml(xml, &paths, &map_xml);
                }
                Err(e) => st.problems.push(e.to_string()),
            },
            None => st.problems.push("Keine environment.xml gefunden: Die Map-XML liegt nicht bei der i3d oder nennt keine <environment>".into()),
        }
        if st.xml.is_none() {
            let path = paths.resolve(Path::new(""), FALLBACK);
            if let Ok(xml) = EnvironmentXml::load(&path) {
                st.source = Source::Basegame(path.clone());
                st.set_xml(xml, &paths, &path);
            }
        }
        self.environment = st;
    }

    /// Speichert die geänderten Voreinstellungen in die `environment.xml` der Map.
    pub fn save_environment(&mut self) -> Result<PathBuf, crate::SceneError> {
        let paths = self.path_config().clone();
        let st = &mut self.environment;
        match (&st.source, &mut st.xml) {
            (Source::Map(path), Some(xml)) => {
                let path = path.clone();
                xml.save(&paths)?;
                Ok(path)
            }
            _ => Err(crate::SceneError::Invalid("Die Map hat keine eigene environment.xml, die Werte lassen sich nicht speichern".into())),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn required_masks_need_one_flag_per_group() {
        let m = |required, prevent| ConditionMasks { required, prevent };
        let (sun_day, night, winter_snow) = (DEFAULT_CONDITIONS, 1 | 1 << 6 | 1 << 8, 1 << 3 | 1 << 5 | 1 << 10);
        assert_eq!(m(0, 0).failing(sun_day), 0);
        assert_eq!((m(0x40, 0).failing(sun_day), m(0x40, 0).failing(night)), (0x40, 0));
        assert_eq!((m(0x31, 0).failing(sun_day), m(0x31, 0).failing(winter_snow)), (0, 0x11), "SUN|CLOUDY|DAY");
        assert_eq!((m(0x60, 0).failing(sun_day), m(0x6, 0).failing(sun_day)), (0, 6), "DAY|NIGHT gilt immer");
        assert_eq!((m(0, 0x408).failing(sun_day), m(0, 0x408).failing(winter_snow)), (0, 0x408));
        assert!(!hides_node(0x40) && hides_node(0x408) && hides_node(0x440) && !hides_node(0));
    }

    fn state() -> EnvironmentState {
        let probes = [(0.0, 1), (6.0, 1), (22.0, 1), (0.0, 2), (12.0, 2)];
        EnvironmentState { probes: probes.map(|(t, c)| (t, c, PathBuf::from(format!("{t}_{c}")))).to_vec(), ..Default::default() }
    }

    #[test]
    fn probes_blend_across_midnight() {
        let near = |v: Vec<(PathBuf, f32)>, e: &[(&str, f32)]| {
            assert_eq!(v.len(), e.len(), "{v:?}");
            assert!(v.iter().zip(e).all(|(a, b)| a.0 == Path::new(b.0) && (a.1 - b.1).abs() < 1e-5), "{v:?}");
        };
        let s = state();
        near(s.probes_at(3.0, 1), &[("0_1", 0.5), ("6_1", 0.5)]);
        near(s.probes_at(23.5, 1), &[("22_1", 0.25), ("0_1", 0.75)]);
        near(s.probes_at(24.0, 1), &[("22_1", 0.0), ("0_1", 1.0)]);
        near(s.probes_at(18.0, 2), &[("12_2", 0.5), ("0_2", 0.5)]);
        near(s.probes_at(18.0, 3), &[]);
        assert!((s.view().probes.iter().map(|p| p.1).sum::<f32>() - 1.0).abs() < 1e-5);
    }

    #[test]
    fn conditions_follow_time_season_and_weather() {
        let mut s = EnvironmentState::default();
        assert_eq!(s.conditions(), DEFAULT_CONDITIONS);
        s.preview.hour = 0.5;
        s.preview.day = sun::day_of_year(1, 10);
        s.set_weather(Weather::Snow);
        assert_eq!(s.conditions(), 1 << 3 | 1 << 6 | 1 << 10);
        assert_eq!((s.preview.snow, s.preview.wetness), (1.0, 0.0));
        s.preview.set_month(2);
        assert_eq!(s.preview.day, sun::day_of_year(2, 10));
    }

    /// Mod mit eigener environment.xml, gefunden über die Map-XML.
    fn mod_map(name: &str) -> (PathBuf, MapDocument) {
        let dir = std::env::temp_dir().join(format!("betterGE_environment_mod_{name}_{}", std::process::id()));
        std::fs::create_dir_all(dir.join("maps/config/probes")).unwrap();
        let write = |p: &str, t: &str| std::fs::write(dir.join(p), t).unwrap();
        write("modDesc.xml", "<modDesc/>");
        write("maps/map.xml", "<map><environment filename=\"maps/config/environment.xml\"/></map>");
        write("maps/map.i3d", "<i3D name=\"m\" version=\"1.6\"><Scene><Light name=\"sun\" type=\"directional\" nodeId=\"1\"/></Scene></i3D>");
        for f in ["0_0_0_C1", "6_5_59_C1", "0_0_0_C2", "quatsch"] {
            write(&format!("maps/config/probes/{f}.dds"), "");
        }
        write("maps/config/night.xml", "<colorGrading shadowsMaxLuminance=\"0.01\"/>");
        write(
            "maps/config/environment.xml",
            r#"<environment><latitude>10</latitude>
            <lighting><envMap basePath="maps/config/probes/"><timeProbe timeHours="0"/><timeProbe timeHours="6.1"/><timeProbe timeHours="9"/></envMap>
            <colorGrading><key timeHours="0" filename="maps/config/night.xml"/></colorGrading></lighting>
            <weather><rain><presets><preset id="WET" typeId="RAIN"><general maxDropsMultiplier="0.5" spawnVelocity="0 -8 0"/></preset></presets></rain>
            <clouds><presets><preset id="CLEAR" envMapCloudProbeIndex="1"><cloudType densityScale="0.01"/><globalCoverage><combinedNoise edge0="0.9" edge1="1"/></globalCoverage></preset>
            <preset id="GREY" envMapCloudProbeIndex="2"><cloudType densityScale="0.04"/><globalCoverage><combinedNoise edge0="0" edge1="0.8"/></globalCoverage></preset></presets></clouds>
            <season name="summer"><object typeName="SUN"><variation><clouds presetId="CLEAR"/><rain presetId="FEHLT"/><wind speed="10.08"/></variation></object>
            <object typeName="RAIN"><variation><clouds presetId="GREY"/><rain presetId="WET"/><wind speed="50.4"/></variation></object></season></weather></environment>"#,
        );
        let paths = PathConfig { data_dir: "C:/nirgends/data".into(), protected_dirs: vec!["C:/nirgends".into()] };
        let map = MapDocument::open_with(dir.join("maps/map.i3d"), crate::OpenOptions { load_shapes: false, paths, ..Default::default() }).unwrap();
        (dir, map)
    }

    #[test]
    fn mod_environment_is_found_previewed_and_saved_without_touching_the_map() {
        let (dir, mut map) = mod_map("save");
        map.load_environment();
        let file = dir.join("maps/config/environment.xml");
        let env = map.environment();
        assert!(matches!(&env.source, Source::Map(p) if p.ends_with("maps/config/environment.xml")), "{:?}", env.source);
        assert_eq!((env.latitude(), env.preview.clouds.from.as_str(), env.preview.rain.from.as_str()), (10.0, "CLEAR", ""));
        assert_eq!(env.preview.wind, 0.3, "Laden ändert den Wind nicht");
        assert!(env.problems.iter().any(|p| p.contains("autoExposure")) && !env.problems.iter().any(|p| p.contains("colorGrading")));
        assert_eq!(env.probes.iter().map(|p| (p.0, p.1)).collect::<Vec<_>>(), [(0.0, 1), (0.0, 2), (6.1, 1)]);
        assert_eq!(env.view().light.grading.shadows_max, 0.01);
        let clear = env.view();
        assert_eq!((clear.precipitation, clear.clear_sky, clear.cloud_edges), (Precipitation::default(), 1.0, (0.9, 1.0)));

        let env = map.environment_mut();
        env.preview.enabled = true;
        assert!(env.set_weather(Weather::Sun) && (env.preview.wind - 0.1).abs() < 1e-5);
        assert!(env.set_weather(Weather::Rain) && !env.set_weather(Weather::Snow));
        assert!(env.set_weather(Weather::Rain));
        assert_eq!((env.preview.clouds.from.as_str(), env.preview.rain.from.as_str(), env.preview.wetness), ("GREY", "WET", 1.0));
        let rain = env.view();
        assert!(rain.precipitation.amount == 0.5 && rain.precipitation.velocity.y == -8.0 && rain.precipitation.velocity.x > 1.0 && !rain.precipitation.flakes);
        assert!(rain.light.color.length() < 0.5 * clear.light.color.length() && rain.clear_sky == 0.0);
        // Überblenden zwischen zwei Voreinstellungen
        env.preview.clouds = Blend { from: "CLEAR".into(), to: "GREY".into(), mix: 0.5 };
        let half = env.view();
        assert!(half.cloud_edges.0 == 0.45 && half.clear_sky == 0.5 && half.light.color.x < clear.light.color.x && half.light.color.x > rain.light.color.x);

        let field = &PresetKind::Clouds.fields()[1];
        env.xml.as_mut().unwrap().set_value(PresetKind::Clouds, "GREY", field, 0.05).unwrap();
        assert!(env.is_dirty() && !map.is_modified() && !map.can_undo());
        assert!(!std::fs::read_to_string(&file).unwrap().contains("0.05"));
        map.save_environment().unwrap();
        assert!(std::fs::read_to_string(&file).unwrap().contains("densityScale=\"0.05\""));
        assert!(!map.environment().is_dirty() && !map.is_modified());
    }

    #[test]
    fn missing_file_falls_back_to_builtin_values_with_a_message() {
        let (dir, mut map) = mod_map("missing");
        std::fs::remove_file(dir.join("maps/map.xml")).unwrap();
        map.load_environment();
        assert_eq!(map.environment().source, Source::Builtin);
        assert!(map.environment().problems[0].contains("environment.xml"));
        assert!(map.save_environment().is_err());
        let v = map.environment().view();
        assert!(v.probes.is_empty() && v.light.color.x > 0.3);
    }

    /// Alle drei Karten des Spiels: vollständig gelesen, unverändert geschrieben, Schreibschutz greift.
    #[test]
    fn basegame_files_roundtrip() {
        let paths = PathConfig::default();
        for name in ["mapUS", "mapEU", "mapAS"] {
            let p = paths.data_dir.join(format!("maps/{name}/config/environment.xml"));
            let Ok(bytes) = std::fs::read(&p) else { continue };
            let xml = EnvironmentXml::load(&p).unwrap();
            assert_eq!(xml.doc().to_bytes().unwrap(), bytes, "{name}");
            let mut st = EnvironmentState::default();
            st.set_xml(xml, &paths, &p);
            assert_eq!(st.problems, Vec::<String>::new(), "{name}");
            assert_eq!(st.probes.len(), 39 * 3, "{name}: alle Umgebungsbilder zugeordnet");
            let xml = st.xml.as_mut().unwrap();
            assert!(xml.presets(PresetKind::Clouds).len() > 10 && xml.presets(PresetKind::Rain).len() == 10);
            for kind in PresetKind::ALL {
                for id in xml.presets(kind) {
                    let known = kind.fields().iter().filter(|f| xml.value(kind, &id, f).is_some()).count();
                    assert!(known * 10 >= kind.fields().len() * 7, "{name} {id}: {known}");
                }
            }
            xml.set_value(PresetKind::Clouds, "CLOUDY", &PresetKind::Clouds.fields()[0], 1.0).unwrap();
            assert!(matches!(xml.save(&paths), Err(crate::SceneError::ProtectedPath(_))));
            assert_eq!(std::fs::read(&p).unwrap(), bytes);
            // Gespeicherte Sonne von mapUS steht am Nachmittag, die von mapEU gegen 8 Uhr (startHour): gleicher z-Anteil
            for w in Weather::ALL {
                assert!(st.set_weather(w), "{name} {w:?}");
            }
            let light = |id: &str, st: &mut EnvironmentState| {
                st.preview.clouds = Blend { from: id.into(), to: id.into(), mix: 0.0 };
                st.cloud_light()
            };
            let order = ["SUNNY_BLUE_SKY", "SUNNY_LIGHT_CLOUDS_1", "CLOUDY_LIGHT", "CLOUDY", "CLOUDY_DENSE"].map(|id| light(id, &mut st));
            assert!(order.windows(2).all(|w| w[0] > w[1]) && order[0] > 0.9 && order[4] > 0.05, "{order:?}");
        }
    }
}
