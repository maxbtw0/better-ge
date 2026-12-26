//! `<animatedObjects>` einer Placeable-XML: lesen, Keyframes aufnehmen, abspielen.
//!
//! Format (Basegame FS25, `shared/xml/schema/animatedObjects.xsd`):
//! ```xml
//! <animatedObject saveId="door01">
//!     <animation duration="1.5">                      <!-- Sekunden -->
//!         <part node="door01">                        <!-- i3dMapping-ID -->
//!             <keyFrame time="0" rotation="0 0 0"/>   <!-- time relativ, größter = Ende -->
//!             <keyFrame time="1" rotation="0 150 0"/> <!-- absolute lokale Werte, Grad -->
//!         </part>
//!     </animation>
//!     <controls triggerNode="triggerDoor01" posAction="ACTIVATE_HANDTOOL" posText="action_openDoor" negText="action_closeDoor"/>
//!     <sounds>
//!         <moving linkNode="door01" template="woodDoorSqueaksSmall"/>
//!         <posEnd linkNode="door01" template="woodDoorOpen"/>
//!         <negEnd linkNode="door01" template="woodDoorCloseRandom"/>
//!     </sounds>
//! </animatedObject>
//! ```
//! Fehlt einem Keyframe ein Kanal (rotation/translation/scale), gilt der Wert des Nodes in der i3d.
//! Keyframe-Zeiten sind relative Einheiten: Die Animation (0..1, × duration Sekunden) wird auf den größten
//! Keyframe des Objekts skaliert. Bavarian Cowshed Door05 nutzt 0–3 (Griff 0–1, Tür 1–2, Griff 2–3),
//! pigBarn 0–1.2, das Basegame meist 0–1. Hypothese (Spieltest offen): zwischen Keyframes linear
//! (Euler-Winkel komponentenweise), vor dem ersten/nach dem letzten Keyframe dessen Wert, Sichtbarkeit springt.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anim::Animation;
use glam::Vec3;
use i3dxml::{Document, NodeId};

use super::{fmt_num, fmt_vec, PlaceableXml};
use crate::animation::posed;
use crate::math::{parse_vec3, Transform};
use crate::{MapDocument, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Sound-Templates aus den Basegame-Placeables (Häufigkeit absteigend) als Vorschläge.
pub const SOUND_TEMPLATES: &[&str] = &[
    "woodDoorOpen", "metalDoorsOpen", "woodDoorCloseRandom", "woodDoorSqueaksSmall", "fenceMetalOpen", "fenceMetalClose",
    "fenceMetalLoop", "metalDoorsClose", "fenceOpen", "fenceLoop", "fenceClose", "slidingGateMetalClose", "woodDoorClose",
    "slidingGateMetalOpen", "metalDoorCloseRandom", "metalDoorsLoop", "woodDoorSqueaksLarge", "slidingGateMetalLoop",
    "woodBigDoorLoop", "glassDoorLoop", "slidingGateWoodLoop", "plasticDoorOpen", "rollingGarageDoor", "metalDoorSqueaksSmall",
    "woodDoorSqueaksMedium", "latchSmall", "woodDoorClose02", "plasticDoorClose", "hingeMedium", "vectorLoop",
];

/// Texte der Aktion (posText/negText) aus dem Basegame.
pub const CONTROL_TEXTS: &[(&str, &str)] = &[
    ("action_openDoor", "action_closeDoor"),
    ("action_openGate", "action_closeGate"),
    ("action_openCover", "action_closeCover"),
];

/// Sound-Ereignisse: (Tag, Beschriftung).
pub const SOUND_KINDS: &[(&str, &str)] = &[("moving", i18n::tn!("Movement (loop)")), ("posEnd", i18n::tn!("Open (end)")), ("negEnd", i18n::tn!("Closed (end)"))];

#[derive(Clone, Debug)]
pub struct AnimatedObject {
    pub el: NodeId,
    pub save_id: String,
    /// `<animation>`-Element (fehlt bei kaputten Einträgen).
    pub animation: Option<NodeId>,
    /// Sekunden (Standard 3).
    pub duration: f32,
    pub initial_time: f32,
    pub parts: Vec<Part>,
    pub clips: Vec<Clip>,
    pub controls: Controls,
    pub sounds: Vec<Sound>,
}

#[derive(Clone, Debug)]
pub struct Part {
    pub el: NodeId,
    pub node: String,
    pub keys: Vec<Key>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Key {
    pub el: NodeId,
    /// 0..1 (Anteil an `duration`).
    pub time: f32,
    pub rotation: Option<Vec3>,
    pub translation: Option<Vec3>,
    pub scale: Option<Vec3>,
    pub visibility: Option<bool>,
}

/// i3d-Animation (`<clip>`) aus der i3d des Gebäudes oder einer eigenen Datei, siehe [`clip_poses`].
#[derive(Clone, Debug)]
pub struct Clip {
    pub el: NodeId,
    pub root_node: String,
    pub name: String,
    pub filename: String,
}

#[derive(Clone, Debug, Default)]
pub struct Controls {
    pub el: Option<NodeId>,
    pub trigger: Option<String>,
    pub pos_action: Option<String>,
    pub pos_text: Option<String>,
    pub neg_text: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Sound {
    pub el: NodeId,
    /// `moving`, `posEnd`, `negEnd` (oder andere Tags aus der XML).
    pub kind: String,
    pub link_node: Option<String>,
    pub template: Option<String>,
}

fn get(doc: &Document, el: NodeId, name: &str) -> Option<String> {
    doc.get(el, name).map(|s| s.into_owned()).filter(|s| !s.trim().is_empty())
}

fn get_f32(doc: &Document, el: NodeId, name: &str) -> Option<f32> {
    doc.get(el, name)?.trim().parse().ok()
}

fn get_vec(doc: &Document, el: NodeId, name: &str) -> Option<Vec3> {
    doc.get(el, name).map(|s| parse_vec3(&s, Vec3::ZERO))
}

fn get_bool(doc: &Document, el: NodeId, name: &str) -> Option<bool> {
    match doc.get(el, name)?.trim() {
        "true" | "1" => Some(true),
        "false" | "0" => Some(false),
        _ => None,
    }
}

/// `<animatedObjects>`-Abschnitt.
pub fn section(doc: &Document) -> Option<NodeId> {
    doc.find(doc.root(), "animatedObjects")
}

/// Alle Animated Objects der XML.
pub fn animated_objects(doc: &Document) -> Vec<AnimatedObject> {
    let Some(s) = section(doc) else { return Vec::new() };
    doc.children(s).filter(|&c| doc.tag(c) == "animatedObject").map(|el| parse_object(doc, el)).collect()
}

fn parse_object(doc: &Document, el: NodeId) -> AnimatedObject {
    let animation = doc.find(el, "animation");
    let mut parts = Vec::new();
    let mut clips = Vec::new();
    if let Some(a) = animation {
        for c in doc.children(a) {
            match doc.tag(c) {
                "part" => parts.push(Part { el: c, node: get(doc, c, "node").unwrap_or_default(), keys: parse_keys(doc, c) }),
                "clip" => clips.push(Clip {
                    el: c,
                    root_node: get(doc, c, "rootNode").unwrap_or_default(),
                    name: get(doc, c, "name").unwrap_or_default(),
                    filename: get(doc, c, "filename").unwrap_or_default(),
                }),
                _ => {}
            }
        }
    }
    let controls = doc
        .find(el, "controls")
        .map(|c| Controls {
            el: Some(c),
            trigger: get(doc, c, "triggerNode"),
            pos_action: get(doc, c, "posAction"),
            pos_text: get(doc, c, "posText"),
            neg_text: get(doc, c, "negText"),
        })
        .unwrap_or_default();
    let sounds = doc
        .find(el, "sounds")
        .map(|s| doc.children(s).map(|c| Sound { el: c, kind: doc.tag(c).to_string(), link_node: get(doc, c, "linkNode"), template: get(doc, c, "template") }).collect())
        .unwrap_or_default();
    AnimatedObject {
        el,
        save_id: get(doc, el, "saveId").unwrap_or_default(),
        animation,
        duration: animation.and_then(|a| get_f32(doc, a, "duration")).unwrap_or(3.0),
        initial_time: animation.and_then(|a| get_f32(doc, a, "initialTime")).unwrap_or(0.0),
        parts,
        clips,
        controls,
        sounds,
    }
}

fn parse_keys(doc: &Document, part: NodeId) -> Vec<Key> {
    let mut keys: Vec<Key> = doc
        .children(part)
        .filter(|&c| doc.tag(c) == "keyFrame")
        .map(|c| Key {
            el: c,
            time: get_f32(doc, c, "time").unwrap_or(0.0),
            rotation: get_vec(doc, c, "rotation"),
            translation: get_vec(doc, c, "translation"),
            scale: doc.get(c, "scale").map(|s| parse_vec3(&s, Vec3::ONE)),
            visibility: get_bool(doc, c, "visibility"),
        })
        .collect();
    keys.sort_by(|a, b| a.time.total_cmp(&b.time));
    keys
}

impl AnimatedObject {
    /// Größte Keyframe-Zeit (entspricht 100 % der Animation); 1 ohne Keyframes.
    pub fn time_scale(&self) -> f32 {
        let max = self.parts.iter().flat_map(|p| p.keys.iter().map(|k| k.time)).fold(0.0f32, f32::max);
        if max > 1e-6 { max } else { 1.0 }
    }

    /// Zeitpunkte aller Keyframes als Anteil (0..1) der Animation, sortiert und ohne Dubletten.
    pub fn key_times(&self) -> Vec<f32> {
        let scale = self.time_scale();
        let mut t: Vec<f32> = self.parts.iter().flat_map(|p| p.keys.iter().map(|k| k.time / scale)).collect();
        t.sort_by(f32::total_cmp);
        t.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
        t
    }
}

// ------------------------------------------------------------------------------------------------ Abspielen

fn channel(keys: &[Key], t: f32, get: impl Fn(&Key) -> Option<Vec3>) -> Option<Vec3> {
    let ks: Vec<(f32, Vec3)> = keys.iter().filter_map(|k| Some((k.time, get(k)?))).collect();
    let (first, last) = (ks.first()?, ks.last()?);
    if t <= first.0 {
        return Some(first.1);
    }
    if t >= last.0 {
        return Some(last.1);
    }
    let i = ks.iter().position(|k| k.0 > t)?;
    let (a, b) = (ks[i - 1], ks[i]);
    let f = if b.0 > a.0 { (t - a.0) / (b.0 - a.0) } else { 1.0 };
    Some(a.1.lerp(b.1, f))
}

/// Pose eines Parts zur Keyframe-Zeit `t` (Einheit der XML, siehe [`AnimatedObject::time_scale`]).
/// `base`/`base_visible`: Zustand in der i3d.
pub fn sample(part: &Part, t: f32, base: Transform, base_visible: bool) -> (Transform, bool) {
    let tr = Transform {
        translation: channel(&part.keys, t, |k| k.translation).unwrap_or(base.translation),
        rotation_deg: channel(&part.keys, t, |k| k.rotation).unwrap_or(base.rotation_deg),
        scale: channel(&part.keys, t, |k| k.scale).unwrap_or(base.scale),
    };
    let vis: Vec<(f32, bool)> = part.keys.iter().filter_map(|k| Some((k.time, k.visibility?))).collect();
    let visible = match vis.iter().rev().find(|k| k.0 <= t + 1e-6).or(vis.first()) {
        Some(k) => k.1,
        None => base_visible,
    };
    (tr, visible)
}

/// Posen aller auflösbaren Parts eines Animated Objects bei `t` (0..1 der Animation, für
/// [`MapDocument::set_preview_pose`]).
pub fn poses(map: &MapDocument, x: &PlaceableXml, obj: &AnimatedObject, t: f32) -> Vec<(NodeId, Transform, bool)> {
    let t = t.clamp(0.0, 1.0) * obj.time_scale();
    obj.parts
        .iter()
        .filter_map(|p| {
            let n = x.node(map, &p.node)?;
            let (tr, vis) = sample(p, t, map.local_transform(n), map.own_visibility(n));
            Some((n, tr, vis))
        })
        .collect()
}

/// i3d samt Animation, auf die ein `<clip filename>` verweist.
pub struct ClipSource {
    scene: MapDocument,
    animation: Arc<Animation>,
}

impl ClipSource {
    /// Datei zu `filename`: `$data/…` oder relativ zum Mod-Ordner der Gebäude-XML (ohne `modDesc.xml` zu deren Ordner).
    pub fn path(map: &MapDocument, x: &PlaceableXml, filename: &str) -> PathBuf {
        let folder = crate::paths::mod_root(&x.path).or_else(|| x.path.parent().map(Path::to_path_buf)).unwrap_or_default();
        map.path_config().resolve(&folder, filename)
    }

    pub fn load(path: &Path, paths: &crate::PathConfig) -> Result<ClipSource> {
        let mut scene = MapDocument::open_with(path, crate::OpenOptions { paths: paths.clone(), load_shapes: false })?;
        let animation = scene.open_animation()?.cloned();
        let animation = animation.ok_or_else(|| SceneError::Invalid(t!("{} has no animation", path.display())))?;
        Ok(ClipSource { scene, animation })
    }
}

/// Weg von `from` zu `to`: Schritte nach oben, dann Kind-Positionen nach unten.
fn way(map: &MapDocument, from: NodeId, to: NodeId) -> Option<(usize, Vec<usize>)> {
    let up: Vec<NodeId> = std::iter::successors(Some(from), |&n| map.parent(n)).collect();
    let mut down = Vec::new();
    let mut n = to;
    loop {
        if let Some(i) = up.iter().position(|&u| u == n) {
            down.reverse();
            return Some((i, down));
        }
        let parent = map.parent(n)?;
        down.push(map.children_iter(parent).position(|c| c == n)?);
        n = parent;
    }
}

fn walk(map: &MapDocument, from: NodeId, (up, down): &(usize, Vec<usize>)) -> Option<NodeId> {
    let start = (0..*up).try_fold(from, |n, _| map.parent(n))?;
    down.iter().try_fold(start, |n, &i| map.children_iter(n).nth(i))
}

/// Posen eines Clips bei `t` (0..1 der Animation; der Clip läuft dabei wie im Spiel einmal ganz durch).
///
/// Ohne `source` gehört der Clip zur i3d des Gebäudes (`map.open_animation()` vorher aufrufen). Sonst werden die Nodes der
/// fremden i3d nach ihrer Lage im Baum übertragen, ausgehend vom Node der ersten Spur = `rootNode`. Das trifft bei
/// allen Clips des Basegames, dass die Engine genauso zuordnet, ist Hypothese (`docs/format/i3d-anim.md`).
pub fn clip_poses(map: &MapDocument, x: &PlaceableXml, clip: &Clip, source: Option<&ClipSource>, t: f32) -> Result<Vec<(NodeId, Transform, bool)>> {
    let fail = |what: String| SceneError::Invalid(t!("Clip “{}”: {what}", clip.name));
    let root = x.node(map, &clip.root_node).ok_or_else(|| fail(t!("rootNode “{}” not found", clip.root_node)))?;
    let animation = match source {
        Some(s) => &s.animation,
        None => map.animation().ok_or_else(|| fail(t!("the i3d has no animation").into()))?,
    };
    let data = animation.clip(&clip.name).ok_or_else(|| fail(t!("not present in the animation").into()))?;
    let time = t.clamp(0.0, 1.0) * data.duration;
    let Some(s) = source else { return Ok(map.clip_pose(data, &map.bind_clip(data), time)) };
    let binding = s.scene.bind_clip(data);
    let first = data.tracks.first().and_then(|t| binding.node(t.node_id)).ok_or_else(|| fail(t!("no tracks").into()))?;
    let nodes = data.tracks.iter().filter_map(|t| {
        let n = walk(map, root, &way(&s.scene, first, binding.node(t.node_id)?)?)?;
        Some((n, posed(map.local_transform(n), &t.sample(time)?), map.own_visibility(n)))
    });
    let nodes: Vec<_> = nodes.collect();
    if nodes.len() < data.tracks.len() {
        return Err(fail(t!("{} of {} nodes are missing below “{}”", data.tracks.len() - nodes.len(), data.tracks.len(), clip.root_node)));
    }
    Ok(nodes)
}

// --------------------------------------------------------------------------------------------- Bearbeiten

/// Abstand, unter dem zwei Keyframe-Zeiten als gleich gelten.
const SAME_TIME: f32 = 1e-4;

/// Ein Kanal eines Keyframes, den die Aufnahme setzt.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Capture {
    pub transform: Transform,
    pub visible: bool,
}

impl PlaceableXml {
    /// Neues Animated Object am Ende von `<animatedObjects>` (mit Standard-Steuerung wie im Basegame).
    pub fn add_animated_object(&mut self, save_id: &str, duration: f32) -> Result<NodeId> {
        let s = self.section(&["animatedObjects"])?;
        let doc = &mut self.doc;
        let obj = doc.create_element_with("animatedObject", &[("saveId", save_id)]);
        let anim = doc.create_element_with("animation", &[("duration", &fmt_num(duration))]);
        doc.append_child(obj, anim)?;
        let controls = doc.create_element_with(
            "controls",
            &[("posAction", "ACTIVATE_HANDTOOL"), ("posText", CONTROL_TEXTS[0].0), ("negText", CONTROL_TEXTS[0].1)],
        );
        doc.append_child(obj, controls)?;
        doc.append_child(s, obj)?;
        Ok(obj)
    }

    /// Eindeutige saveId (Basis z. B. der Node-Name).
    pub fn unique_save_id(&self, base: &str) -> String {
        let used: Vec<String> = animated_objects(&self.doc).into_iter().map(|o| o.save_id).collect();
        let mut id = base.to_string();
        let mut i = 2;
        while used.contains(&id) {
            id = format!("{base}{i:02}");
            i += 1;
        }
        id
    }

    fn animation_el(&mut self, obj: NodeId) -> Result<NodeId> {
        self.check(obj)?;
        match self.doc.find(obj, "animation") {
            Some(a) => Ok(a),
            None => {
                let a = self.doc.create_element_with("animation", &[("duration", "3")]);
                self.doc.insert_child(obj, 0, a)?;
                Ok(a)
            }
        }
    }

    pub fn set_duration(&mut self, obj: NodeId, seconds: f32) -> Result<()> {
        let a = self.animation_el(obj)?;
        self.doc.set(a, "duration", &fmt_num(seconds.max(0.01)));
        Ok(())
    }

    /// Part für einen Scene-Node holen oder anlegen (über seine Mapping-ID).
    pub fn ensure_part(&mut self, map: &MapDocument, obj: NodeId, node: NodeId) -> Result<NodeId> {
        let a = self.animation_el(obj)?;
        let existing = self
            .doc
            .children(a)
            .filter(|&c| self.doc.tag(c) == "part")
            .find(|&c| self.doc.get(c, "node").is_some_and(|r| self.node(map, &r) == Some(node)));
        if let Some(p) = existing {
            return Ok(p);
        }
        let id = self.ensure_mapping(map, node)?;
        let p = self.doc.create_element_with("part", &[("node", &id)]);
        // Parts vor Clips/sonstigem? Reihenfolge wie im Basegame frei – ans Ende.
        self.doc.append_child(a, p)?;
        Ok(p)
    }

    /// Keyframe bei `time` (Keyframe-Zeit der XML, siehe [`AnimatedObject::time_scale`]) setzen oder ersetzen: übernimmt rotation und translation (und scale ≠ 1)
    /// von `capture`; `visibility` nur, wenn `with_visibility`. Danach werden Kanäle, die in allen
    /// Keyframes des Parts gleich sind, entfernt (dann gilt der i3d-Wert, wie im Basegame üblich).
    pub fn set_key(&mut self, map: &MapDocument, obj: NodeId, node: NodeId, time: f32, capture: Capture, with_visibility: bool) -> Result<NodeId> {
        let part = self.ensure_part(map, obj, node)?;
        let time = time.max(0.0);
        let keys = parse_keys(&self.doc, part);
        let key = match keys.iter().find(|k| (k.time - time).abs() < SAME_TIME) {
            Some(k) => k.el,
            None => {
                let el = self.doc.create_element_with("keyFrame", &[("time", &fmt_num(time))]);
                let index = self.doc.children(part).filter(|&c| self.doc.tag(c) != "keyFrame" || get_f32(&self.doc, c, "time").unwrap_or(0.0) < time).count();
                self.doc.insert_child(part, index, el)?;
                el
            }
        };
        let t = capture.transform;
        self.doc.set(key, "rotation", &fmt_vec(t.rotation_deg));
        self.doc.set(key, "translation", &fmt_vec(t.translation));
        if (t.scale - Vec3::ONE).abs().max_element() > 1e-5 {
            self.doc.set(key, "scale", &fmt_vec(t.scale));
        } else {
            self.doc.remove_attr(key, "scale");
        }
        if with_visibility {
            self.doc.set(key, "visibility", if capture.visible { "true" } else { "false" });
        }
        self.prune_constant_channels(part);
        Ok(key)
    }

    /// Kanäle entfernen, die in allen (mindestens zwei) Keyframes eines Parts denselben Wert haben.
    pub fn prune_constant_channels(&mut self, part: NodeId) {
        let keys: Vec<NodeId> = self.doc.children(part).filter(|&c| self.doc.tag(c) == "keyFrame").collect();
        if keys.len() < 2 {
            return;
        }
        for (name, default) in [("rotation", Vec3::ZERO), ("translation", Vec3::ZERO), ("scale", Vec3::ONE)] {
            let vals: Vec<Option<Vec3>> = keys.iter().map(|&k| self.doc.get(k, name).map(|s| parse_vec3(&s, default))).collect();
            let all = vals.iter().all(|v| v.is_some());
            let first = vals[0];
            let constant = all && vals.iter().all(|v| v.zip(first).is_some_and(|(a, b)| (a - b).abs().max_element() < 1e-4));
            // Nur Kanäle entfernen, die die Aufnahme setzt und die nirgends variieren; mindestens ein Kanal bleibt.
            if constant {
                let others = ["rotation", "translation", "scale", "visibility"].iter().filter(|&&n| n != name).any(|n| keys.iter().any(|&k| self.doc.get(k, n).is_some()));
                if others {
                    for &k in &keys {
                        self.doc.remove_attr(k, name);
                    }
                }
            }
        }
    }

    /// Zeit eines Keyframes ändern (Keyframe-Zeit der XML); Reihenfolge im Part bleibt nach Zeit sortiert.
    pub fn set_key_time(&mut self, key: NodeId, time: f32) -> Result<()> {
        self.check(key)?;
        self.doc.set(key, "time", &fmt_num(time.max(0.0)));
        let part = self.doc.parent(key).ok_or_else(|| SceneError::Invalid(t!("Keyframe without part").into()))?;
        let mut keys: Vec<(f32, NodeId)> = self.doc.children(part).filter(|&c| self.doc.tag(c) == "keyFrame").map(|c| (get_f32(&self.doc, c, "time").unwrap_or(0.0), c)).collect();
        let order: Vec<NodeId> = keys.iter().map(|k| k.1).collect();
        keys.sort_by(|a, b| a.0.total_cmp(&b.0));
        if keys.iter().map(|k| k.1).ne(order.iter().copied()) {
            let first = self.doc.children(part).position(|c| self.doc.tag(c) == "keyFrame").unwrap_or(0);
            for (i, (_, k)) in keys.iter().enumerate() {
                self.doc.move_node(*k, part, first + i)?;
            }
        }
        Ok(())
    }

    /// Sichtbarkeit eines Keyframes setzen (`None` = Kanal entfernen).
    pub fn set_key_visibility(&mut self, key: NodeId, visible: Option<bool>) -> Result<()> {
        self.set_attr(key, "visibility", visible.map(|v| if v { "true" } else { "false" }))
    }

    /// `<controls triggerNode>` auf einen Scene-Node setzen (`None` entfernt den Trigger).
    pub fn set_trigger(&mut self, map: &MapDocument, obj: NodeId, node: Option<NodeId>) -> Result<()> {
        let c = self.controls_el(obj)?;
        match node {
            Some(n) => {
                let id = self.ensure_mapping(map, n)?;
                self.doc.set(c, "triggerNode", &id);
            }
            None => {
                self.doc.remove_attr(c, "triggerNode");
            }
        }
        Ok(())
    }

    /// posText/negText setzen.
    pub fn set_control_texts(&mut self, obj: NodeId, pos: &str, neg: &str) -> Result<()> {
        let c = self.controls_el(obj)?;
        self.doc.set(c, "posText", pos);
        self.doc.set(c, "negText", neg);
        Ok(())
    }

    fn controls_el(&mut self, obj: NodeId) -> Result<NodeId> {
        self.check(obj)?;
        match self.doc.find(obj, "controls") {
            Some(c) => Ok(c),
            None => {
                let c = self.doc.create_element_with("controls", &[("posAction", "ACTIVATE_HANDTOOL")]);
                let index = self.doc.children(obj).position(|c| self.doc.tag(c) == "sounds").unwrap_or(self.doc.children(obj).count());
                self.doc.insert_child(obj, index, c)?;
                Ok(c)
            }
        }
    }

    /// Sound eines Ereignisses (`moving`/`posEnd`/`negEnd`) setzen: linkNode und Template. Beide `None`
    /// entfernt den Eintrag.
    pub fn set_sound(&mut self, map: &MapDocument, obj: NodeId, kind: &str, link: Option<NodeId>, template: Option<&str>) -> Result<()> {
        self.check(obj)?;
        let sounds = match self.doc.find(obj, "sounds") {
            Some(s) => s,
            None => {
                let s = self.doc.create_element("sounds");
                self.doc.append_child(obj, s)?;
                s
            }
        };
        let existing = self.doc.find(sounds, kind);
        if link.is_none() && template.is_none() {
            if let Some(e) = existing {
                self.doc.remove(e)?;
            }
            return Ok(());
        }
        let el = match existing {
            Some(e) => e,
            None => {
                let e = self.doc.create_element(kind);
                let order = |t: &str| SOUND_KINDS.iter().position(|k| k.0 == t).unwrap_or(usize::MAX);
                let index = self.doc.children(sounds).filter(|&c| order(self.doc.tag(c)) <= order(kind)).count();
                self.doc.insert_child(sounds, index, e)?;
                e
            }
        };
        match link {
            Some(n) => {
                let id = self.ensure_mapping(map, n)?;
                self.doc.set(el, "linkNode", &id);
            }
            None => {
                self.doc.remove_attr(el, "linkNode");
            }
        }
        match template {
            Some(t) if !t.trim().is_empty() => self.doc.set(el, "template", t.trim()),
            _ => {
                self.doc.remove_attr(el, "template");
            }
        }
        Ok(())
    }
}
