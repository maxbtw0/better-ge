//! Lichter eines Placeables (`<lights>`): Lampen (`sharedLight`), Leuchtflächen (`lightShape`), echte Lichter
//! (`realLights`) und ihre Gruppen (`group`).
//!
//! - Eine Lampe ist eine eigene Datei (`$data/shared/assets/lights/**/*.xml`), die das Spiel an den `linkNode` hängt.
//! - `realLights/low` leuchtet bei niedriger Lichtqualität, `high` sonst. Verwiesen wird meist auf eine Gruppe.
//! - `groupIndex` zählt die `<group>`-Elemente ab 1. Eine Gruppe schaltet per Trigger, nach Uhrzeit oder nachts.
//!
//! Zahlen und Aufbau aus dem Basegame: `docs/format/placeable-xml.md`, Abschnitt „Lichter“.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use glam::{Mat3, Mat4, Vec3};
use i3dxml::{Document, NodeId};
use serde::{Deserialize, Serialize};

use super::{fmt_num, fmt_vec, PlaceableXml};
use crate::insert::Primitive;
use crate::{Command, InsertKind, MapDocument, NodeKind, OpenOptions, PathConfig, SceneError, Transform};

type Result<T> = std::result::Result<T, SceneError>;

/// Lampen des Basegames.
pub const LIGHTS_DIR: &str = "$data/shared/assets/lights";
pub const DEFAULT_LAMP: &str = "$data/shared/assets/lights/rudolfHormann/light150.xml";
/// Unterordner mit Lampen für Gebäude; die übrigen gehören zu Fahrzeugen.
const BUILDING_DIRS: [&str; 3] = ["rudolfHormann/", "terraLed/", "lizard/buildings/"];
pub const DEFAULT_GROUP_NAME: &str = "$l10n_action_placeableLightShed";
/// Schaltgeräusche für `sounds/toggle` (Basegame-Gebäude nehmen nur das erste).
pub const TOGGLE_SOUNDS: [&str; 4] = ["lizardFloodLight", "switch01", "clickShort", "clickLong"];
/// `collisionFilterGroup` und `-Mask` der Lichtschalter im Basegame (Spieler und Fahrzeuge).
const TRIGGER_FILTER: [&str; 2] = ["0x20000000", "0x110000"];
const HIGH: &str = "realLightsHigh";
const LOW: &str = "realLightsLow";
const FILL: &str = "realLightsFill";

// ------------------------------------------------------------------------------------------------ Lampentypen

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct LampType {
    /// Wie in der XML, mit `$data`.
    pub filename: String,
    /// Kurzname (`rudolfHormann/light150`).
    pub label: String,
    /// Für Gebäude gedacht.
    pub building: bool,
}

/// Kurzname einer Lampendatei.
pub fn lamp_label(filename: &str) -> String {
    let name = filename.strip_prefix(LIGHTS_DIR).unwrap_or(filename).trim_start_matches('/');
    name.strip_suffix(".xml").unwrap_or(name).to_string()
}

/// Lampen des Basegames, die für Gebäude zuerst.
pub fn lamp_types(paths: &PathConfig) -> Vec<LampType> {
    fn walk(dir: &Path, rel: &str, out: &mut Vec<LampType>) {
        for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            if e.path().is_dir() {
                walk(&e.path(), &format!("{rel}{name}/"), out);
            } else if let Some(stem) = name.strip_suffix(".xml") {
                let building = BUILDING_DIRS.iter().any(|d| rel.eq_ignore_ascii_case(d));
                out.push(LampType { filename: format!("{LIGHTS_DIR}/{rel}{name}"), label: format!("{rel}{stem}"), building });
            }
        }
    }
    let mut out = Vec::new();
    walk(&paths.resolve(Path::new(""), LIGHTS_DIR), "", &mut out);
    out.sort_by_key(|t| (!t.building, t.label.to_lowercase()));
    out
}

/// Geladene Lampe: Modell, Lichtquelle und drehbare Teile.
#[derive(Clone)]
pub struct LampModel {
    map: Arc<MapDocument>,
    /// Lichtquelle (`defaultLight`).
    light: Option<NodeId>,
    /// Drehbare Teile (`rotationNode`): Name und Node.
    turns: Vec<(String, NodeId)>,
}

/// Lampe in einer bestimmten Drehung, relativ zum `linkNode`.
#[derive(Clone, Debug, Default)]
pub struct LampPose {
    pub triangles: Vec<[Vec3; 3]>,
    pub light: Mat4,
}

/// Indexpfad `0|0|1` innerhalb einer i3d.
fn at_path(map: &MapDocument, path: &str) -> Option<NodeId> {
    let mut parts = path.split(['|', '>']).filter(|p| !p.trim().is_empty()).map(|p| p.trim().parse::<usize>().ok());
    let mut n = *map.roots().get(parts.next()??)?;
    for i in parts {
        n = *map.children(n).get(i?)?;
    }
    Some(n)
}

impl LampModel {
    /// `filename`: Lampen-XML wie in `sharedLight@filename`.
    pub fn load(filename: &str, base: &Path, paths: &PathConfig) -> Result<LampModel> {
        let path = paths.resolve(base, filename);
        let doc = crate::document::load_xml(&path)?;
        let root = doc.root();
        let invalid = |what: &str| SceneError::Invalid(format!("{}: {what}", path.display()));
        if doc.tag(root) != "light" {
            return Err(invalid("keine Lampen-XML"));
        }
        let i3d = doc.find(root, "filename").and_then(|f| doc.element_text(f)).ok_or_else(|| invalid("keine i3d angegeben"))?;
        let map = MapDocument::open_with(paths.resolve(base, i3d.trim()), OpenOptions { paths: paths.clone(), load_shapes: true })?;
        let node = |el: NodeId| at_path(&map, &doc.get(el, "node")?);
        let light = ["defaultLight", "rootNode"].iter().find_map(|t| node(doc.find(root, t)?));
        let turns = doc.children(root).filter(|&c| doc.tag(c) == "rotationNode").filter_map(|c| Some((doc.get(c, "name")?.into_owned(), node(c)?))).collect();
        Ok(LampModel { light, turns, map: Arc::new(map) })
    }

    /// Drehbare Teile mit ihrer Drehung ab Werk (Grad).
    pub fn rotations(&self) -> Vec<(String, Vec3)> {
        self.turns.iter().map(|(name, n)| (name.clone(), self.map.local_transform(*n).rotation_deg)).collect()
    }

    pub fn pose(&self, rotations: &[(String, Vec3)]) -> LampPose {
        let map = &self.map;
        let mut out = LampPose::default();
        let mut stack: Vec<(NodeId, Mat4)> = map.roots().first().map(|&n| (n, Mat4::IDENTITY)).into_iter().collect();
        while let Some((n, parent)) = stack.pop() {
            let mut t = map.local_transform(n);
            if let Some((name, _)) = self.turns.iter().find(|(_, x)| *x == n) {
                if let Some((_, r)) = rotations.iter().find(|(k, _)| k == name) {
                    t.rotation_deg = *r;
                }
            }
            let world = parent * t.matrix();
            if self.light == Some(n) {
                out.light = world;
            }
            // Fernstufen und unsichtbare Hilfsflächen weglassen
            let far = map.attr(n, "minClipDistance").and_then(|v| v.trim().parse::<f32>().ok()).is_some_and(|v| v > 0.0);
            if far || !map.own_visibility(n) {
                continue;
            }
            if let Some(mesh) = map.mesh(n).filter(|_| map.attr(n, "nonRenderable").as_deref() != Some("true")) {
                let v: Vec<Vec3> = mesh.positions.iter().map(|&p| world.transform_point3(p.into())).collect();
                out.triangles.extend(mesh.absolute_indices().chunks_exact(3).filter_map(|t| Some([*v.get(t[0] as usize)?, *v.get(t[1] as usize)?, *v.get(t[2] as usize)?])));
            }
            stack.extend(map.children_iter(n).map(|c| (c, world)));
        }
        out
    }
}

// ------------------------------------------------------------------------------------------------ Lesen

#[derive(Clone, Debug, PartialEq)]
pub struct Lamp {
    pub el: NodeId,
    pub filename: String,
    pub link: Option<String>,
    pub group: usize,
    pub color: Option<Vec3>,
    /// Gesetzte Drehungen (Grad) je `rotationNode`.
    pub rotations: Vec<(String, Vec3)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightShape {
    pub el: NodeId,
    pub node: String,
    pub group: usize,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RealLight {
    pub el: NodeId,
    pub node: String,
    pub group: usize,
    pub high: bool,
}

/// Wodurch eine Gruppe schaltet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Switch {
    /// Spieler am Trigger.
    Trigger,
    /// Feste Uhrzeiten.
    Time,
    /// Bei Dunkelheit.
    Night,
}

impl Switch {
    pub const ALL: [Switch; 3] = [Switch::Trigger, Switch::Time, Switch::Night];

    pub fn label(self) -> &'static str {
        match self {
            Switch::Trigger => "Schalter (Trigger)",
            Switch::Time => "Nach Uhrzeit",
            Switch::Night => "Nachts automatisch",
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LightGroup {
    pub el: NodeId,
    pub switch: Switch,
    pub name: Option<String>,
    pub trigger: Option<String>,
    pub times: [Option<String>; 2],
    /// Template aus `sounds/toggle`.
    pub sound: Option<String>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Lights {
    pub lamps: Vec<Lamp>,
    pub shapes: Vec<LightShape>,
    pub real: Vec<RealLight>,
    pub groups: Vec<LightGroup>,
}

fn vector(text: &str) -> Option<Vec3> {
    let v: Vec<f32> = text.split_whitespace().map(|p| p.parse().ok()).collect::<Option<_>>()?;
    (v.len() >= 3).then(|| Vec3::new(v[0], v[1], v[2]))
}

fn group_index(doc: &Document, el: NodeId) -> usize {
    doc.get(el, "groupIndex").and_then(|v| v.trim().parse().ok()).unwrap_or(1)
}

pub fn lights(doc: &Document) -> Lights {
    let mut out = Lights::default();
    let Some(section) = doc.find(doc.root(), "lights") else { return out };
    let text = |el, name| doc.get(el, name).map(|v| v.into_owned()).filter(|v| !v.trim().is_empty());
    for el in doc.children(section) {
        match doc.tag(el) {
            "sharedLight" => out.lamps.push(Lamp {
                el,
                filename: text(el, "filename").unwrap_or_default(),
                link: text(el, "linkNode"),
                group: group_index(doc, el),
                color: doc.get(el, "color").and_then(|v| vector(&v)),
                rotations: doc.children(el).filter(|&c| doc.tag(c) == "rotationNode").filter_map(|c| Some((text(c, "name")?, vector(&doc.get(c, "rotation")?)?))).collect(),
            }),
            "lightShape" => out.shapes.push(LightShape { el, node: text(el, "node").unwrap_or_default(), group: group_index(doc, el) }),
            "realLights" => {
                for level in doc.children(el) {
                    let high = doc.tag(level) == "high";
                    out.real.extend(doc.children(level).filter(|&c| doc.tag(c) == "light").map(|c| RealLight { el: c, node: text(c, "node").unwrap_or_default(), group: group_index(doc, c), high }));
                }
            }
            "group" => {
                let trigger = text(el, "triggerNode");
                let times = [text(el, "activateTime"), text(el, "deactivateTime")];
                let switch = match (&trigger, &times, text(el, "weatherRequiredFlags")) {
                    (Some(_), ..) => Switch::Trigger,
                    (_, [Some(_), _] | [_, Some(_)], _) => Switch::Time,
                    (_, _, Some(_)) => Switch::Night,
                    _ => Switch::Trigger,
                };
                let sound = doc.find(el, "sounds").and_then(|s| doc.find(s, "toggle")).and_then(|t| text(t, "template"));
                out.groups.push(LightGroup { el, switch, name: text(el, "name"), trigger, times, sound });
            }
            _ => {}
        }
    }
    out
}

/// Verweise, die im Spiel nichts bewirken oder Fehler werfen.
pub fn light_problems(map: &MapDocument, x: &PlaceableXml) -> Vec<String> {
    let l = lights(x.doc());
    let mut out = Vec::new();
    let missing = |r: &Option<String>| r.as_deref().is_none_or(|r| x.node(map, r).is_none());
    let bad = l.lamps.iter().filter(|a| missing(&a.link)).count();
    if bad > 0 {
        out.push(format!("{bad} Lampe(n) ohne gültigen linkNode"));
    }
    let bad = l.real.iter().filter(|r| x.node(map, &r.node).is_none()).count() + l.shapes.iter().filter(|s| x.node(map, &s.node).is_none()).count();
    if bad > 0 {
        out.push(format!("{bad} Real Light(s) oder Leuchtfläche(n) ohne gültigen Node"));
    }
    let used = l.lamps.iter().map(|a| a.group).chain(l.real.iter().map(|r| r.group)).chain(l.shapes.iter().map(|s| s.group));
    let mut lost: Vec<usize> = used.filter(|g| *g == 0 || *g > l.groups.len()).collect();
    lost.sort_unstable();
    lost.dedup();
    out.extend(lost.iter().map(|g| format!("Gruppe {g} gibt es nicht")));
    for (i, g) in l.groups.iter().enumerate() {
        match g.switch {
            Switch::Trigger if missing(&g.trigger) => out.push(format!("Gruppe {} hat keinen Trigger", i + 1)),
            Switch::Trigger => {
                let n = g.trigger.as_deref().and_then(|t| x.node(map, t)).expect("eben geprüft");
                if map.attr(n, "trigger").as_deref() != Some("true") {
                    out.push(format!("Gruppe {}: „{}“ ist kein Trigger", i + 1, map.name(n)));
                }
            }
            Switch::Time if g.times.iter().flatten().filter(|t| valid_time(t)).count() < 2 => out.push(format!("Gruppe {}: Uhrzeit ungültig", i + 1)),
            _ => {}
        }
        for high in [false, true] {
            let lit = |level| l.real.iter().any(|r| r.group == i + 1 && r.high == level);
            if !lit(high) && lit(!high) {
                out.push(format!("Gruppe {}: Real Lights nur für {} Lichtqualität", i + 1, if high { "niedrige" } else { "hohe" }));
            }
        }
    }
    out
}

/// `17:30`, `8:20`
pub fn valid_time(text: &str) -> bool {
    let Some((h, m)) = text.trim().split_once(':') else { return false };
    m.len() == 2 && h.parse::<u8>().is_ok_and(|h| h < 24) && m.parse::<u8>().is_ok_and(|m| m < 60)
}

// ------------------------------------------------------------------------------------------------ Schreiben

impl PlaceableXml {
    /// Neues Kind von `<lights>` in der üblichen Reihenfolge: Lampen, Leuchtflächen, Real Lights, Gruppen.
    fn add_to_lights(&mut self, tag: &str, attrs: &[(&str, &str)]) -> Result<NodeId> {
        const ORDER: [&str; 4] = ["sharedLight", "lightShape", "realLights", "group"];
        let section = self.section(&["lights"])?;
        let rank = |t: &str| ORDER.iter().position(|o| *o == t).unwrap_or(ORDER.len());
        let doc = &self.doc;
        let tags: Vec<&str> = doc.children(section).map(|c| doc.tag(c)).collect();
        // hinter das letzte gleiche Element, sonst vor das erste spätere
        let index = match tags.iter().rposition(|t| *t == tag) {
            Some(i) => i + 1,
            None => tags.iter().position(|t| rank(t) > rank(tag)).unwrap_or(tags.len()),
        };
        let el = self.doc.create_element_with(tag, attrs);
        self.doc.insert_child(section, index, el)?;
        Ok(el)
    }

    /// Neue Schaltergruppe; gibt ihre Nummer zurück.
    pub fn add_light_group(&mut self) -> Result<usize> {
        self.add_to_lights("group", &[("name", DEFAULT_GROUP_NAME)])?;
        Ok(lights(&self.doc).groups.len())
    }

    /// Entfernt eine Gruppe mit allem, was dazugehört, aus der XML. Spätere Gruppen rücken auf.
    pub fn remove_light_group(&mut self, number: usize) -> Result<()> {
        let l = lights(&self.doc);
        let group = number.checked_sub(1).and_then(|i| l.groups.get(i)).ok_or_else(|| SceneError::Invalid(format!("Gruppe {number} gibt es nicht")))?;
        let members = l.lamps.iter().map(|a| (a.el, a.group)).chain(l.shapes.iter().map(|s| (s.el, s.group))).chain(l.real.iter().map(|r| (r.el, r.group)));
        for (el, g) in members {
            if g == number {
                self.remove(el)?;
            } else if g > number {
                self.doc.set(el, "groupIndex", &(g - 1).to_string());
            }
        }
        self.remove(group.el)
    }

    pub fn set_light_group(&mut self, el: NodeId, number: usize) -> Result<()> {
        self.set_attr(el, "groupIndex", Some(&number.to_string()))
    }

    /// Art der Schaltung; Angaben der anderen Arten entfallen.
    pub fn set_light_switch(&mut self, el: NodeId, switch: Switch) -> Result<()> {
        let known = |x: &Self, k| x.doc.get(el, k).is_some();
        let keep: &[&str] = match switch {
            Switch::Trigger => &["triggerNode"],
            Switch::Time => &["activateTime", "deactivateTime"],
            Switch::Night => &["weatherRequiredFlags"],
        };
        for k in ["triggerNode", "activateTime", "deactivateTime", "weatherRequiredFlags"].iter().filter(|k| !keep.contains(k)) {
            self.set_attr(el, k, None)?;
        }
        match switch {
            Switch::Trigger => {}
            Switch::Time => {
                for (k, v) in [("activateTime", "17:30"), ("deactivateTime", "8:20")] {
                    if !known(self, k) {
                        self.set_attr(el, k, Some(v))?;
                    }
                }
            }
            Switch::Night if !known(self, "weatherRequiredFlags") => self.set_attr(el, "weatherRequiredFlags", Some("NIGHT"))?,
            Switch::Night => {}
        }
        if switch != Switch::Trigger {
            self.set_light_sound(el, None)?;
        }
        Ok(())
    }

    /// Schaltgeräusch (`None` = keines). Radien und Lautstärke wie im Basegame.
    pub fn set_light_sound(&mut self, group: NodeId, template: Option<&str>) -> Result<()> {
        self.check(group)?;
        let sounds = self.doc.find(group, "sounds");
        let Some(template) = template else {
            return sounds.map_or(Ok(()), |s| self.remove(s));
        };
        if let Some(toggle) = sounds.and_then(|s| self.doc.find(s, "toggle")) {
            return self.set_attr(toggle, "template", Some(template));
        }
        let sounds = match sounds {
            Some(s) => s,
            None => {
                let s = self.doc.create_element("sounds");
                self.doc.append_child(group, s)?;
                s
            }
        };
        let toggle = self.doc.create_element_with("toggle", &[("template", template), ("innerRadius", "50"), ("outerRadius", "100"), ("volumeScale", "0.2")]);
        self.doc.append_child(sounds, toggle)?;
        Ok(())
    }

    pub fn set_light_trigger(&mut self, map: &MapDocument, group: NodeId, node: Option<NodeId>) -> Result<()> {
        let id = node.map(|n| self.ensure_mapping(map, n)).transpose()?;
        self.set_attr(group, "triggerNode", id.as_deref())
    }

    /// Lampe je Node; wer schon eine hat, bekommt Typ und Gruppe neu. Gibt (neu, geändert) zurück.
    pub fn add_lamps(&mut self, map: &MapDocument, nodes: &[NodeId], filename: &str, group: usize) -> Result<(usize, usize)> {
        let old: Vec<(NodeId, Lamp)> = lights(&self.doc).lamps.into_iter().filter_map(|l| Some((self.node(map, l.link.as_deref()?)?, l))).collect();
        let (mut added, mut changed) = (0, 0);
        for &n in nodes {
            match old.iter().find(|(o, _)| *o == n) {
                Some((_, l)) => {
                    self.set_lamp_type(l.el, filename)?;
                    self.set_light_group(l.el, group)?;
                    changed += 1;
                }
                None => {
                    let link = self.ensure_mapping(map, n)?;
                    self.add_to_lights("sharedLight", &[("filename", filename), ("linkNode", &link), ("groupIndex", &group.to_string())])?;
                    added += 1;
                }
            }
        }
        Ok((added, changed))
    }

    /// Anderer Lampentyp. Drehungen gehören zum alten Modell und entfallen.
    pub fn set_lamp_type(&mut self, lamp: NodeId, filename: &str) -> Result<()> {
        self.check(lamp)?;
        if self.doc.get(lamp, "filename").as_deref() == Some(filename) {
            return Ok(());
        }
        let turns: Vec<NodeId> = self.doc.children(lamp).filter(|&c| self.doc.tag(c) == "rotationNode").collect();
        for t in turns {
            self.remove(t)?;
        }
        self.set_attr(lamp, "filename", Some(filename))
    }

    /// Farbe (0–1, `None` = wie die Lampe).
    pub fn set_lamp_color(&mut self, lamp: NodeId, color: Option<Vec3>) -> Result<()> {
        self.set_attr(lamp, "color", color.map(fmt_vec).as_deref())
    }

    /// Drehung eines drehbaren Teils in Grad (`None` = wie in der Lampe).
    pub fn set_lamp_rotation(&mut self, lamp: NodeId, name: &str, rotation: Option<Vec3>) -> Result<()> {
        self.check(lamp)?;
        let old = self.doc.children(lamp).find(|&c| self.doc.tag(c) == "rotationNode" && self.doc.get(c, "name").as_deref() == Some(name));
        match (old, rotation) {
            (Some(el), Some(r)) => self.set_attr(el, "rotation", Some(&fmt_vec(r))),
            (Some(el), None) => self.remove(el),
            (None, Some(r)) => {
                let el = self.doc.create_element_with("rotationNode", &[("name", name), ("rotation", &fmt_vec(r))]);
                Ok(self.doc.append_child(lamp, el)?)
            }
            (None, None) => Ok(()),
        }
    }

    /// Node als Real Light bzw. Leuchtfläche einer Gruppe eintragen, falls er dort noch fehlt.
    pub fn add_real_light(&mut self, map: &MapDocument, node: NodeId, high: bool, group: usize) -> Result<bool> {
        if lights(&self.doc).real.iter().any(|r| r.high == high && r.group == group && self.node(map, &r.node) == Some(node)) {
            return Ok(false);
        }
        let id = self.ensure_mapping(map, node)?;
        let section = self.section(&["lights"])?;
        let real = match self.doc.find(section, "realLights") {
            Some(r) => r,
            None => self.add_to_lights("realLights", &[])?,
        };
        let mut levels = [real; 2];
        for (tag, el) in ["low", "high"].into_iter().zip(&mut levels) {
            *el = match self.doc.find(real, tag) {
                Some(l) => l,
                None => {
                    let l = self.doc.create_element(tag);
                    self.doc.append_child(real, l)?;
                    l
                }
            };
        }
        let el = self.doc.create_element_with("light", &[("node", &id), ("groupIndex", &group.to_string())]);
        self.doc.append_child(levels[high as usize], el)?;
        Ok(true)
    }

    pub fn add_light_shape(&mut self, map: &MapDocument, node: NodeId, group: usize) -> Result<bool> {
        if lights(&self.doc).shapes.iter().any(|s| s.group == group && self.node(map, &s.node) == Some(node)) {
            return Ok(false);
        }
        let id = self.ensure_mapping(map, node)?;
        self.add_to_lights("lightShape", &[("node", &id), ("groupIndex", &group.to_string())])?;
        Ok(true)
    }
}

// ------------------------------------------------------------------------------------------------ Real Lights

/// Wohin der Spot einer Lampe leuchtet.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpotDirection {
    /// Senkrecht nach unten.
    #[default]
    Down,
    /// Wie die Lampe hängt (−Y ihrer Lichtquelle).
    Lamp,
    /// Schräg nach vorn, für Wandlampen (zwischen −Y und +Z).
    Forward,
}

impl SpotDirection {
    pub const ALL: [SpotDirection; 3] = [SpotDirection::Down, SpotDirection::Lamp, SpotDirection::Forward];

    pub fn label(self) -> &'static str {
        match self {
            SpotDirection::Down => "Senkrecht nach unten",
            SpotDirection::Lamp => "Wie die Lampe hängt",
            SpotDirection::Forward => "Schräg nach vorn (Wandlampe)",
        }
    }

    /// Weltrichtung zur Weltmatrix der Lichtquelle.
    pub fn world(self, light: &Mat4) -> Vec3 {
        let local = match self {
            SpotDirection::Down => return Vec3::NEG_Y,
            SpotDirection::Lamp => Vec3::NEG_Y,
            SpotDirection::Forward => Vec3::new(0.0, -1.0, 1.0),
        };
        light.transform_vector3(local).try_normalize().unwrap_or(Vec3::NEG_Y)
    }
}

/// Werte der erzeugten Lichter; Vorgaben aus dem Basegame.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct RealLightSettings {
    pub direction: SpotDirection,
    /// Abstand des Spots vor der Lampe (m).
    pub offset: f32,
    pub high_color: [f32; 3],
    pub high_range: f32,
    pub cone: f32,
    pub drop_off: f32,
    pub low_color: [f32; 3],
    pub low_range: f32,
    /// Punktlicht so weit unter der Lampe (m).
    pub low_below: f32,
    /// Schwaches Punktlicht auch bei hoher Qualität, damit Decke und Wände nicht schwarz bleiben.
    pub fill: Option<[f32; 3]>,
    pub clip_distance: f32,
}

impl Default for RealLightSettings {
    fn default() -> Self {
        Self {
            direction: SpotDirection::Down,
            offset: 0.1,
            high_color: [0.85, 0.85, 1.0],
            high_range: 10.0,
            cone: 130.0,
            drop_off: 4.0,
            low_color: [0.2; 3],
            low_range: 18.0,
            low_below: 2.5,
            fill: Some([0.07; 3]),
            clip_distance: 75.0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RealLightReport {
    pub lamps: usize,
    /// Lichter, die ein früherer Durchgang erzeugt hatte.
    pub replaced: usize,
    /// Andere Lichter in denselben Gruppen; sie bleiben.
    pub foreign: usize,
}

/// Von uns vergebener Name: Anfang und zwei Ziffern.
fn is_generated(name: &str) -> bool {
    [HIGH, LOW, FILL].iter().any(|p| name.strip_prefix(p).is_some_and(|r| r.len() >= 2 && r.bytes().all(|b| b.is_ascii_digit())))
}

/// Lokale Lage eines Lichts, das an `position` in Richtung `dir` leuchtet (Lichter leuchten entlang −Z).
fn light_transform(parent: &Mat4, position: Vec3, dir: Vec3) -> Transform {
    let inverse = parent.inverse();
    let z = -inverse.transform_vector3(dir).normalize_or(Vec3::NEG_Y);
    // Senkrecht ergibt das genau „-90 0 0“ wie im Basegame
    let x = if z.y.abs() > 0.95 { (Vec3::X - z * z.x).normalize() } else { Vec3::Y.cross(z).normalize() };
    let rotation = crate::math::euler_xyz_deg(&Mat3::from_cols(x, z.cross(x), z));
    Transform { translation: inverse.transform_point3(position), rotation_deg: rotation, scale: Vec3::ONE }
}

impl MapDocument {
    fn add_light(&mut self, parent: NodeId, name: String, kind: &str, t: Transform, color: [f32; 3], range: f32, clip: f32, cone: Option<(f32, f32)>) -> Result<NodeId> {
        let mut attrs: Vec<(String, String)> = [("name", name), ("translation", fmt_vec(t.translation))].map(|(k, v)| (k.to_string(), v)).into();
        if let Some((angle, drop)) = cone {
            attrs.extend([("rotation", fmt_vec(t.rotation_deg)), ("coneAngle", fmt_num(angle)), ("dropOff", fmt_num(drop))].map(|(k, v)| (k.to_string(), v)));
        }
        let rest = [("type", kind.to_string()), ("color", fmt_vec(color.into())), ("emitDiffuse", "true".into()), ("emitSpecular", "true".into()), ("range", fmt_num(range)), ("clipDistance", fmt_num(clip))];
        attrs.extend(rest.map(|(k, v)| (k.to_string(), v)));
        let out = self.execute(Command::CreateNode { parent: Some(parent), index: None, tag: "Light".into(), attrs })?;
        out.created.ok_or_else(|| SceneError::Invalid("Licht wurde nicht erstellt".into()))
    }

    /// Gruppe `realLights` neben den Lampen: unter `lights`, falls es das gibt, sonst eine Ebene über den Lampen.
    fn real_lights_root(&mut self, lamp: NodeId) -> Result<NodeId> {
        let ancestors: Vec<NodeId> = std::iter::successors(self.parent(lamp), |&n| self.parent(n)).filter(|&n| self.is_node(n)).collect();
        let named = ancestors.iter().find(|&&n| self.name(n).eq_ignore_ascii_case("lights"));
        let root = *named.or(ancestors.get(1)).or(ancestors.first()).unwrap_or(&lamp);
        match self.child_named(root, "realLights") {
            Some(n) => Ok(n),
            None => self.create_group("realLights", Some(root)),
        }
    }

    /// Je Lampe der Gruppe ein Spot (`high`) und ein Punktlicht (`low`), samt Transform Groups und XML-Einträgen.
    /// Ein erneuter Aufruf ersetzt die erzeugten Lichter, fremde bleiben. `light` gibt die Lichtquelle einer Lampe relativ
    /// zu ihrem `linkNode`. Ein Undo-Schritt.
    pub fn generate_real_lights(&mut self, group: usize, o: &RealLightSettings, light: impl Fn(&Lamp) -> Mat4) -> Result<RealLightReport> {
        let x = self.placeable().ok_or_else(|| SceneError::Invalid("Keine Placeable-XML zugeordnet".into()))?;
        let l = lights(x.doc());
        let mut lamps: Vec<(NodeId, Mat4)> = Vec::new();
        for a in l.lamps.iter().filter(|a| a.group == group) {
            let n = a.link.as_deref().and_then(|r| x.node(self, r)).ok_or_else(|| SceneError::Invalid("Eine Lampe hat keinen gültigen linkNode".into()))?;
            lamps.push((n, self.world_matrix(n).unwrap_or_default() * light(a)));
        }
        let Some(&(first, _)) = lamps.first() else { return Err(SceneError::Invalid(format!("Gruppe {group} hat keine Lampen"))) };
        lamps.sort_by_key(|(n, _)| self.scene_position(*n));
        // Schon eingetragene Transform Groups dieser Gruppe weiterverwenden
        let known = |high| l.real.iter().filter(|r| r.high == high && r.group == group).filter_map(|r| x.node(self, &r.node)).find(|&n| self.kind(n) == NodeKind::TransformGroup);
        let known = [known(false), known(true)];
        let mut report = RealLightReport { lamps: lamps.len(), ..Default::default() };
        self.with_transaction("Real Lights erzeugen", |m| {
            let mut targets = [first; 2];
            for (k, target) in targets.iter_mut().enumerate() {
                *target = match known[k] {
                    Some(n) => n,
                    None => {
                        let root = m.real_lights_root(first)?;
                        let suffix = if group == 1 { String::new() } else { format!("Group{group:02}") };
                        let name = format!("{}{suffix}", [LOW, HIGH][k]);
                        match m.child_named(root, &name) {
                            Some(n) => n,
                            None => m.create_group(&name, Some(root))?,
                        }
                    }
                };
            }
            let mut old: Vec<NodeId> = Vec::new();
            for &t in &targets {
                let (ours, others): (Vec<NodeId>, Vec<NodeId>) = m.children(t).into_iter().partition(|&c| m.tag(c) == "Light" && is_generated(&m.name(c)));
                report.foreign += others.len();
                old.extend(ours);
            }
            if targets[0] == targets[1] {
                return Err(SceneError::Invalid("Low und High zeigen auf dieselbe Gruppe".into()));
            }
            report.replaced = old.len();
            if !old.is_empty() {
                m.execute(Command::DeleteNodes { nodes: old })?;
            }
            let [low, high] = targets;
            let frames = targets.map(|t| m.world_matrix(t).unwrap_or_default());
            if frames.iter().any(|f| f.determinant().abs() < 1e-12) {
                return Err(SceneError::Invalid("Die Gruppe der Real Lights ist auf 0 skaliert".into()));
            }
            for (i, (_, light)) in lamps.iter().enumerate() {
                let n = i + 1;
                let dir = o.direction.world(light);
                let spot = light.w_axis.truncate() + dir * o.offset;
                let below = spot - Vec3::Y * o.low_below;
                m.add_light(high, format!("{HIGH}{n:02}"), "spot", light_transform(&frames[1], spot, dir), o.high_color, o.high_range, o.clip_distance, Some((o.cone, o.drop_off)))?;
                m.add_light(low, format!("{LOW}{n:02}"), "point", light_transform(&frames[0], below, Vec3::NEG_Y), o.low_color, o.low_range, o.clip_distance, None)?;
                if let Some(color) = o.fill {
                    m.add_light(high, format!("{FILL}{n:02}"), "point", light_transform(&frames[1], below, Vec3::NEG_Y), color, o.low_range, o.clip_distance, None)?;
                }
            }
            m.edit_placeable("Real Lights erzeugen", |x, map| {
                x.add_real_light(map, low, false, group)?;
                x.add_real_light(map, high, true, group).map(|_| ())
            })?;
            Ok(report)
        })
    }

    /// Werte der erzeugten Lichter einer Gruppe nach `o` übernehmen, etwa nach einem Undo. Richtung und Abstand des
    /// Spots stehen nicht in der i3d und bleiben.
    pub fn read_real_lights(&self, group: usize, o: &mut RealLightSettings) {
        let Some(x) = self.placeable() else { return };
        let own: Vec<NodeId> = lights(x.doc()).real.iter().filter(|r| r.group == group).filter_map(|r| x.node(self, &r.node)).flat_map(|n| self.children(n)).collect();
        let first = |prefix: &str| own.iter().copied().find(|&n| self.tag(n) == "Light" && is_generated(&self.name(n)) && self.name(n).starts_with(prefix));
        let number = |n: NodeId, name: &str, out: &mut f32| {
            if let Some(v) = self.attr(n, name).and_then(|v| v.trim().parse().ok()) {
                *out = v;
            }
        };
        let color = |n: NodeId| self.attr(n, "color").and_then(|v| vector(&v)).map(|c| c.to_array());
        let height = |n: NodeId| self.world_matrix(n).map(|m| m.w_axis.y);
        let (Some(spot), Some(point)) = (first(HIGH), first(LOW)) else { return };
        o.high_color = color(spot).unwrap_or(o.high_color);
        o.low_color = color(point).unwrap_or(o.low_color);
        number(spot, "range", &mut o.high_range);
        number(spot, "coneAngle", &mut o.cone);
        number(spot, "dropOff", &mut o.drop_off);
        number(spot, "clipDistance", &mut o.clip_distance);
        number(point, "range", &mut o.low_range);
        if let (Some(a), Some(b)) = (height(spot), height(point)) {
            o.low_below = ((a - b) * 1000.0).round() / 1000.0;
        }
        o.fill = first(FILL).and_then(color);
    }

    /// Unsichtbarer Trigger-Würfel (2 m) am Node `at` als Schalter der Gruppe. Ein Undo-Schritt, wählt ihn aus.
    pub fn create_light_trigger(&mut self, group: NodeId, at: NodeId) -> Result<NodeId> {
        let world = self.world_matrix(at).ok_or(SceneError::NotASceneNode(at))?;
        let parent = self.parent(at).filter(|&p| self.is_node(p));
        self.with_transaction("Lichtschalter anlegen", |m| {
            let node = m.insert_object(InsertKind::Primitive(Primitive::Cube))?;
            m.execute(Command::Rename { node, name: "lightTrigger".into() })?;
            // Als Kind neben `at`, damit der Trigger zum Gebäude gehört und nicht zur zweiten Wurzel wird
            m.reparent_nodes("Lichtschalter anlegen", &[(node, parent.or(Some(at)))])?;
            let place = Mat4::from_translation(world.w_axis.truncate()) * Mat4::from_scale(Vec3::splat(2.0));
            m.set_world_matrices([(node, place)])?;
            let attrs = [("static", "true"), ("trigger", "true"), ("nonRenderable", "true"), ("collisionFilterGroup", TRIGGER_FILTER[0]), ("collisionFilterMask", TRIGGER_FILTER[1])];
            for (name, value) in attrs {
                m.execute(Command::SetAttribute { node, name: name.into(), value: Some(value.into()) })?;
            }
            m.edit_placeable("Lichtschalter anlegen", |x, map| x.set_light_trigger(map, group, Some(node)))?;
            m.selection.set([node]);
            Ok(node)
        })
    }

    /// Ordner, auf den sich Pfade ohne `$data` in der Gebäude-XML beziehen: der Mod-Ordner, sonst der Ordner der XML.
    pub fn placeable_base(&self) -> PathBuf {
        let Some(x) = self.placeable() else { return self.base_dir() };
        let dir = x.path.parent().unwrap_or(Path::new(""));
        dir.ancestors().find(|d| d.join("modDesc.xml").is_file()).unwrap_or(dir).to_path_buf()
    }
}
