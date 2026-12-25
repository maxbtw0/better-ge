//! Regeln des GE (`<ProceduralPlacement>` nach `<Scene>`): Typen mit Mindestabständen, Objekte und Regeln.
//!
//! ```xml
//! <Types><Type name="smallTrees"><Distance to="smallTrees" min="2"/></Type></Types>
//! <Objects><Object type="reference" name="Oak01" fileId="7" ppType="smallTrees"/></Objects>
//! <Rules><Rule name="Wald" isMainRule="true" isEnabled="true" objectMinDistance="0" slopeStart="0" slopeEnd="90">
//!   <Script name="scatterInMask.lua"><Arg name="mask" type="mask" value="PG_Forest"/></Script>
//!   <Object id="1" objectName="Oak01" … probability="60"/>
//! </Rule></Rules>
//! ```
//! Texturen brauchen keinen Eintrag unter `<Objects>`, die Regel nennt den (Combined)Layer direkt [V mapUS].
//! Der GE wählt je Texel genau ein Objekt der Regel. Bäume, Foliage und Texturen eines Presets werden deshalb getrennte
//! `<Rule>`s; `betterGEGroup` hält sie zusammen. Das und Dichte, Flecken und Startwert stehen als
//! zusätzliche Skript-Argumente in der Regel: Der GE erhält sie beim Speichern, eigene Attribute an `<Rule>` verwirft er
//! [V T28].

use std::collections::HashMap;

use i3dxml::Document;

use super::{default_spacing, Item, Kind, Preset, Source};
use crate::math::fmt_g;
use crate::planes::{PlaneDef, PlaneKind};
use crate::{history, MapDocument, NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

const ROOT: &str = "ProceduralPlacement";
const GROUP: &str = "betterGEGroup";
const DENSITY: &str = "betterGEDensity";
const PATCH: &str = "betterGEPatch";
const SEED: &str = "betterGESeed";
const PYTHON: &str = "betterGEPython";
/// Attribute eines Regelobjekts, die Better GE selbst schreibt.
const OWN: [&str; 5] = ["id", "objectName", "scaleMin", "scaleMax", "probability"];
/// Standardwerte der übrigen, in GE-Reihenfolge.
const CHILD: [(&str, &str); 5] = [("childRule", ""), ("childMinCount", "1"), ("childMaxCount", "10"), ("childMinRadius", "0"), ("childMaxRadius", "20")];

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum RuleScript {
    /// `scatterInMask.lua` und `scatterInPerlinNoise.lua`.
    #[default]
    Scatter,
    /// `clearFoliageInMask.lua`.
    ClearFoliage,
    /// `clearAll.lua`.
    ClearAll,
    /// Andere Lua-Skripte führt nur der GE aus.
    GeOnly(String),
}

/// Rauschen von `scatterInPerlinNoise.lua`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RuleNoise {
    pub seed: u32,
    /// 1/m.
    pub frequency: f32,
    /// Nur an/aus unterhalb von `threshold`, sonst als Stärke.
    pub clamped: bool,
    /// 0–255.
    pub threshold: f32,
}

/// Preset, das eine Maske füllt.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rule {
    pub preset: Preset,
    pub enabled: bool,
    pub mask: String,
    pub script: RuleScript,
    pub noise: Option<RuleNoise>,
    /// Eigenes Python-Skript statt der Verteilung nach Prozenten: Pfad relativ zur Map. Der GE verteilt stattdessen
    /// die Zusammenstellung.
    pub python: Option<String>,
    /// Nebenregeln des GE (`isMainRule="false"`) laufen nur als Kind einer anderen.
    pub child: bool,
    /// Zugehörige `<Rule>`-Elemente.
    pub nodes: Vec<NodeId>,
}

impl Rule {
    pub fn new(mask: &str, preset: Preset) -> Self {
        Self { preset, enabled: true, mask: mask.into(), ..Default::default() }
    }

    pub fn editable(&self) -> bool {
        self.script == RuleScript::Scatter && !self.child
    }
}

struct Reader<'a> {
    doc: &'a Document,
}

impl Reader<'_> {
    fn text(&self, n: NodeId, k: &str) -> String {
        self.doc.get(n, k).map(|v| v.into_owned()).unwrap_or_default()
    }
    fn num(&self, n: NodeId, k: &str) -> Option<f32> {
        self.doc.get(n, k)?.trim().parse().ok()
    }
    fn list(&self, parent: Option<NodeId>, tag: &str) -> Vec<NodeId> {
        parent.into_iter().flat_map(|p| self.doc.children(p)).filter(|&c| self.doc.tag(c) == tag).collect()
    }
}

/// Bits einer Foliage in ihrer Density Map: (Plane, Wert).
pub(super) fn foliage_value<'a>(defs: &'a [PlaneDef], name: &str, state: u32) -> Option<(&'a PlaneDef, u32)> {
    defs.iter().filter(|d| d.kind == PlaneKind::Foliage).find_map(|d| {
        let index = d.foliage_types.iter().position(|t| t == name)? as u32 + 1;
        let bits = d.type_index_channels;
        let max = terrain::grid::bit_mask(d.num_channels.saturating_sub(bits));
        (state >= 1 && state <= max).then_some((d, if bits > 0 { index | (state << bits) } else { state }))
    })
}

impl MapDocument {
    fn placement_element(&self) -> Option<NodeId> {
        self.document().find(self.document().root(), ROOT)
    }

    /// Regeln der Map in Ausführungsreihenfolge.
    pub fn placement_rules(&self) -> Vec<Rule> {
        let r = Reader { doc: self.document() };
        let Some(root) = self.placement_element() else { return Vec::new() };
        let part = |tag| r.doc.find(root, tag);
        let own_distance = |ty: NodeId| {
            let name = r.text(ty, "name");
            r.list(Some(ty), "Distance").into_iter().find(|&d| r.text(d, "to") == name).and_then(|d| r.num(d, "min")).unwrap_or(0.0)
        };
        let types: HashMap<String, f32> = r.list(part("Types"), "Type").into_iter().map(|t| (r.text(t, "name"), own_distance(t))).collect();
        let defs = self.plane_defs();
        let mut objects: HashMap<String, (Source, f32)> = HashMap::new();
        for o in r.list(part("Objects"), "Object") {
            let name = r.text(o, "name");
            let source = match r.text(o, "type").as_str() {
                "reference" => r.num(o, "fileId").and_then(|id| self.file(id as u32)).map(|f| Source::Tree { file: f.filename.clone() }),
                "terrainFoliage" => {
                    let (foliage, value) = (r.text(o, "foliageTypeName"), r.num(o, "channels").unwrap_or(0.0) as u32);
                    let def = defs.iter().find(|d| d.foliage_types.contains(&foliage));
                    def.map(|d| Source::Foliage { name: foliage, state: value >> d.type_index_channels }).filter(|s| !matches!(s, Source::Foliage { state: 0, .. }))
                }
                "terrainTexture" => Some(Source::Texture { name: name.clone() }),
                _ => None,
            };
            let spacing = types.get(&r.text(o, "ppType")).copied().unwrap_or(0.0);
            objects.insert(name.clone(), (source.unwrap_or(Source::Other { object: name }), spacing));
        }
        let layers = self.terrain_layers().unwrap_or_default();
        let is_layer = |n: &str| layers.index_of(n).is_some() || layers.combined.iter().any(|c| c.name == n);

        let mut out: Vec<Rule> = Vec::new();
        let mut last_group = String::new();
        for el in r.list(part("Rules"), "Rule") {
            let script = r.doc.find(el, "Script");
            let args: HashMap<String, String> = r.list(script, "Arg").into_iter().map(|a| (r.text(a, "name"), r.text(a, "value"))).collect();
            let arg = |k: &str| args.get(k).and_then(|v| v.trim().parse::<f32>().ok());
            let script_name = script.map(|s| r.text(s, "name")).unwrap_or_default();
            let mask = args.get("mask").or(args.get("clearMask")).cloned().unwrap_or_default();
            let kind = match script_name.as_str() {
                "scatterInMask.lua" | "scatterInPerlinNoise.lua" => RuleScript::Scatter,
                "clearFoliageInMask.lua" => RuleScript::ClearFoliage,
                "clearAll.lua" => RuleScript::ClearAll,
                other => RuleScript::GeOnly(other.to_string()),
            };
            let noise = (script_name == "scatterInPerlinNoise.lua").then(|| RuleNoise {
                seed: arg("seed").unwrap_or(0.0) as u32,
                frequency: arg("frequency").unwrap_or(0.1),
                clamped: args.get("clamped").is_none_or(|v| v.trim() != "false"),
                threshold: arg("clampThreshold").unwrap_or(127.0),
            });
            let min_distance = r.num(el, "objectMinDistance").unwrap_or(0.0);
            let mut items: Vec<Item> = Vec::new();
            for o in r.list(Some(el), "Object") {
                let name = r.text(o, "objectName");
                let (source, distance) = objects.get(&name).cloned().unwrap_or_else(|| {
                    (if is_layer(&name) { Source::Texture { name: name.clone() } } else { Source::Other { object: name.clone() } }, 0.0)
                });
                let spacing = match &source {
                    Source::Tree { file } if distance <= 0.0 && min_distance <= 0.0 => default_spacing(file),
                    _ => distance.max(min_distance),
                };
                items.push(Item {
                    percent: r.num(o, "probability").unwrap_or(1.0),
                    spacing,
                    scale_min: r.num(o, "scaleMin").unwrap_or(1.0),
                    scale_max: r.num(o, "scaleMax").unwrap_or(1.0),
                    extra: r.doc.attrs(o).map(|(k, _)| k.to_string()).filter(|k| !OWN.contains(&k.as_str())).map(|k| (k.clone(), r.text(o, &k))).collect(),
                    source,
                });
            }
            let group = args.get(GROUP).cloned().unwrap_or_default();
            let enabled = r.text(el, "isEnabled") != "false";
            let (density, patch) = (arg(DENSITY).unwrap_or(100.0), arg(PATCH).unwrap_or(0.0));
            let python = args.get(PYTHON).filter(|p| !p.trim().is_empty()).cloned();
            let joins = !group.is_empty() && group == last_group && out.last().is_some_and(|l| l.mask == mask && l.script == kind && l.enabled == enabled && l.python == python);
            if !joins {
                let name = if group.is_empty() { r.text(el, "name") } else { group.clone() };
                let slope = (r.num(el, "slopeStart").unwrap_or(0.0), r.num(el, "slopeEnd").unwrap_or(90.0));
                let seed = arg(SEED).map_or(1, |s| s as u32);
                let preset = Preset { name, slope, density: [100.0; 3], patch: [0.0; 3], seed, ..Default::default() };
                out.push(Rule { preset, enabled, mask, script: kind, noise, python, child: r.text(el, "isMainRule") == "false", nodes: Vec::new() });
            }
            let rule = out.last_mut().expect("eben angelegt");
            for i in &items {
                let k = i.source.kind() as usize;
                (rule.preset.density[k], rule.preset.patch[k]) = (density, patch);
            }
            rule.preset.items.extend(items);
            rule.nodes.push(el);
            last_group = group;
        }
        for rule in &mut out {
            Kind::ALL.into_iter().for_each(|k| rule.preset.normalize(k));
        }
        out
    }

    /// Schreibt eine Regel: an die Stelle `index` oder (`None`) als neue ans Ende. Ein Undo-Schritt.
    /// Rückgabe: ihre Position in [`Self::placement_rules`].
    pub fn set_placement_rule(&mut self, index: Option<usize>, rule: &Rule) -> Result<usize> {
        if !rule.editable() {
            return Err(SceneError::Invalid("Diese Regel lässt sich nur im GIANTS Editor bearbeiten".into()));
        }
        let rules = self.placement_rules();
        let old = match index {
            Some(i) => rules.get(i).ok_or_else(|| SceneError::Invalid("Regel nicht gefunden".into()))?.nodes.clone(),
            None => Vec::new(),
        };
        let label = "Platzierungsregel ändern";
        let mut rule = rule.clone();
        // Der Name hält die Teile zusammen und muss deshalb eindeutig sein.
        if rule.preset.name.trim().is_empty() {
            rule.preset.name = "Regel".into();
        }
        let base = rule.preset.name.clone();
        let taken = |n: &str| rules.iter().enumerate().any(|(i, r)| Some(i) != index && r.preset.name == n);
        for i in 2.. {
            if !taken(&rule.preset.name) {
                break;
            }
            rule.preset.name = format!("{base} {i}");
        }
        self.with_transaction(label, |m| {
            let mut file_ids = HashMap::new();
            for i in &mut rule.preset.items {
                if let Source::Tree { file } = &mut i.source {
                    *file = m.install_tree(file)?;
                    file_ids.insert(file.clone(), m.ensure_file(file)?);
                }
            }
            let defs = m.plane_defs();
            let mut slots = Vec::new();
            match m.placement_element() {
                Some(el) => {
                    history::parent_slots(m.document(), m.document().root(), &mut slots);
                    history::subtree_slots(m.document(), el, &mut slots);
                }
                None => history::parent_slots(m.document(), m.document().root(), &mut slots),
            }
            m.edit_structure(label, slots, |d| write_rule(d, &rule, &old, &defs, &file_ids))
        })?;
        Ok(index.unwrap_or(rules.len()))
    }

    pub fn remove_placement_rule(&mut self, index: usize) -> Result<()> {
        let rules = self.placement_rules();
        let nodes = rules.get(index).map(|r| r.nodes.clone()).ok_or_else(|| SceneError::Invalid("Regel nicht gefunden".into()))?;
        self.execute(crate::Command::DeleteNodes { nodes }).map(|_| ())
    }

    /// Schaltet eine Regel ein oder aus.
    pub fn enable_placement_rule(&mut self, index: usize, on: bool) -> Result<()> {
        let rules = self.placement_rules();
        let nodes = rules.get(index).map(|r| r.nodes.clone()).ok_or_else(|| SceneError::Invalid("Regel nicht gefunden".into()))?;
        let set = nodes.into_iter().map(|node| crate::Command::SetAttribute { node, name: "isEnabled".into(), value: Some(on.to_string()) });
        self.execute_all("Platzierungsregel schalten", set).map(|_| ())
    }

    /// Verschiebt eine Regel um eine Stelle nach oben oder unten (die Reihenfolge ist die Ausführungsreihenfolge).
    pub fn move_placement_rule(&mut self, index: usize, up: bool) -> Result<usize> {
        let rules = self.placement_rules();
        let other = if up { index.checked_sub(1) } else { Some(index + 1) }.filter(|&o| o < rules.len() && index < rules.len());
        let Some(other) = other else { return Ok(index) };
        // Die obere der beiden wandert hinter die untere.
        let (first, second) = (index.min(other), index.max(other));
        let (moved, last) = (rules[first].nodes.clone(), *rules[second].nodes.last().expect("Regel mit Element"));
        let parent = self.document().parent(last).expect("in <Rules>");
        let mut slots = Vec::new();
        history::subtree_slots(self.document(), parent, &mut slots);
        self.edit_structure("Platzierungsregel verschieben", slots, |d| {
            for &n in moved.iter().rev() {
                d.detach(n)?;
                let at = d.children(parent).position(|c| c == last).expect("vorhanden") + 1;
                d.insert_child(parent, at, n)?;
            }
            Ok(())
        })?;
        Ok(other)
    }
}

fn child(d: &mut Document, parent: NodeId, tag: &str) -> Result<NodeId> {
    if let Some(c) = d.find(parent, tag) {
        return Ok(c);
    }
    let c = d.create_element(tag);
    d.append_child(parent, c)?;
    Ok(c)
}

fn unique(taken: &[String], name: String) -> String {
    if !taken.contains(&name) {
        return name;
    }
    (2..).map(|i| format!("{name}_{i}")).find(|n| !taken.contains(n)).expect("unendlich")
}

/// Typ mit dem Abstand `spacing` zu sich selbst; zwischen zwei Typen gilt der Mittelwert.
fn spacing_type(d: &mut Document, types: NodeId, spacing: f32) -> Result<String> {
    let list = |d: &Document| -> Vec<(NodeId, String, f32)> {
        let r = Reader { doc: d };
        let own = |t: NodeId, name: &str| r.list(Some(t), "Distance").into_iter().find(|&x| r.text(x, "to") == name).and_then(|x| r.num(x, "min")).unwrap_or(0.0);
        r.list(Some(types), "Type").into_iter().map(|t| (t, r.text(t, "name"))).map(|(t, n)| (t, n.clone(), own(t, &n))).collect()
    };
    let known = list(d);
    let tree = |n: &str| n != "defaultFoliage" && n != "defaultTexture";
    if let Some((_, n, _)) = known.iter().find(|(_, n, s)| tree(n) && (s - spacing).abs() < 0.005) {
        return Ok(n.clone());
    }
    let name = format!("distance{}m", fmt_g(spacing).replace('.', "_"));
    let el = d.create_element_with("Type", &[("name", &name)]);
    d.append_child(types, el)?;
    let distance = |d: &mut Document, of: NodeId, to: &str, min: f32| -> Result<()> {
        let x = d.create_element_with("Distance", &[("to", to), ("min", &fmt_g(min))]);
        Ok(d.append_child(of, x)?)
    };
    for (t, n, s) in known.iter().filter(|(_, n, _)| n != "defaultTexture") {
        let min = if tree(n) { (s + spacing) * 0.5 } else { 0.0 };
        distance(d, el, n, min)?;
        distance(d, *t, &name, min)?;
    }
    distance(d, el, &name, spacing)?;
    Ok(name)
}

fn default_types(d: &mut Document, types: NodeId) -> Result<()> {
    if d.children(types).next().is_some() {
        return Ok(());
    }
    for (name, to) in [
        ("defaultFoliage", vec![("defaultFoliage", "0"), ("defaultReference", "0")]),
        ("defaultReference", vec![("defaultFoliage", "0"), ("defaultReference", "4")]),
        ("defaultTexture", vec![("defaultTexture", "0")]),
    ] {
        let t = d.create_element_with("Type", &[("name", name)]);
        d.append_child(types, t)?;
        for (to, min) in to {
            let x = d.create_element_with("Distance", &[("to", to), ("min", min)]);
            d.append_child(t, x)?;
        }
    }
    Ok(())
}

/// Name des `<Object>` für eine Quelle, legt es bei Bedarf an.
fn object_name(d: &mut Document, root: NodeId, item: &Item, defs: &[PlaneDef], files: &HashMap<String, u32>) -> Result<String> {
    let (types, objects) = (child(d, root, "Types")?, child(d, root, "Objects")?);
    let (attrs, base) = match &item.source {
        Source::Texture { name } => return Ok(name.clone()),
        Source::Other { object } => return Ok(object.clone()),
        Source::Foliage { name, state } => {
            let (_, value) = foliage_value(defs, name, *state).ok_or_else(|| SceneError::Invalid(format!("Foliage „{name}“ mit Zustand {state} gibt es in der Map nicht")))?;
            let attrs = vec![("type", "terrainFoliage".to_string()), ("foliageTypeName", name.clone()), ("channels", value.to_string()), ("ppType", "defaultFoliage".into())];
            (attrs, format!("{name}_{state}"))
        }
        Source::Tree { file } => {
            let ty = spacing_type(d, types, item.spacing)?;
            let stem = file.rsplit('/').next().unwrap_or(file).trim_end_matches(".i3d").to_string();
            (vec![("type", "reference".to_string()), ("fileId", files[file].to_string()), ("ppType", ty)], stem)
        }
    };
    let r = Reader { doc: d };
    let all = r.list(Some(objects), "Object");
    if let Some(&o) = all.iter().find(|&&o| attrs.iter().all(|(k, v)| r.text(o, k) == *v)) {
        return Ok(r.text(o, "name"));
    }
    let taken: Vec<String> = all.iter().map(|&o| r.text(o, "name")).collect();
    let name = unique(&taken, base);
    let el = d.create_element_with("Object", &[("type", &attrs[0].1), ("name", &name)]);
    for (k, v) in &attrs[1..] {
        d.set(el, k, v);
    }
    d.append_child(objects, el)?;
    Ok(name)
}

fn write_rule(d: &mut Document, rule: &Rule, old: &[NodeId], defs: &[PlaneDef], files: &HashMap<String, u32>) -> Result<()> {
    let i3d = d.root();
    let root = match d.find(i3d, ROOT) {
        Some(r) => r,
        None => {
            let at = d.children(i3d).position(|c| d.tag(c) == "Scene").map_or_else(|| d.children(i3d).count(), |p| p + 1);
            let r = d.create_element(ROOT);
            d.insert_child(i3d, at, r)?;
            r
        }
    };
    let types = child(d, root, "Types")?;
    default_types(d, types)?;
    child(d, root, "Objects")?;
    let rules = child(d, root, "Rules")?;
    let mut at = old.first().and_then(|&o| d.children(rules).position(|c| c == o)).unwrap_or_else(|| d.children(rules).count());
    d.remove_elements(old)?;

    let p = &rule.preset;
    let mut kinds: Vec<Kind> = [Kind::Texture, Kind::Foliage, Kind::Tree].into_iter().filter(|&k| p.has(k)).collect();
    if kinds.is_empty() {
        // Ein leeres Preset bleibt als Regel stehen, damit man es weiter füllen kann.
        kinds.push(Kind::Foliage);
    }
    for &kind in &kinds {
        let suffix = match kind {
            Kind::Tree => "Trees",
            Kind::Foliage => "Foliage",
            Kind::Texture => "Texture",
        };
        let name = if kinds.len() > 1 { format!("{}_{suffix}", p.name) } else { p.name.clone() };
        let el = d.create_element_with(
            "Rule",
            &[
                ("name", &name),
                ("isMainRule", "true"),
                ("isEnabled", if rule.enabled { "true" } else { "false" }),
                ("objectMinDistance", "0"),
                ("slopeStart", &fmt_g(p.slope.0)),
                ("slopeEnd", &fmt_g(p.slope.1)),
            ],
        );
        d.insert_child(rules, at, el)?;
        at += 1;
        let script = d.create_element_with("Script", &[("name", if rule.noise.is_some() { "scatterInPerlinNoise.lua" } else { "scatterInMask.lua" })]);
        d.append_child(el, script)?;
        let mut args = Vec::new();
        if let Some(n) = &rule.noise {
            args.push(("seed", "int", n.seed.to_string()));
            args.push(("clampThreshold", "int", (n.threshold.round() as i64).to_string()));
            args.push(("frequency", "float", format!("{:.6}", n.frequency)));
            args.push(("clamped", "boolean", n.clamped.to_string()));
        }
        args.push(("mask", "mask", rule.mask.clone()));
        args.push((GROUP, "string", p.name.clone()));
        let (density, patch) = (p.density[kind as usize], p.patch[kind as usize]);
        for (name, value, default) in [(DENSITY, density, 100.0), (PATCH, patch, 0.0)] {
            if value != default {
                args.push((name, "float", fmt_g(value)));
            }
        }
        if let Some(file) = &rule.python {
            args.push((PYTHON, "string", file.clone()));
        }
        if p.seed != 1 {
            args.push((SEED, "int", p.seed.to_string()));
        }
        for (n, ty, v) in args {
            let a = d.create_element_with("Arg", &[("name", n), ("type", ty), ("value", &v)]);
            d.append_child(script, a)?;
        }
        for (id, (_, item)) in p.of(kind).enumerate() {
            let object = object_name(d, root, item, defs, files)?;
            let el2 = d.create_element("Object");
            d.set(el2, "id", &(id + 1).to_string());
            let extra = |k: &str| item.extra.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone());
            for (k, v) in CHILD {
                d.set(el2, k, &extra(k).unwrap_or_else(|| v.into()));
            }
            d.set(el2, "objectName", &object);
            d.set(el2, "scaleMin", &fmt_g(item.scale_min));
            d.set(el2, "scaleMax", &fmt_g(item.scale_max));
            // Der GE zeigt ganze Zahlen; 0 würde den Eintrag verlieren.
            d.set(el2, "probability", &(item.percent.round().max(1.0) as u32).to_string());
            d.append_child(el, el2)?;
        }
    }
    Ok(())
}
