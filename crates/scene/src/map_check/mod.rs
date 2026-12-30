//! Prüfungen für eine ganze Map: schwebende Bäume und Decals, Startpunkt, Verkehr, Rigid Bodies.
//!
//! Zwei Schritte, damit die Oberfläche nicht stehen bleibt: [`MapDocument::prepare_check`] sammelt kurz alles Nötige ein,
//! [`MapCheck::run`] rechnet ohne das Dokument und darf in einem anderen Thread laufen. [`MapDocument::check`] macht
//! beides nacheinander.
//!
//! Gemeldet wird nur, was sicher falsch aussieht. Ein Objekt schwebt erst, wenn weder das Gelände noch irgendein festes
//! oder sichtbares Mesh (auch aus referenzierten i3ds) in passender Höhe liegt. Bei Bäumen zählt das untere Ende des
//! Stamms, das bei den Bäumen des Basegames 0,1 bis 1,5 m unter dem Pivot liegt. Das Map Toolkit misst ab dem Pivot und
//! nur gegen Gelände und Straßen; in mapUS wären damit rund 1000 Bäume auffällig, deren Stamm im Boden steckt.

mod decal;
mod ground;

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::{Arc, RwLock};

use glam::{Mat4, Vec2, Vec3};
use i3dxml::NodeId;

use crate::attributes::RigidBody;
use crate::brush::{TerrainGeo, TerrainHeights};
use crate::fields::paint::Severity;
use crate::graph::NodeKind;
use crate::{Command, MapDocument, PathConfig, SceneError};
use ground::{Columns, Probe, RefFiles, Surface};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum CheckKind {
    Trees,
    Decals,
    StartPoint,
    TrafficSplines,
    ParkedCars,
    RigidBodies,
}

impl CheckKind {
    pub const ALL: [CheckKind; 6] =
        [CheckKind::Trees, CheckKind::Decals, CheckKind::StartPoint, CheckKind::TrafficSplines, CheckKind::ParkedCars, CheckKind::RigidBodies];

    pub fn label(self) -> &'static str {
        match self {
            CheckKind::Trees => t!("Floating trees"),
            CheckKind::Decals => t!("Floating decals"),
            CheckKind::StartPoint => t!("Start point"),
            CheckKind::TrafficSplines => t!("Traffic splines"),
            CheckKind::ParkedCars => t!("Parked cars"),
            CheckKind::RigidBodies => t!("Rigid Bodies"),
        }
    }

    /// Name in der Python-API.
    pub fn key(self) -> &'static str {
        match self {
            CheckKind::Trees => "trees",
            CheckKind::Decals => "decals",
            CheckKind::StartPoint => "startPoint",
            CheckKind::TrafficSplines => "trafficSplines",
            CheckKind::ParkedCars => "parkedCars",
            CheckKind::RigidBodies => "rigidBodies",
        }
    }

    /// Lassen sich Befunde mit [`MapDocument::place_on_ground`] beheben?
    pub fn can_be_grounded(self) -> bool {
        matches!(self, CheckKind::Trees | CheckKind::Decals | CheckKind::ParkedCars)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Finding {
    pub kind: CheckKind,
    pub severity: Severity,
    /// Betroffener Node (`None`: etwas fehlt in der Map).
    pub node: Option<NodeId>,
    pub text: String,
    /// Stelle des Befunds in Weltkoordinaten.
    pub at: Option<Vec3>,
    /// Höhe über dem Boden in Metern (negativ: im Boden).
    pub offset: Option<f32>,
    /// So weit senkt [`MapDocument::place_on_ground`] den Node ab.
    pub lower: Option<f32>,
}

/// Ergebnis von [`MapCheck::run`].
#[derive(Clone, Debug, Default, PartialEq)]
pub struct CheckReport {
    /// Schwerste zuerst, sonst in der Reihenfolge von [`CheckKind::ALL`].
    pub findings: Vec<Finding>,
    /// Bäume je Art (Name der Baum-i3d bzw. des Nodes).
    pub trees: BTreeMap<String, usize>,
    /// Geprüfte Objekte je Prüfung.
    pub checked: BTreeMap<CheckKind, usize>,
}

impl CheckReport {
    pub fn tree_count(&self) -> usize {
        self.trees.values().sum()
    }

    pub fn count(&self, severity: Severity) -> usize {
        self.findings.iter().filter(|f| f.severity == severity).count()
    }
}

/// Zulässige Höhe über dem Boden und Text eines Befunds.
#[derive(Clone, Copy)]
struct Rule {
    kind: CheckKind,
    /// Erlaubter Bereich.
    range: (f32, f32),
    /// Darüber ist es ein Fehler, darunter eine Warnung.
    error: f32,
    /// So weit entfernt gilt ein Mesh noch als Boden.
    reach: f32,
}

const TREES: Rule = Rule { kind: CheckKind::Trees, range: (f32::MIN, 0.03), error: 0.10, reach: 1000.0 };
const DECALS: Rule = Rule { kind: CheckKind::Decals, range: (f32::MIN, 0.05), error: 0.15, reach: 1000.0 };
const CARS: Rule = Rule { kind: CheckKind::ParkedCars, range: (-0.3, 0.04), error: 0.10, reach: 5.0 };
const SPLINES: Rule = Rule { kind: CheckKind::TrafficSplines, range: (-0.45, 0.45), error: f32::MAX, reach: 4.0 };

/// Ein zu prüfendes Objekt.
struct Item {
    rule: Rule,
    node: NodeId,
    name: String,
    probes: Vec<Probe>,
    /// Höhe des Pivots über den Punkten (Bäume: Stamm reicht unter den Pivot).
    pivot: f32,
}

/// Referenz-Node der Map.
struct RefNode {
    node: NodeId,
    name: String,
    world: Mat4,
    visible: bool,
    path: PathBuf,
}

/// Alles für die Prüfung Nötige, unabhängig vom Dokument.
pub struct MapCheck {
    kinds: HashSet<CheckKind>,
    paths: PathConfig,
    terrain: Option<(TerrainGeo, Arc<RwLock<terrain::Grid<u16>>>)>,
    items: Vec<Item>,
    refs: Vec<RefNode>,
    surfaces: Vec<Surface>,
    report: CheckReport,
}

/// `onCreate` des Startpunkts.
pub const START_POINT_ONCREATE: &str = "Mission00.onCreateStartPoint";
/// So weit um ein auffälliges Objekt werden Referenzen als möglicher Untergrund gelesen.
const REF_DISTANCE: f32 = 120.0;

impl MapDocument {
    /// Node, an dem ein neuer Spielstand beginnt.
    pub fn start_point(&self) -> Option<NodeId> {
        let index = self.user_attribute_index();
        let d = self.document();
        let el = index.iter().find(|(_, &el)| {
            d.children(el).any(|a| d.get_raw(a, "name") == Some("onCreate") && d.get_raw(a, "value") == Some(START_POINT_ONCREATE))
        })?;
        self.find_by_node_id(*el.0)
    }

    /// Startpunkt an x/z auf dem Gelände anlegen (ein Undo-Schritt).
    pub fn create_start_point(&mut self, at: Vec2) -> Result<NodeId, SceneError> {
        if let Some(n) = self.start_point() {
            return Err(SceneError::Invalid(t!("There is already a start point (“{}”)", self.name(n))));
        }
        let _ = self.load_heightmap();
        let y = self.terrain_height_at(at.x, at.y).ok_or_else(|| SceneError::Invalid(t!("The start point must be on the terrain").into()))?;
        self.with_transaction(t!("Create start point"), |m| {
            let attrs = vec![("name".into(), "careerStartPoint".into()), ("translation".into(), crate::math::fmt_vec3(Vec3::new(at.x, y, at.y)))];
            let out = m.execute(Command::CreateNode { parent: None, index: None, tag: "TransformGroup".into(), attrs })?;
            let node = out.created.ok_or_else(|| SceneError::Invalid(t!("Start point was not created").into()))?;
            m.set_user_attribute(node, "onCreate", "scriptCallback", START_POINT_ONCREATE)?;
            Ok(node)
        })
    }

    /// Objekte aus Befunden senkrecht um ihren Abstand auf den Boden setzen (ein Undo-Schritt). Gibt die Zahl der
    /// verschobenen Nodes zurück.
    pub fn place_on_ground(&mut self, findings: &[Finding]) -> Result<usize, SceneError> {
        let mut seen = HashSet::new();
        let moves: Vec<(NodeId, Mat4)> = findings
            .iter()
            .filter(|f| f.kind.can_be_grounded())
            .filter_map(|f| Some((f.node?, f.lower?)))
            .filter(|(n, _)| self.is_node(*n) && seen.insert(*n))
            .filter_map(|(n, lower)| Some((n, Mat4::from_translation(Vec3::Y * -lower) * self.world_matrix(n)?)))
            .collect();
        self.with_transaction(t!("Place on ground"), |m| m.set_world_matrices(moves.iter().copied()))?;
        Ok(moves.len())
    }

    /// Alles prüfen, siehe [`prepare_check`](Self::prepare_check).
    pub fn check(&mut self, kinds: &[CheckKind]) -> CheckReport {
        self.prepare_check(kinds).run(&|_, _| true).unwrap_or_default()
    }

    /// Daten für die Prüfungen `kinds` einsammeln. Bäume werden immer gezählt.
    pub fn prepare_check(&mut self, kinds: &[CheckKind]) -> MapCheck {
        let _ = self.load_heightmap();
        let kinds: HashSet<CheckKind> = kinds.iter().copied().collect();
        let mut check = MapCheck {
            paths: self.path_config().clone(),
            terrain: self.terrain_geo().zip(self.shared_heightmap()),
            items: Vec::new(),
            refs: Vec::new(),
            surfaces: Vec::new(),
            report: CheckReport::default(),
            kinds,
        };
        check.collect(self);
        check
    }
}

impl MapCheck {
    fn wants(&self, kind: CheckKind) -> bool {
        self.kinds.contains(&kind)
    }

    fn item(&mut self, map: &MapDocument, rule: Rule, node: NodeId, points: impl IntoIterator<Item = Vec3>) {
        let probes = points.into_iter().map(|at| Probe { at, offset: None }).collect();
        self.items.push(Item { rule, node, name: map.name(node), probes, pivot: 0.0 });
    }

    fn tree(&mut self, node: NodeId, name: String, world: Mat4, tree: ground::Tree) {
        let root = (world * tree.world).w_axis.truncate();
        // Die Bäume stehen aufrecht: Der Stamm endet auch bei gedrehten Referenzen senkrecht unter der Wurzel.
        let bottom = tree.bottom * world.y_axis.truncate().length();
        let probes = vec![Probe { at: root + Vec3::Y * bottom, offset: None }];
        self.items.push(Item { rule: TREES, node, name, probes, pivot: -bottom });
    }

    fn problem(&mut self, kind: CheckKind, severity: Severity, node: Option<NodeId>, text: String, at: Option<Vec3>) {
        self.report.findings.push(Finding { kind, severity, node, text, at, offset: None, lower: None });
    }

    fn collect(&mut self, map: &MapDocument) {
        for n in ground::tree_roots(map) {
            *self.report.trees.entry(map.name(n)).or_default() += 1;
            if self.wants(CheckKind::Trees) && map.is_visible(n) {
                if let Some(tree) = ground::Tree::of(map, n) {
                    self.tree(n, map.name(n), Mat4::IDENTITY, tree);
                }
            }
        }
        for n in map.nodes_of_kind(NodeKind::ReferenceNode) {
            let (Some(world), Some(f)) = (map.world_matrix(n), map.reference_file(n)) else { continue };
            self.refs.push(RefNode { node: n, name: map.name(n), world, visible: map.is_visible(n), path: f.path.clone() });
        }
        if self.wants(CheckKind::Decals) {
            let decals: Vec<_> = map.nodes_of_kind(NodeKind::Shape).filter(|&n| map.is_visible(n)).filter_map(|n| Some((n, decal::lying_decal(map, n)?))).collect();
            for (n, points) in decals {
                self.item(map, DECALS, n, points);
            }
        }
        if self.wants(CheckKind::StartPoint) && self.terrain.is_some() {
            self.report.checked.insert(CheckKind::StartPoint, 1);
            if map.start_point().is_none() {
                self.problem(CheckKind::StartPoint, Severity::Error, None, t!("The map has no start point for new savegames").into(), None);
            }
        }
        if self.wants(CheckKind::TrafficSplines) || self.wants(CheckKind::ParkedCars) {
            self.collect_traffic(map);
        }
        if self.wants(CheckKind::RigidBodies) {
            self.collect_bodies(map);
        }
        self.collect_surfaces(map);
    }

    fn collect_traffic(&mut self, map: &MapDocument) {
        let Some(system) = map.traffic_system() else { return };
        if self.wants(CheckKind::TrafficSplines) {
            for &n in map.subtree(system) {
                let (Some(s), Some(m)) = (map.spline(n), map.world_matrix(n)) else { continue };
                let curve = crate::spline::Curve::of(s, |p| m.transform_point3(p));
                let steps = curve.length().ceil().max(1.0) as usize;
                let distances: Vec<f32> = (0..=steps).map(|i| curve.length() * i as f32 / steps as f32).collect();
                self.item(map, SPLINES, n, curve.sample(&distances).into_iter().map(|p| p.0));
            }
        }
        if self.wants(CheckKind::ParkedCars) {
            let group = map.subtree(system).iter().copied().find(|&n| map.name(n) == "parkedCars");
            for n in group.into_iter().flat_map(|g| map.children(g)) {
                self.item(map, CARS, n, map.world_matrix(n).map(|m| m.w_axis.truncate()));
            }
        }
    }

    /// Statische und dynamische Körper unter einem dynamischen: Die Physik kennt keine verschachtelten Körper außer
    /// Verbindungskindern.
    fn collect_bodies(&mut self, map: &MapDocument) {
        let mut count = 0;
        let mut found = Vec::new();
        // (Ende des Teilbaums, äußerster dynamischer Node)
        let mut dynamic: Option<(usize, NodeId)> = None;
        for (i, &n) in map.nodes().iter().enumerate() {
            if dynamic.is_some_and(|(end, _)| i >= end) {
                dynamic = None;
            }
            let body = map.rigid_body(n);
            if body == RigidBody::None {
                continue;
            }
            count += 1;
            match dynamic {
                Some((_, parent)) => {
                    if body != RigidBody::Kinematic && map.document().get_raw(n, "compoundChild") != Some("true") {
                        found.push((n, parent));
                    }
                }
                None if body == RigidBody::Dynamic => dynamic = Some((i + map.subtree(n).len(), n)),
                None => {}
            }
        }
        self.report.checked.insert(CheckKind::RigidBodies, count);
        for (n, parent) in found {
            let text = t!("“{}” is a separate rigid body below the dynamic “{}”", map.name(n), map.name(parent));
            let at = map.world_matrix(n).map(|m| m.w_axis.truncate());
            self.problem(CheckKind::RigidBodies, Severity::Error, Some(n), text, at);
        }
    }

    /// Meshes der Map an allen Stellen, an denen das Gelände allein nicht passt.
    fn collect_surfaces(&mut self, map: &MapDocument) {
        self.probe_terrain();
        let mut open: Vec<Vec3> = self.items.iter().flat_map(|i| i.open_probes()).map(|p| p.at).collect();
        if self.wants(CheckKind::Trees) {
            let heights = self.heights();
            let above = |p: Vec3| heights.as_ref().and_then(|h| h.height(Vec2::new(p.x, p.z))).is_none_or(|h| p.y - h > TREES.range.1);
            open.extend(self.refs.iter().map(|r| r.world.w_axis.truncate()).filter(|&p| above(p)));
        }
        let columns = Columns::new(open.into_iter());
        if !columns.is_empty() {
            self.surfaces = ground::surfaces(map, |c, r| columns.near(c, r));
        }
    }

    fn heights(&self) -> Option<TerrainHeights<'_>> {
        self.terrain.as_ref().map(|(geo, grid)| TerrainHeights::of(*geo, grid))
    }

    fn probe_terrain(&mut self) {
        let Some((geo, grid)) = self.terrain.clone() else { return };
        let heights = TerrainHeights::of(geo, &grid);
        for item in &mut self.items {
            let reach = item.rule.reach;
            for p in &mut item.probes {
                if let Some(y) = heights.height(Vec2::new(p.at.x, p.at.z)) {
                    p.hit(y, reach);
                }
            }
        }
    }

    /// Rechnen, auch in einem anderen Thread. `progress` bekommt den Anteil (0 bis 1) und den laufenden Abschnitt;
    /// gibt es `false` zurück, endet die Prüfung mit `None`.
    pub fn run(mut self, progress: &dyn Fn(f32, &str) -> bool) -> Option<CheckReport> {
        let mut files = RefFiles::new(self.paths.clone());
        // Bäume in referenzierten i3ds
        let refs = std::mem::take(&mut self.refs);
        let mut trees = HashSet::new();
        for (i, r) in refs.iter().enumerate() {
            if i % 256 == 0 && !progress(0.3 * i as f32 / refs.len() as f32, t!("Searching trees")) {
                return None;
            }
            for &tree in files.trees(&r.path).iter() {
                trees.insert(r.node);
                let kind = r.path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
                *self.report.trees.entry(kind).or_default() += 1;
                if self.wants(CheckKind::Trees) && r.visible {
                    self.tree(r.node, r.name.clone(), r.world, tree);
                }
            }
        }
        self.probe_terrain();
        if self.terrain.is_some() {
            // Kulisse außerhalb des Geländes erreicht niemand
            self.items.retain(|i| i.rule.kind != CheckKind::Trees || i.probes[0].offset.is_some());
        }
        let surfaces = std::mem::take(&mut self.surfaces);
        let total = self.items.len().max(1);
        for (i, item) in self.items.iter_mut().enumerate() {
            if i % 64 == 0 && !progress(0.3 + 0.3 * i as f32 / total as f32, t!("Meshes of the I3D")) {
                return None;
            }
            item.probe(&surfaces, None);
        }
        // Untergrund aus Referenzen (Gebäude, Felsen), nur in der Nähe der noch auffälligen Objekte
        let grounds: Vec<&RefNode> = refs.iter().filter(|r| !trees.contains(&r.node)).collect();
        for (i, item) in self.items.iter_mut().enumerate() {
            if i % 16 == 0 && !progress(0.6 + 0.4 * i as f32 / total as f32, t!("Referenced objects")) {
                return None;
            }
            if item.finding().is_none() {
                continue;
            }
            let open = Columns::new(item.open_probes().map(|p| p.at));
            for r in grounds.iter().filter(|r| open.near(r.world.w_axis.truncate(), REF_DISTANCE)) {
                let file = files.file(&r.path);
                item.probe(&file.surfaces, Some(&r.world));
            }
        }
        for item in &self.items {
            *self.report.checked.entry(item.rule.kind).or_default() += 1;
            self.report.findings.extend(item.finding());
        }
        self.report.findings.sort_by_key(|f| (std::cmp::Reverse(f.severity), f.kind));
        Some(self.report)
    }
}

impl Item {
    fn bad(&self, offset: f32) -> bool {
        offset < self.rule.range.0 || offset > self.rule.range.1
    }

    /// Punkte, an denen bisher keine passende Oberfläche liegt.
    fn open_probes(&self) -> impl Iterator<Item = &Probe> {
        self.probes.iter().filter(|p| p.offset.is_none_or(|o| self.bad(o)))
    }

    fn probe(&mut self, surfaces: &[Surface], at: Option<&Mat4>) {
        if self.open_probes().next().is_some() {
            ground::probe(&mut self.probes, surfaces, at, self.rule.reach);
        }
    }

    fn finding(&self) -> Option<Finding> {
        let worst = if self.rule.kind == CheckKind::Decals {
            // Ein überstehender Rand ist gewollt, erst die halbe Fläche in der Luft fällt auf.
            let mut points: Vec<&Probe> = self.probes.iter().filter(|p| p.offset.is_some()).collect();
            points.sort_by(|a, b| a.offset.unwrap().total_cmp(&b.offset.unwrap()));
            points.get(points.len() / 2).copied().filter(|p| p.offset.is_some_and(|o| self.bad(o)))
        } else {
            self.probes.iter().filter(|p| p.offset.is_some_and(|o| self.bad(o))).max_by(|a, b| a.offset.unwrap().abs().total_cmp(&b.offset.unwrap().abs()))
        }?;
        let offset = worst.offset?;
        let severity = if offset > self.rule.error { Severity::Error } else { Severity::Warning };
        let text = if offset > 0.0 { t!("“{}” floats {offset:.2} m above the ground", self.name) } else { t!("“{}” is {:.2} m in the ground", self.name, -offset) };
        Some(Finding { kind: self.rule.kind, severity, node: Some(self.node), text, at: Some(worst.at), offset: Some(offset), lower: Some(offset + self.pivot) })
    }
}

#[cfg(test)]
mod tests;
