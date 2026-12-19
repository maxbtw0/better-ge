//! Flächen einer Placeable-XML (Clear/Level/Paint/Indoor/Test/TipOcclusion/AI-Update-Areas).
//!
//! Jede Fläche verweist auf Transform Groups der i3d: drei Punkte (`startNode`, `widthNode`, `heightNode`,
//! Parallelogramm Start → Width, Start → Height) oder zwei (`startNode`, `endNode`, Quader im lokalen
//! Raum des Starts). Im Basegame sind Width/Height bzw. End Kinder des Start-Nodes.
//!
//! „Hinzufügen aus Auswahl“: Hat der gewählte Node selbst passende Kinder, ist er der Start; sonst wird ein
//! Kind gesucht, das wie ein Start aussieht (Name mit „start“ und passenden Kindern). Gibt es keins, werden
//! neue TGs unter dem gewählten Node angelegt. XML-Eintrag, i3dMappings und neue TGs sind ein Undo-Schritt.

use glam::{Mat4, Vec3};
use i3dxml::{Document, NodeId};

use super::fmt_vec;
use crate::{Command, MapDocument, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum AreaKind {
    Clear,
    Level,
    Paint,
    Indoor,
    Test,
    TipOcclusion,
    AiUpdate,
}

impl AreaKind {
    pub const ALL: [AreaKind; 7] =
        [AreaKind::Clear, AreaKind::Level, AreaKind::Paint, AreaKind::Indoor, AreaKind::Test, AreaKind::TipOcclusion, AreaKind::AiUpdate];

    pub fn label(self) -> &'static str {
        match self {
            AreaKind::Clear => "Clear Areas",
            AreaKind::Level => "Level Areas",
            AreaKind::Paint => "Paint Areas",
            AreaKind::Indoor => "Indoor Areas",
            AreaKind::Test => "Test Areas",
            AreaKind::TipOcclusion => "Tip Occlusion Update Areas",
            AreaKind::AiUpdate => "AI Update Areas",
        }
    }

    /// Kurzbeschreibung (Tooltip).
    pub fn help(self) -> &'static str {
        match self {
            AreaKind::Clear => "Entfernt beim Platzieren Foliage, Bäume und Decals in der Fläche",
            AreaKind::Level => "Ebnet das Terrain beim Platzieren ein (groundType = Bodentextur)",
            AreaKind::Paint => "Malt beim Platzieren eine Bodentextur (groundType)",
            AreaKind::Indoor => "Innenraum: kein Regen/Schnee, Innen-Akustik",
            AreaKind::Test => "Kollisionstest beim Platzieren (Quader von Start bis End)",
            AreaKind::TipOcclusion => "Bereich, in dem Schüttgut (Tip Collision) neu berechnet wird",
            AreaKind::AiUpdate => "Bereich, den die KI-Wegfindung nach dem Platzieren neu berechnet",
        }
    }

    /// Abschnitte unter `<placeable>` bis zum Container.
    pub fn section(self) -> &'static [&'static str] {
        match self {
            AreaKind::Clear => &["clearAreas"],
            AreaKind::Level => &["leveling", "levelAreas"],
            AreaKind::Paint => &["leveling", "paintAreas"],
            AreaKind::Indoor => &["indoorAreas"],
            AreaKind::Test => &["placement", "testAreas"],
            AreaKind::TipOcclusion => &["tipOcclusionUpdateAreas"],
            AreaKind::AiUpdate => &["ai", "updateAreas"],
        }
    }

    pub fn tag(self) -> &'static str {
        match self {
            AreaKind::Clear => "clearArea",
            AreaKind::Level => "levelArea",
            AreaKind::Paint => "paintArea",
            AreaKind::Indoor => "indoorArea",
            AreaKind::Test => "testArea",
            AreaKind::TipOcclusion => "tipOcclusionUpdateArea",
            AreaKind::AiUpdate => "updateArea",
        }
    }

    /// Drei Punkte (Start/Width/Height) statt zwei (Start/End).
    pub fn three_points(self) -> bool {
        matches!(self, AreaKind::Clear | AreaKind::Level | AreaKind::Paint | AreaKind::Indoor)
    }

    /// Namenspräfix neuer TGs (wie im Basegame).
    pub fn prefix(self) -> &'static str {
        match self {
            AreaKind::AiUpdate => "aiUpdateArea",
            k => k.tag(),
        }
    }

    /// Zusätzliche Attribute neuer Einträge.
    pub fn extra_attrs(self) -> &'static [(&'static str, &'static str)] {
        match self {
            AreaKind::Level | AreaKind::Paint => &[("groundType", "dirt")],
            _ => &[],
        }
    }

    /// Farbe im Viewport (RGB).
    pub fn color(self) -> [u8; 3] {
        match self {
            AreaKind::Clear => [255, 80, 80],
            AreaKind::Level => [255, 200, 60],
            AreaKind::Paint => [200, 120, 255],
            AreaKind::Indoor => [80, 200, 255],
            AreaKind::Test => [120, 255, 120],
            AreaKind::TipOcclusion => [255, 140, 40],
            AreaKind::AiUpdate => [60, 120, 255],
        }
    }
}

/// Ein Eintrag (`<clearArea startNode=… widthNode=… heightNode=…/>`).
#[derive(Clone, Debug)]
pub struct Area {
    pub kind: AreaKind,
    pub el: NodeId,
    pub start: Option<String>,
    /// widthNode bzw. endNode.
    pub a: Option<String>,
    /// heightNode (nur bei drei Punkten).
    pub b: Option<String>,
}

fn attr(doc: &Document, el: NodeId, name: &str) -> Option<String> {
    doc.get(el, name).map(|s| s.into_owned()).filter(|s| !s.trim().is_empty())
}

fn container(doc: &Document, kind: AreaKind) -> Option<NodeId> {
    kind.section().iter().try_fold(doc.root(), |cur, tag| doc.find(cur, tag))
}

/// Alle Flächen eines Typs.
pub fn areas(doc: &Document, kind: AreaKind) -> Vec<Area> {
    let Some(c) = container(doc, kind) else { return Vec::new() };
    doc.children(c)
        .filter(|&e| doc.tag(e) == kind.tag())
        .map(|el| {
            let (a, b) = if kind.three_points() { (attr(doc, el, "widthNode"), attr(doc, el, "heightNode")) } else { (attr(doc, el, "endNode"), None) };
            Area { kind, el, start: attr(doc, el, "startNode"), a, b }
        })
        .collect()
}

/// Weltpunkte einer aufgelösten Fläche.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum AreaShape {
    /// Parallelogramm (vier Ecken).
    Quad([Vec3; 4]),
    /// Quader im Raum des Start-Nodes: Weltmatrix des Starts und Endpunkt lokal.
    Box { start: Mat4, end_local: Vec3 },
}

impl AreaShape {
    pub fn of(map: &MapDocument, kind: AreaKind, nodes: (NodeId, NodeId, Option<NodeId>)) -> Option<AreaShape> {
        let s = map.world_matrix(nodes.0)?;
        let a = map.world_matrix(nodes.1)?;
        if kind.three_points() {
            let b = map.world_matrix(nodes.2?)?;
            let (s, w, h) = (s.w_axis.truncate(), a.w_axis.truncate(), b.w_axis.truncate());
            Some(AreaShape::Quad([s, w, w + h - s, h]))
        } else {
            Some(AreaShape::Box { start: s, end_local: s.inverse().transform_point3(a.w_axis.truncate()) })
        }
    }

    /// Kanten als Liniensegmente (Welt).
    pub fn edges(&self) -> Vec<[Vec3; 2]> {
        match *self {
            AreaShape::Quad(q) => (0..4).map(|i| [q[i], q[(i + 1) % 4]]).collect(),
            AreaShape::Box { start, end_local: e } => {
                let c: Vec<Vec3> = (0..8)
                    .map(|i| start.transform_point3(Vec3::new(if i & 1 != 0 { e.x } else { 0.0 }, if i & 2 != 0 { e.y } else { 0.0 }, if i & 4 != 0 { e.z } else { 0.0 })))
                    .collect();
                let mut out = Vec::new();
                for i in 0..8usize {
                    for bit in [1usize, 2, 4] {
                        if i & bit == 0 {
                            out.push([c[i], c[i | bit]]);
                        }
                    }
                }
                out
            }
        }
    }

    /// Bodenfläche (für die Füllung im Viewport).
    pub fn footprint(&self) -> [Vec3; 4] {
        match *self {
            AreaShape::Quad(q) => q,
            AreaShape::Box { start, end_local: e } => {
                [Vec3::ZERO, Vec3::new(e.x, 0.0, 0.0), Vec3::new(e.x, 0.0, e.z), Vec3::new(0.0, 0.0, e.z)].map(|p| start.transform_point3(p))
            }
        }
    }
}

fn name_has(map: &MapDocument, n: NodeId, word: &str) -> bool {
    map.name(n).to_lowercase().contains(word)
}

/// Gewählter Node als Start, falls er passende Kinder hat: (start, width|end, height). Kinder ohne
/// sprechende Namen zählen nur, wenn der Node selbst wie ein Start heißt.
fn as_start(map: &MapDocument, kind: AreaKind, n: NodeId) -> Option<(NodeId, NodeId, Option<NodeId>)> {
    let kids = map.children(n);
    let named_start = name_has(map, n, "start");
    if kind.three_points() {
        let w = kids.iter().copied().find(|&c| name_has(map, c, "width"));
        let h = kids.iter().copied().find(|&c| name_has(map, c, "height"));
        match (w, h) {
            (Some(w), Some(h)) => Some((n, w, Some(h))),
            _ if named_start && kids.len() == 2 && !kids.iter().any(|&c| !map.children(c).is_empty()) => Some((n, kids[0], Some(kids[1]))),
            _ => None,
        }
    } else {
        let e = kids.iter().copied().find(|&c| name_has(map, c, "end"));
        match e {
            Some(e) => Some((n, e, None)),
            None if named_start && kids.len() == 1 && map.children(kids[0]).is_empty() => Some((n, kids[0], None)),
            None => None,
        }
    }
}

/// Vorhandene Nodes zu einer Auswahl finden (siehe Moduldoku). `used`: schon eingetragene Start-Nodes.
pub fn detect(map: &MapDocument, kind: AreaKind, selected: NodeId, used: &[NodeId]) -> Option<(NodeId, NodeId, Option<NodeId>)> {
    if !used.contains(&selected) {
        if let Some(r) = as_start(map, kind, selected) {
            return Some(r);
        }
    }
    let prefix = kind.prefix().to_lowercase();
    let mut candidates: Vec<NodeId> = map.children(selected).into_iter().filter(|c| !used.contains(c) && name_has(map, *c, "start")).collect();
    // Namen mit dem passenden Präfix zuerst (clearAreaStart01 für Clear Areas)
    candidates.sort_by_key(|&c| !map.name(c).to_lowercase().starts_with(&prefix));
    candidates.into_iter().find_map(|c| as_start(map, kind, c))
}

/// Ergebnis von [`MapDocument::add_area`].
#[derive(Clone, Debug, PartialEq)]
pub struct AreaAdded {
    pub el: NodeId,
    pub start: NodeId,
    /// Neue TGs angelegt (sonst vorhandene übernommen).
    pub created: bool,
}

impl MapDocument {
    /// Nächste freie Nummer für `<prefix>Start01`, … (über alle Scene-Nodes).
    fn next_area_number(&self, prefix: &str) -> usize {
        let names: std::collections::HashSet<String> = self.nodes().iter().map(|&n| self.name(n)).collect();
        (1..).find(|i| !names.contains(&format!("{prefix}Start{i:02}"))).unwrap_or(1)
    }

    /// Fläche aus der Auswahl hinzufügen (ein Undo-Schritt). `size`: Mittelpunkt (lokal zum gewählten
    /// Node) und Kantenlängen (x, y, z) für neu angelegte TGs.
    pub fn add_area(&mut self, kind: AreaKind, selected: NodeId, size: (Vec3, Vec3)) -> Result<AreaAdded> {
        let x = self.placeable().ok_or_else(|| SceneError::Invalid("Keine Placeable-XML zugeordnet".into()))?;
        let used: Vec<NodeId> = areas(x.doc(), kind).iter().filter_map(|a| x.node(self, a.start.as_deref()?)).collect();
        if !self.is_node(selected) {
            return Err(SceneError::NotASceneNode(selected));
        }
        let found = detect(self, kind, selected, &used);
        let label = format!("{} hinzufügen", kind.label());
        self.begin_transaction(&label);
        let r = (|| {
            let (nodes, created) = match found {
                Some(n) => (n, false),
                None => (self.create_area_nodes(kind, selected, size)?, true),
            };
            let el = self.edit_placeable(&label, |x, map| {
                let leveling_new = matches!(kind, AreaKind::Level | AreaKind::Paint) && x.doc.find(x.doc.root(), "leveling").is_none();
                let c = x.section(kind.section())?;
                if leveling_new {
                    let lv = x.doc.find(x.doc.root(), "leveling").expect("eben angelegt");
                    for (k, v) in [("requireLeveling", "true"), ("maxSmoothDistance", "3"), ("maxSlope", "75"), ("maxEdgeAngle", "30")] {
                        x.doc.set(lv, k, v);
                    }
                }
                let start = x.ensure_mapping(map, nodes.0)?;
                let a = x.ensure_mapping(map, nodes.1)?;
                let mut attrs = vec![("startNode".to_string(), start)];
                if kind.three_points() {
                    attrs.push(("widthNode".into(), a));
                    attrs.push(("heightNode".into(), x.ensure_mapping(map, nodes.2.expect("drei Punkte"))?));
                } else {
                    attrs.push(("endNode".into(), a));
                }
                attrs.extend(kind.extra_attrs().iter().map(|(k, v)| (k.to_string(), v.to_string())));
                let refs: Vec<(&str, &str)> = attrs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
                let el = x.doc.create_element_with(kind.tag(), &refs);
                x.doc.append_child(c, el)?;
                Ok(el)
            })?;
            Ok(AreaAdded { el, start: nodes.0, created })
        })();
        match r {
            Ok(v) => {
                self.commit_transaction();
                Ok(v)
            }
            Err(e) => {
                self.cancel_transaction();
                Err(e)
            }
        }
    }

    fn create_area_nodes(&mut self, kind: AreaKind, parent: NodeId, (center, size): (Vec3, Vec3)) -> Result<(NodeId, NodeId, Option<NodeId>)> {
        let p = kind.prefix();
        let n = self.next_area_number(p);
        let tg = |name: String, t: Vec3| Command::CreateNode {
            parent: None,
            index: None,
            tag: "TransformGroup".into(),
            attrs: vec![("name".into(), name), ("translation".into(), fmt_vec(t))],
        };
        let half = size * 0.5;
        let corner = Vec3::new(center.x - half.x, center.y.min(0.0), center.z - half.z);
        let mut create = |cmd: Command, parent: NodeId| -> Result<NodeId> {
            let Command::CreateNode { tag, attrs, .. } = cmd else { unreachable!() };
            self.execute(Command::CreateNode { parent: Some(parent), index: None, tag, attrs })?.created.ok_or_else(|| SceneError::Invalid("TG nicht angelegt".into()))
        };
        let start = create(tg(format!("{p}Start{n:02}"), corner), parent)?;
        if kind.three_points() {
            let w = create(tg(format!("{p}Width{n:02}"), Vec3::new(size.x, 0.0, 0.0)), start)?;
            let h = create(tg(format!("{p}Height{n:02}"), Vec3::new(0.0, 0.0, size.z)), start)?;
            Ok((start, w, Some(h)))
        } else {
            let e = create(tg(format!("{p}End{n:02}"), size), start)?;
            Ok((start, e, None))
        }
    }
}
