//! `environment.xml` der Map: finden, Wetter und Nebel lesen, Wolken- und Regen-Voreinstellungen bearbeiten.
//!
//! Änderungen liegen als Liste neben der gelesenen Datei und kommen erst beim Speichern hinein. Verwerfen heißt deshalb
//! nur, sie aus der Liste zu nehmen, und alles Übrige der Datei bleibt Byte für Byte erhalten.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use i3dxml::{Document, NodeId};

use super::sun::Season;
use super::Weather;
use crate::{PathConfig, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PresetKind {
    Clouds,
    Rain,
}

/// Bearbeitbarer Wert einer Voreinstellung. Bereiche wie im Map Toolkit des GE.
#[derive(Debug, PartialEq)]
pub struct PresetField {
    pub label: &'static str,
    /// Name in der Python-API.
    pub key: &'static str,
    /// Element unter `<preset>`.
    path: &'static str,
    attribute: &'static str,
    /// Stelle in einem Vektor.
    component: Option<usize>,
    pub range: (f32, f32),
    pub default: f32,
    pub integer: bool,
}

const fn field(label: &'static str, key: &'static str, path: &'static str, attribute: &'static str, range: (f32, f32), default: f32) -> PresetField {
    PresetField { label, key, path, attribute, component: None, range, default, integer: false }
}

const CLOUDS: [PresetField; 21] = [
    PresetField { integer: true, ..field(i18n::tn!("Cloud type"), "type", "cloudType", "type", (0.0, 15.0), 0.0) },
    field(i18n::tn!("Density"), "densityScale", "cloudType", "densityScale", (0.0, 0.1), 0.01),
    field(i18n::tn!("Precipitation"), "precipitation", "cloudType", "precipitation", (0.0, 1.0), 0.0),
    field(i18n::tn!("Base shape: tiling"), "baseShapeTiling", "cloudType/baseShape", "tiling", (1.0, 10000.0), 2500.0),
    field(i18n::tn!("Erosion: tiling"), "erosionTiling", "cloudType/erosion", "tiling", (1.0, 10000.0), 2500.0),
    field(i18n::tn!("Erosion: weight"), "erosionWeight", "globalCoverage/erosionWeight", "weight", (0.0, 1.0), 0.0),
    field(i18n::tn!("Coverage: start"), "combinedNoiseEdge0", "globalCoverage/combinedNoise", "edge0", (0.0, 1.0), 0.0),
    field(i18n::tn!("Coverage: end"), "combinedNoiseEdge1", "globalCoverage/combinedNoise", "edge1", (0.0, 1.0), 1.0),
    field(i18n::tn!("Curl: tiling"), "curlNoiseTiling", "cloudType/curlNoise", "tiling", (1.0, 10000.0), 2500.0),
    field(i18n::tn!("Curl: height factor"), "curlNoiseHeightFractionModifier", "cloudType/curlNoise", "heightFractionModifier", (0.0, 64.0), 2.0),
    field(i18n::tn!("Curl: strength"), "curlNoiseModifier", "cloudType/curlNoise", "modifier", (0.0, 1000.0), 1.0),
    field(i18n::tn!("Noise 1: weight"), "noise0Weight", "globalCoverage/noise0", "weight", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 1: start"), "noise0Edge0", "globalCoverage/noise0", "edge0", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 1: end"), "noise0Edge1", "globalCoverage/noise0", "edge1", (0.0, 1.0), 1.0),
    field(i18n::tn!("Noise 2: weight"), "noise1Weight", "globalCoverage/noise1", "weight", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 2: start"), "noise1Edge0", "globalCoverage/noise1", "edge0", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 2: end"), "noise1Edge1", "globalCoverage/noise1", "edge1", (0.0, 1.0), 1.0),
    field(i18n::tn!("Noise 3: weight"), "noise2Weight", "globalCoverage/noise2", "weight", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 3: start"), "noise2Edge0", "globalCoverage/noise2", "edge0", (0.0, 1.0), 0.0),
    field(i18n::tn!("Noise 3: end"), "noise2Edge1", "globalCoverage/noise2", "edge1", (0.0, 1.0), 1.0),
    field(i18n::tn!("Cirrus clouds"), "cirrusCoverage", "cirrusCoverage", "weight", (0.0, 1.0), 0.0),
];

const RAIN: [PresetField; 11] = [
    field(i18n::tn!("Drop amount"), "maxDropsMultiplier", "general", "maxDropsMultiplier", (0.0, 1.0), 1.0),
    PresetField { component: Some(0), ..field(i18n::tn!("Speed X (m/s)"), "spawnVelocityX", "general", "spawnVelocity", (-10.0, 10.0), 0.0) },
    PresetField { component: Some(1), ..field(i18n::tn!("Speed Y (m/s)"), "spawnVelocityY", "general", "spawnVelocity", (-10.0, 10.0), -8.0) },
    PresetField { component: Some(2), ..field(i18n::tn!("Speed Z (m/s)"), "spawnVelocityZ", "general", "spawnVelocity", (-10.0, 10.0), 0.0) },
    field(i18n::tn!("Turbulence"), "turbulence", "turbulence", "value", (0.0, 100.0), 1.0),
    field(i18n::tn!("Turbulence: time factor"), "turbulenceTimeScale", "turbulence", "timeScale", (0.0, 100.0), 0.5),
    field(i18n::tn!("Turbulence: pulse duration"), "turbulencePulseDuration", "turbulence", "pulseDuration", (0.0, 100.0), 2.0),
    field(i18n::tn!("Turbulence: frequency"), "turbulenceFrequency", "turbulence", "frequency", (0.0, 100.0), 1.0),
    PresetField { integer: true, ..field(i18n::tn!("Impacts"), "maxBounces", "general", "maxBounces", (0.0, 5.0), 0.0) },
    field(i18n::tn!("Impact: randomness"), "bounceRandomFactor", "general", "bounceRandomFactor", (0.0, 10.0), 1.0),
    field(i18n::tn!("Impact: bounce"), "bounceRestitution", "general", "bounceRestitution", (0.0, 1.0), 0.25),
];

impl PresetKind {
    pub const ALL: [PresetKind; 2] = [PresetKind::Clouds, PresetKind::Rain];

    pub fn fields(self) -> &'static [PresetField] {
        match self {
            PresetKind::Clouds => &CLOUDS,
            PresetKind::Rain => &RAIN,
        }
    }

    fn section(self) -> &'static str {
        match self {
            PresetKind::Clouds => "weather/clouds/presets",
            PresetKind::Rain => "weather/rain/presets",
        }
    }
}

/// Wetterlage einer Jahreszeit (`<variation>`).
#[derive(Clone, Debug, PartialEq)]
pub struct WeatherVariation {
    pub clouds: String,
    pub rain: String,
    /// km/h
    pub wind: f32,
}

/// Höhennebel einer Jahreszeit, jeweils kleinster und größter Wert.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeightFog {
    pub density: (f32, f32),
    /// Oberkante (m über Null); `None`, wenn `<maxHeight>` fehlt.
    pub max_height: Option<(f32, f32)>,
}

/// Oberkante, wenn `maxHeight` kein `max` hat. [V MapToolkitEnvironment.lua]
const DEFAULT_FOG_HEIGHT: f32 = 550.0;

type EditKey = (PresetKind, String, &'static str);

#[derive(Clone)]
pub struct EnvironmentXml {
    pub path: PathBuf,
    doc: Document,
    edits: BTreeMap<EditKey, f32>,
}

fn descend(doc: &Document, from: NodeId, path: &str) -> Option<NodeId> {
    path.split('/').try_fold(from, |n, tag| doc.find(n, tag))
}

fn number(doc: &Document, n: NodeId, name: &str) -> Option<f32> {
    doc.get_raw(n, name)?.trim().parse().ok().filter(|v: &f32| v.is_finite())
}

/// Höchstens sechs Nachkommastellen, wie die Werte im Basegame.
fn format_number(v: f32) -> String {
    let s = format!("{:.6}", v);
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

impl EnvironmentXml {
    pub fn load(path: &Path) -> Result<EnvironmentXml> {
        let doc = crate::document::load_xml(path)?;
        if doc.tag(doc.root()) != "environment" {
            return Err(SceneError::Invalid(t!("{}: not an environment XML (root <{}>)", path.display(), doc.tag(doc.root()))));
        }
        Ok(EnvironmentXml { path: path.to_path_buf(), doc, edits: BTreeMap::new() })
    }

    pub fn doc(&self) -> &Document {
        &self.doc
    }

    pub fn latitude(&self) -> Option<f32> {
        let e = self.doc.find(self.doc.root(), "latitude")?;
        self.doc.element_text(e)?.trim().parse().ok().filter(|v: &f32| v.abs() <= 90.0)
    }

    fn preset(&self, kind: PresetKind, id: &str) -> Option<NodeId> {
        let section = descend(&self.doc, self.doc.root(), kind.section())?;
        self.doc.children(section).find(|&p| self.doc.tag(p) == "preset" && self.doc.get(p, "id").as_deref() == Some(id))
    }

    /// Namen der Voreinstellungen in Dateireihenfolge.
    pub fn presets(&self, kind: PresetKind) -> Vec<String> {
        let Some(section) = descend(&self.doc, self.doc.root(), kind.section()) else { return Vec::new() };
        self.doc.children(section).filter(|&p| self.doc.tag(p) == "preset").filter_map(|p| self.doc.get(p, "id").map(|v| v.into_owned())).collect()
    }

    /// Attribut des `<preset>`-Elements selbst (`typeId`, `rainfallScale`, `envMapCloudProbeIndex`, …).
    pub fn preset_attribute(&self, kind: PresetKind, id: &str, name: &str) -> Option<String> {
        self.doc.get(self.preset(kind, id)?, name).map(|v| v.into_owned())
    }

    fn stored(&self, kind: PresetKind, id: &str, f: &PresetField) -> Option<f32> {
        let el = descend(&self.doc, self.preset(kind, id)?, f.path)?;
        match f.component {
            None => number(&self.doc, el, f.attribute),
            Some(i) => self.doc.get_raw(el, f.attribute)?.split_ascii_whitespace().nth(i)?.parse().ok(),
        }
    }

    /// Wert einer Voreinstellung samt ungespeicherter Änderung; `None` = nicht in der Datei (es gilt `field.default`).
    pub fn value(&self, kind: PresetKind, id: &str, field: &'static PresetField) -> Option<f32> {
        self.edits.get(&(kind, id.to_string(), field.key)).copied().or_else(|| self.stored(kind, id, field))
    }

    /// Ändert einen Wert (nur im Speicher). Werte außerhalb des Bereichs werden begrenzt.
    pub fn set_value(&mut self, kind: PresetKind, id: &str, field: &'static PresetField, value: f32) -> Result<()> {
        if self.preset(kind, id).is_none() {
            return Err(SceneError::Invalid(t!("Preset “{id}” is missing in the environment.xml")));
        }
        if !value.is_finite() {
            return Err(SceneError::Invalid(t!("{}: not a valid number", field.key)));
        }
        let stored = self.stored(kind, id, field);
        // Originalwerte dürfen außerhalb der Reglergrenzen liegen
        let same = |v: f32| stored.is_some_and(|s| format_number(s) == format_number(v));
        let mut v = if same(value) { value } else { value.clamp(field.range.0, field.range.1) };
        if field.integer {
            v = v.round();
        }
        let key = (kind, id.to_string(), field.key);
        if same(v) {
            self.edits.remove(&key);
        } else {
            self.edits.insert(key, v);
        }
        Ok(())
    }

    pub fn is_dirty(&self) -> bool {
        !self.edits.is_empty()
    }

    pub fn is_changed(&self, kind: PresetKind, id: &str) -> bool {
        self.edits.keys().any(|(k, i, _)| *k == kind && i == id)
    }

    /// Änderungen einer Voreinstellung verwerfen.
    pub fn revert(&mut self, kind: PresetKind, id: &str) {
        self.edits.retain(|(k, i, _), _| !(*k == kind && i == id));
    }

    /// Alle Änderungen verwerfen.
    pub fn revert_all(&mut self) {
        self.edits.clear();
    }

    /// Schreibt die Änderungen in die Datei auf der Platte (nicht in geschützte Ordner). Was andere Programme dort
    /// inzwischen geändert haben, bleibt erhalten.
    pub fn save(&mut self, paths: &PathConfig) -> Result<()> {
        if paths.is_protected(&self.path) {
            return Err(SceneError::ProtectedPath(self.path.clone()));
        }
        let mut fresh = EnvironmentXml::load(&self.path)?;
        let unit = fresh.doc.detect_indent_unit().unwrap_or_else(|| "    ".into());
        fresh.doc.set_indent_unit(&unit);
        for ((kind, id, key), &value) in &self.edits {
            let field = kind.fields().iter().find(|f| f.key == *key).expect("bekanntes Feld");
            fresh.write(*kind, id, field, value)?;
        }
        crate::document::save_xml(&fresh.doc, &self.path, paths)?;
        *self = fresh;
        Ok(())
    }

    fn write(&mut self, kind: PresetKind, id: &str, f: &PresetField, value: f32) -> Result<()> {
        let mut el = self.preset(kind, id).ok_or_else(|| SceneError::Invalid(t!("Preset “{id}” is missing in {}", self.path.display())))?;
        for tag in f.path.split('/') {
            el = match self.doc.find(el, tag) {
                Some(c) => c,
                None => {
                    let c = self.doc.create_element(tag);
                    self.doc.append_child(el, c)?;
                    c
                }
            };
        }
        let text = match f.component {
            None => format_number(value),
            Some(i) => {
                let old = self.doc.get_raw(el, f.attribute).unwrap_or("0 0 0").to_string();
                let mut parts: Vec<String> = old.split_ascii_whitespace().map(str::to_string).collect();
                parts.resize(3, "0".into());
                parts[i] = format_number(value);
                parts.join(" ")
            }
        };
        self.doc.set(el, f.attribute, &text);
        Ok(())
    }

    fn season(&self, season: Season) -> Option<NodeId> {
        let weather = self.doc.find(self.doc.root(), "weather")?;
        self.doc.children(weather).find(|&s| self.doc.tag(s) == "season" && self.doc.get(s, "name").as_deref() == Some(season.key()))
    }

    /// Erste Wetterlage der Jahreszeit für dieses Wetter; ohne sie die einer anderen Jahreszeit (Schnee im Sommer).
    pub fn weather(&self, season: Season, weather: Weather) -> Option<WeatherVariation> {
        let doc = &self.doc;
        let of = |s: Season| {
            let object = doc.children(self.season(s)?).find(|&o| doc.tag(o) == "object" && doc.get(o, "typeName").as_deref() == Some(weather.key()))?;
            let v = doc.find(object, "variation")?;
            let preset = |tag| doc.find(v, tag).and_then(|e| doc.get(e, "presetId")).map(|v| v.into_owned()).unwrap_or_default();
            Some(WeatherVariation { clouds: preset("clouds"), rain: preset("rain"), wind: doc.find(v, "wind").and_then(|w| number(doc, w, "speed")).unwrap_or(0.0) })
        };
        of(season).or_else(|| Season::ALL.into_iter().find_map(of))
    }

    pub fn height_fog(&self, season: Season) -> Option<HeightFog> {
        let e = descend(&self.doc, self.season(season)?, "fog/heightFog")?;
        let span = |tag: &str, default: f32| {
            let el = self.doc.find(e, tag)?;
            let max = number(&self.doc, el, "max").unwrap_or(default);
            Some((number(&self.doc, el, "min").unwrap_or(max), max))
        };
        Some(HeightFog { density: span("groundLevelDensity", 0.0).unwrap_or_default(), max_height: span("maxHeight", DEFAULT_FOG_HEIGHT) })
    }

    /// Jahreszeiten, deren Höhennebel ganz unter dem tiefsten Punkt des Geländes liegt und deshalb nie zu sehen ist, mit
    /// der Oberkante des Nebels.
    pub fn fog_below_terrain(&self, lowest: f32) -> Vec<(Season, f32)> {
        let below = |s: Season| self.height_fog(s)?.max_height.map(|h| (s, h.1)).filter(|&(_, h)| lowest > h);
        Season::ALL.into_iter().filter_map(below).collect()
    }

    /// Ordner der Umgebungsbilder und ihre Uhrzeiten.
    pub fn probes(&self) -> Option<(String, Vec<f32>)> {
        let e = descend(&self.doc, self.doc.root(), "lighting/envMap")?;
        let times = self.doc.children(e).filter(|&p| self.doc.tag(p) == "timeProbe").filter_map(|p| number(&self.doc, p, "timeHours")).collect();
        Some((self.doc.get(e, "basePath")?.into_owned(), times))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const XML: &str = "\u{feff}<?xml version=\"1.0\" encoding=\"utf-8\" standalone=\"no\" ?>\r\n<environment  dayNightCycle='true'>\r\n    <latitude>47.5</latitude>\r\n    <!-- bleibt: ä -->\r\n    <eigenes foo=\"1\"/>\r\n    <weather>\r\n        <clouds><presets>\r\n            <preset id=\"A\" envMapCloudProbeIndex=\"2\">\r\n                <cloudType type=\"15\" precipitation=\"0\"  densityScale=\"0.01\" >\r\n                    <curlNoise tiling=\"4096\" hHeightFractionModifier=\"1\"/>\r\n                </cloudType>\r\n                <globalCoverage><noise0 weight=\"0.314507\"/></globalCoverage>\r\n            </preset>\r\n            <preset id=\"B\"/>\r\n        </presets></clouds>\r\n        <rain><presets><preset id=\"R\" typeId=\"RAIN\"><general spawnVelocity=\"0.0 -8.0 0.0\"/></preset></presets></rain>\r\n        <season name=\"summer\"><object typeName=\"RAIN\"><variation><clouds presetId=\"A\"/><rain presetId=\"R\"/><wind speed=\"38\"/></variation></object>\r\n            <fog><heightFog><groundLevelDensity min=\"0.05\" max=\"0.2\"/><maxHeight min=\"20\" max=\"60\"/></heightFog></fog></season>\r\n        <season name=\"winter\"><fog><heightFog><maxHeight/></heightFog></fog></season>\r\n    </weather>\r\n</environment>\r\n";

    fn temp(name: &str, text: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("betterGE_environment_{name}_{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let p = dir.join("environment.xml");
        std::fs::write(&p, text).unwrap();
        p
    }

    fn free() -> PathConfig {
        PathConfig { data_dir: "C:/nirgends/data".into(), protected_dirs: vec!["C:/nirgends".into()] }
    }

    fn get(kind: PresetKind, key: &str) -> &'static PresetField {
        kind.fields().iter().find(|f| f.key == key).unwrap()
    }

    #[test]
    fn only_edited_values_change_in_the_file() {
        use PresetKind::*;
        let p = temp("edit", XML);
        let mut x = EnvironmentXml::load(&p).unwrap();
        assert_eq!((x.latitude(), x.presets(Clouds), x.presets(Rain)), (Some(47.5), vec!["A".to_string(), "B".into()], vec!["R".to_string()]));
        x.save(&free()).unwrap();
        assert_eq!(std::fs::read(&p).unwrap(), XML.as_bytes(), "ohne Änderung byte-identisch");
        x.set_value(Clouds, "A", get(Clouds, "noise0Weight"), 0.25).unwrap();
        x.set_value(Clouds, "A", get(Clouds, "type"), 3.4).unwrap();
        x.set_value(Rain, "R", get(Rain, "spawnVelocityY"), -9.5).unwrap();
        assert_eq!(x.value(Clouds, "A", get(Clouds, "type")), Some(3.0));
        assert!(x.is_changed(Clouds, "A") && !x.is_changed(Clouds, "B") && x.is_dirty());
        assert_eq!(std::fs::read(&p).unwrap(), XML.as_bytes(), "nie von selbst gespeichert");
        x.save(&free()).unwrap();
        let expected = XML.replace("0.314507", "0.25").replace("type=\"15\"", "type=\"3\"").replace("0.0 -8.0 0.0", "0.0 -9.5 0.0");
        assert_eq!(std::fs::read_to_string(&p).unwrap(), expected);
        assert!(!x.is_dirty());
        assert_eq!(x.value(Clouds, "A", get(Clouds, "noise0Weight")), Some(0.25));
    }

    #[test]
    fn edits_can_be_discarded_and_missing_elements_are_created() {
        use PresetKind::*;
        let p = temp("discard", XML);
        let mut x = EnvironmentXml::load(&p).unwrap();
        let (w, c) = (get(Clouds, "noise0Weight"), get(Clouds, "cirrusCoverage"));
        x.set_value(Clouds, "A", w, 0.9).unwrap();
        x.set_value(Clouds, "A", w, 0.314507).unwrap();
        assert!(!x.is_dirty(), "zurück auf den alten Wert ist keine Änderung");
        x.set_value(Clouds, "A", w, 7.0).unwrap();
        assert_eq!(x.value(Clouds, "A", w), Some(1.0), "auf den Bereich begrenzt");
        x.set_value(Clouds, "B", c, 0.5).unwrap();
        x.revert(Clouds, "A");
        assert_eq!((x.value(Clouds, "A", w), x.value(Clouds, "B", c)), (Some(0.314507), Some(0.5)));
        assert!(x.set_value(Clouds, "fehlt", c, 0.1).is_err() && x.set_value(Clouds, "B", c, f32::NAN).is_err());
        // Fremde Änderung an der Datei bleibt beim Speichern erhalten
        std::fs::write(&p, XML.replace("foo=\"1\"", "foo=\"2\"")).unwrap();
        x.save(&free()).unwrap();
        let text = std::fs::read_to_string(&p).unwrap();
        assert!(text.contains("foo=\"2\"") && text.contains("<cirrusCoverage weight=\"0.5\"/>"), "{text}");
        x.set_value(Clouds, "B", c, 0.7).unwrap();
        x.revert_all();
        assert_eq!(x.value(Clouds, "B", c), Some(0.5));
    }

    #[test]
    fn protected_and_foreign_files_are_refused() {
        let p = temp("protected", XML);
        let mut x = EnvironmentXml::load(&p).unwrap();
        x.set_value(PresetKind::Clouds, "B", get(PresetKind::Clouds, "cirrusCoverage"), 0.5).unwrap();
        let paths = PathConfig { data_dir: p.parent().unwrap().into(), protected_dirs: vec![p.parent().unwrap().into()] };
        assert!(matches!(x.save(&paths), Err(SceneError::ProtectedPath(_))) && x.is_dirty());
        assert_eq!(std::fs::read(&p).unwrap(), XML.as_bytes());
        assert!(EnvironmentXml::load(&temp("foreign", "<map/>")).is_err());
    }

    #[test]
    fn weather_and_fog_by_season() {
        let x = EnvironmentXml::load(&temp("season", XML)).unwrap();
        let rain = WeatherVariation { clouds: "A".into(), rain: "R".into(), wind: 38.0 };
        assert_eq!(x.weather(Season::Summer, Weather::Rain), Some(rain.clone()));
        assert_eq!(x.weather(Season::Winter, Weather::Rain), Some(rain), "sonst die einer anderen Jahreszeit");
        assert_eq!(x.weather(Season::Summer, Weather::Snow), None);
        assert_eq!(x.height_fog(Season::Summer), Some(HeightFog { density: (0.05, 0.2), max_height: Some((20.0, 60.0)) }));
        assert_eq!(x.height_fog(Season::Autumn), None);
        assert_eq!(x.fog_below_terrain(59.0), vec![]);
        assert_eq!(x.fog_below_terrain(61.0), vec![(Season::Summer, 60.0)]);
        assert_eq!(x.fog_below_terrain(551.0), vec![(Season::Summer, 60.0), (Season::Winter, 550.0)]);
    }
}
