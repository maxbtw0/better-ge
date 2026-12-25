//! Spline-Oberflächen (GE „Erstellen → Spline Oberfläche“). Der GE speichert sie in der `.i3d.shapes` (Typ 7), ohne
//! externe Shapes-Datei als `<NurbSurface>` im `<Shapes>`-Block der i3d; er liest beides. Neue landen hier immer in der
//! Shapes-Datei, vorhandene bleiben, wo sie sind. Ein `<Shape>` verweist wie auf jedes Mesh per `shapeId` darauf.
//!
//! **[V] GE 10.0.14** (T27, `getShapeVertexPositions`, Abweichung < 0,1 mm): Trotz des Namens ist es eine
//! Bézier-Fläche vom Grad `numU − 1` × `numV − 1`. Die CVs stehen zeilenweise (u läuft zuerst). GE unterteilt u in
//! `16 · numV` und v in `16 · numU` Schritte.
//!
//! Gespeichert sind nur die CVs. Das Mesh für Darstellung, Picking und Attribute wird daraus abgeleitet
//! ([`MapDocument::shape_entity`] liefert es mit).

use glam::{Vec2, Vec3};
use shapes::{Entity, Mesh, NurbSurface};

use crate::command::Command;
use crate::document::MapDocument;
use crate::insert::Builder;
use crate::math::{fmt_vec3, parse_vec3};
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

pub const TAG: &str = "NurbSurface";
/// So viele CVs müssen je Richtung bleiben (GE-Meldung „At least three control points in each direction“).
pub const MIN_POINTS: usize = 3;
/// GE: Schritte je CV der anderen Richtung.
const STEPS: usize = 16;
/// Obergrenze der Unterteilung je Richtung, damit sehr große Raster bedienbar bleiben.
const MAX_STEPS: usize = 256;

/// Richtung im CV-Raster.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Axis {
    U,
    V,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SplineSurface {
    pub name: String,
    pub num_u: usize,
    pub num_v: usize,
    /// CVs lokal zum Node, `v * num_u + u`.
    pub points: Vec<Vec3>,
}

/// Bernstein-Gewichte vom Grad `n − 1` an der Stelle `t` (de Casteljau, auch bei vielen CVs stabil).
fn bernstein(n: usize, t: f64) -> Vec<f64> {
    let mut b = vec![0.0; n];
    b[0] = 1.0;
    for k in 1..n {
        for i in (0..=k).rev() {
            let left = if i > 0 { b[i - 1] * t } else { 0.0 };
            b[i] = left + if i < k { b[i] * (1.0 - t) } else { 0.0 };
        }
    }
    b
}

impl SplineSurface {
    /// Neue Oberfläche wie im GE: 3 × 3 CVs im Meterabstand, vom Ursprung nach +X/+Z.
    pub fn new_default() -> Self {
        let points = (0..3).flat_map(|v| (0..3).map(move |u| Vec3::new(u as f32, 0.0, v as f32))).collect();
        SplineSurface { name: "splineSurfaceGeometry".into(), num_u: 3, num_v: 3, points }
    }

    pub fn is_valid(&self) -> bool {
        self.num_u >= 2 && self.num_v >= 2 && self.points.len() == self.num_u * self.num_v && self.points.iter().all(|p| p.is_finite())
    }

    pub fn point(&self, u: usize, v: usize) -> Vec3 {
        self.points[v * self.num_u + u]
    }

    /// Punkt der Fläche, `u`/`v` in 0..1.
    pub fn eval(&self, u: f32, v: f32) -> Vec3 {
        self.weighted(&bernstein(self.num_u, u as f64), &bernstein(self.num_v, v as f64))
    }

    fn weighted(&self, bu: &[f64], bv: &[f64]) -> Vec3 {
        let mut p = glam::DVec3::ZERO;
        for (row, wv) in self.points.chunks_exact(self.num_u).zip(bv) {
            for (c, wu) in row.iter().zip(bu) {
                p += c.as_dvec3() * (wu * wv);
            }
        }
        p.as_vec3()
    }

    /// Unterteilung (u, v) wie im GE.
    pub fn steps(&self) -> (usize, usize) {
        ((STEPS * self.num_v).min(MAX_STEPS), (STEPS * self.num_u).min(MAX_STEPS))
    }

    /// Abgeleitetes Dreiecksnetz, Vorderseite bei einer flachen Oberfläche nach oben.
    pub fn to_mesh(&self, id: u32, version: u8) -> Mesh {
        let (nu, nv) = self.steps();
        let basis = |n: usize, steps: usize| (0..=steps).map(|k| bernstein(n, k as f64 / steps as f64)).collect::<Vec<_>>();
        let (bu, bv) = (basis(self.num_u, nu), basis(self.num_v, nv));
        let grid: Vec<Vec3> = bv.iter().flat_map(|v| bu.iter().map(move |u| (u, v))).map(|(u, v)| self.weighted(u, v)).collect();
        let at = |u: usize, v: usize| grid[v * (nu + 1) + u];
        let mut b = Builder::default();
        for v in 0..=nv {
            for u in 0..=nu {
                let du = at((u + 1).min(nu), v) - at(u.saturating_sub(1), v);
                let dv = at(u, (v + 1).min(nv)) - at(u, v.saturating_sub(1));
                let n = dv.cross(du).try_normalize().unwrap_or(Vec3::Y);
                b.vertex(at(u, v), n, Vec2::new(u as f32 / nu as f32, v as f32 / nv as f32));
            }
        }
        let i = |u: usize, v: usize| (v * (nu + 1) + u) as u32;
        for v in 0..nv {
            for u in 0..nu {
                b.tri(i(u, v), i(u, v + 1), i(u + 1, v + 1));
                b.tri(i(u, v), i(u + 1, v + 1), i(u + 1, v));
            }
        }
        b.geometry().to_mesh(&self.name, id, version)
    }

    /// Neue Spalte (`U`) bzw. Zeile (`V`) hinter dem CV `at`, in der Mitte zum Nachbarn; hinter dem letzten wird davor
    /// eingefügt. Gibt den Index der neuen Reihe zurück.
    pub fn insert_line(&mut self, axis: Axis, at: usize) -> usize {
        let count = self.count(axis);
        let new = (at + 1).min(count - 1);
        let old = self.clone();
        self.rebuild(axis, count + 1, |k, other| {
            let get = |i: usize| old.at(axis, i, other);
            match k.cmp(&new) {
                std::cmp::Ordering::Less => get(k),
                std::cmp::Ordering::Equal => (get(new - 1) + get(new)) * 0.5,
                std::cmp::Ordering::Greater => get(k - 1),
            }
        });
        new
    }

    /// Entfernt eine Spalte (`U`) bzw. Zeile (`V`). `false`, wenn danach zu wenige CVs blieben.
    pub fn remove_line(&mut self, axis: Axis, at: usize) -> bool {
        let count = self.count(axis);
        if count <= MIN_POINTS || at >= count {
            return false;
        }
        let old = self.clone();
        self.rebuild(axis, count - 1, |k, other| old.at(axis, k + usize::from(k >= at), other));
        true
    }

    pub fn count(&self, axis: Axis) -> usize {
        if axis == Axis::U { self.num_u } else { self.num_v }
    }

    fn at(&self, axis: Axis, k: usize, other: usize) -> Vec3 {
        if axis == Axis::U { self.point(k, other) } else { self.point(other, k) }
    }

    fn rebuild(&mut self, axis: Axis, count: usize, f: impl Fn(usize, usize) -> Vec3) {
        if axis == Axis::U { self.num_u = count } else { self.num_v = count }
        let (nu, nv) = (self.num_u, self.num_v);
        self.points = (0..nv).flat_map(|v| (0..nu).map(move |u| (u, v))).map(|(u, v)| if axis == Axis::U { f(u, v) } else { f(v, u) }).collect();
    }
}

impl From<&NurbSurface> for SplineSurface {
    fn from(s: &NurbSurface) -> Self {
        let points = s.points.iter().map(|&p| Vec3::from(p)).collect();
        SplineSurface { name: s.name.clone(), num_u: s.num_u as usize, num_v: s.num_v as usize, points }
    }
}

impl SplineSurface {
    fn to_entity(&self, id: u32) -> Entity {
        let points = self.points.iter().map(|p| p.to_array()).collect();
        Entity::Surface(NurbSurface { name: self.name.clone(), id, num_u: self.num_u as u32, num_v: self.num_v as u32, points })
    }
}

/// Oberfläche samt abgeleitetem Mesh.
#[derive(Debug)]
pub(crate) struct Derived {
    /// `<NurbSurface>`; `None`: Entity der Shapes-Datei.
    pub element: Option<NodeId>,
    pub id: u32,
    pub surface: SplineSurface,
    pub mesh: Entity,
}

impl MapDocument {
    fn read_surfaces(&self) -> Vec<(Option<NodeId>, u32, SplineSurface)> {
        let entities = self.shapes().into_iter().flat_map(|s| &s.entities).filter_map(|e| match e {
            Entity::Surface(s) => Some((None, s.id, SplineSurface::from(s))),
            _ => None,
        });
        let mut out: Vec<_> = entities.filter(|e| e.2.is_valid()).collect();
        let doc = self.document();
        let Some(section) = doc.find(doc.root(), "Shapes") else { return out };
        let read = |el: NodeId| {
            let number = |name| doc.get_raw(el, name)?.trim().parse::<usize>().ok();
            let points = doc.children(el).filter(|&c| doc.tag(c) == "cv").map(|c| parse_vec3(doc.get_raw(c, "p").unwrap_or_default(), Vec3::ZERO)).collect();
            let name = doc.get(el, "name").map(|n| n.into_owned()).unwrap_or_default();
            let s = SplineSurface { name, num_u: number("numU")?, num_v: number("numV")?, points };
            s.is_valid().then_some((Some(el), number("shapeId")? as u32, s))
        };
        out.extend(doc.children(section).filter(|&el| doc.tag(el) == TAG).filter_map(read));
        out
    }

    /// Gleicht die abgeleiteten Meshes mit den gespeicherten CVs ab und meldet geänderte shapeIds in `meshes_changed`.
    pub(crate) fn sync_surfaces(&mut self) {
        if self.surfaces_revision == Some(self.revision) {
            return;
        }
        self.surfaces_revision = Some(self.revision);
        let now = self.read_surfaces();
        if now.is_empty() && self.surfaces.is_empty() {
            return;
        }
        let version = self.shapes_version();
        let mut old = std::mem::take(&mut self.surfaces);
        for (element, id, surface) in now {
            match old.iter().position(|d| d.id == id && d.surface == surface) {
                Some(i) => self.surfaces.push(Derived { element, ..old.swap_remove(i) }),
                None => {
                    self.changes.meshes_changed.push(id);
                    let mesh = Entity::Mesh(surface.to_mesh(id, version));
                    self.surfaces.push(Derived { element, id, surface, mesh });
                }
            }
        }
        self.changes.meshes_changed.extend(old.iter().map(|d| d.id));
    }

    pub(crate) fn derived_surface(&self, shape_id: u32) -> Option<&Derived> {
        self.surfaces.iter().find(|d| d.id == shape_id)
    }

    /// Gehört die shapeId einer Spline-Oberfläche? Deren Mesh ist abgeleitet und nicht direkt änderbar.
    pub fn is_surface_shape(&self, shape_id: u32) -> bool {
        self.derived_surface(shape_id).is_some()
    }

    /// Abgeleitete Meshes aller Spline-Oberflächen.
    pub fn surface_meshes(&self) -> impl Iterator<Item = &Mesh> {
        self.surfaces.iter().filter_map(|d| d.mesh.as_mesh())
    }

    /// shapeId und CV-Raster aller Spline-Oberflächen.
    pub fn surface_grids(&self) -> impl Iterator<Item = (u32, (usize, usize))> + '_ {
        self.surfaces.iter().map(|d| (d.id, (d.surface.num_u, d.surface.num_v)))
    }

    /// Spline-Oberfläche eines `<Shape>`-Nodes.
    pub fn spline_surface(&self, node: NodeId) -> Option<&SplineSurface> {
        if self.surfaces.is_empty() || !self.is_node(node) || self.tag(node) != "Shape" {
            return None;
        }
        self.derived_surface(self.shape_id(node)?).map(|d| &d.surface)
    }

    /// Legt eine Oberfläche mit der freien shapeId `id` in der Shapes-Datei an.
    pub(crate) fn create_surface(&mut self, id: u32, s: &SplineSurface) -> Result<()> {
        self.replace_shape_entity(id, Some(s.to_entity(id)))?;
        self.sync_surfaces();
        Ok(())
    }

    fn create_cv(&mut self, surface: NodeId, p: Vec3) -> Result<()> {
        let attrs = vec![("p".to_string(), fmt_vec3(p))];
        self.execute(Command::CreateNode { parent: Some(surface), index: None, tag: "cv".into(), attrs }).map(|_| ())
    }

    /// Setzt CVs und Rastergröße der Oberfläche eines Nodes. Ein Undo-Schritt bzw. Teil der offenen Transaktion.
    pub fn set_spline_surface(&mut self, node: NodeId, s: &SplineSurface) -> Result<()> {
        let d = self
            .spline_surface(node)
            .and_then(|_| self.derived_surface(self.shape_id(node)?))
            .ok_or_else(|| SceneError::Invalid("Node ist keine Spline-Oberfläche".into()))?;
        if !s.is_valid() || s.num_u < MIN_POINTS || s.num_v < MIN_POINTS {
            return Err(SceneError::Invalid(format!("Eine Spline-Oberfläche braucht mindestens {MIN_POINTS} × {MIN_POINTS} endliche Punkte")));
        }
        if d.surface == *s {
            return Ok(());
        }
        let Some(el) = d.element else {
            let id = d.id;
            self.with_transaction("Spline-Oberfläche bearbeiten", |m| m.replace_shape_entity(id, Some(s.to_entity(id))))?;
            self.sync_surfaces();
            return Ok(());
        };
        let old = d.surface.clone();
        let result = self.with_transaction("Spline-Oberfläche bearbeiten", |m| {
            let doc = m.document();
            let cvs: Vec<NodeId> = doc.children(el).filter(|&c| doc.tag(c) == "cv").collect();
            let set = |m: &mut MapDocument, node, name: &str, value| m.execute(Command::SetAttribute { node, name: name.into(), value: Some(value) }).map(|_| ());
            for (name, before, after) in [("numU", old.num_u, s.num_u), ("numV", old.num_v, s.num_v)] {
                if before != after {
                    set(m, el, name, after.to_string())?;
                }
            }
            for (i, &p) in s.points.iter().enumerate() {
                match cvs.get(i) {
                    Some(_) if old.points[i] == p => {}
                    Some(&cv) => set(m, cv, "p", fmt_vec3(p))?,
                    None => m.create_cv(el, p)?,
                }
            }
            for &node in cvs.iter().skip(s.points.len()) {
                m.execute(Command::DeleteNode { node })?;
            }
            Ok(())
        });
        self.sync_surfaces();
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::InsertKind;

    fn map() -> MapDocument {
        let text = r#"<?xml version="1.0" encoding="iso-8859-1"?>
<i3D name="t" version="1.6">
  <Files>
  </Files>
  <Materials>
  </Materials>
  <Shapes>
  </Shapes>
  <Scene>
    <TransformGroup name="group" nodeId="7"/>
  </Scene>
</i3D>
"#;
        MapDocument::from_document(i3dxml::Document::parse(text).unwrap(), None, Default::default())
    }

    /// Spitzen aus der GE-Messung (T27_probe, `C31` … `C62`): ein CV der Reihe auf 100, größte Höhe der GE-Vertices.
    #[test]
    fn matches_the_heights_measured_in_the_ge() {
        for (n, i, ge) in [(3, 1, 50.0), (4, 1, 44.444), (5, 1, 42.188), (5, 2, 37.5), (6, 2, 34.554)] {
            let points = (0..3).flat_map(|v| (0..n).map(move |u| Vec3::new(u as f32 * 0.1, if u == i { 100.0 } else { 0.0 }, v as f32 * 0.1))).collect();
            let s = SplineSurface { name: "C".into(), num_u: n, num_v: 3, points };
            let m = s.to_mesh(1, 10);
            m.validate().unwrap();
            assert_eq!(m.num_vertices(), (16 * 3 + 1) * (16 * n + 1), "{n}");
            let top = m.positions.iter().map(|p| p[1]).fold(0.0, f32::max);
            assert!((top - ge).abs() < 0.001, "{n}/{i}: {top} statt {ge}");
        }
    }

    /// `<Shape>` und Material wie in `T27_ge_create.i3d`, gespeichert vom GE 10.0.14.
    #[test]
    fn insert_creates_the_same_nodes_as_the_ge() {
        let mut m = map();
        let n = m.insert_object(InsertKind::SplineSurface).unwrap();
        let text = m.document().write();
        for part in [
            r#"<Shape name="splineSurface" shapeId="1" nodeId="8" castsShadows="false" receiveShadows="false" distanceBlending="false" materialIds="1"/>"#,
            r#"<Material name="UnnamedMaterial" materialId="1" diffuseColor="1 1 1 1""#,
        ] {
            assert!(text.contains(part), "{part} fehlt:\n{text}");
        }
        let Entity::Surface(s) = &m.shapes().unwrap().entities[0] else { panic!("Typ 7") };
        assert_eq!((s.name.as_str(), s.id, s.num_u, s.num_v, s.points[5]), ("splineSurfaceGeometry", 1, 3, 3, [2.0, 0.0, 1.0]));
        let mesh = m.mesh(n).unwrap();
        assert_eq!((mesh.num_vertices(), mesh.num_triangles()), (2401, 4608), "wie GE");
        assert!(mesh.normals.as_ref().unwrap().iter().all(|n| n[1] > 0.99));
        assert_eq!(m.take_changes().meshes_changed, [1]);
        assert_eq!(m.next_shape_id(), 2);
        assert!(m.undo());
        m.take_changes();
        assert!(!m.is_node(n) && m.shape_entity(1).is_none());
        assert!(m.shapes().unwrap().entities.is_empty());
        assert!(m.redo());
        m.take_changes();
        assert!(m.spline_surface(n).is_some());
        // eine zweite bekommt eine eigene shapeId und teilt das Material
        let b = m.insert_object(InsertKind::SplineSurface).unwrap();
        assert_eq!((m.shape_id(b), m.attr(b, "materialIds").as_deref()), (Some(2), Some("1")));
        // ein Mesh in der Shapes-Datei darf keine belegte Id bekommen
        let cube = m.insert_object(InsertKind::Primitive(crate::Primitive::Cube)).unwrap();
        assert_eq!(m.shape_id(cube), Some(3));
        assert!(m.set_shape_entity(1, None).is_err());
    }

    #[test]
    fn editing_points_and_lines_is_undoable() {
        let mut m = map();
        let n = m.insert_object(InsertKind::SplineSurface).unwrap();
        edit(m, n);
    }

    /// Ohne Shapes-Datei schreibt der GE die Oberfläche ins XML; dort bleibt sie auch beim Bearbeiten.
    #[test]
    fn surfaces_inside_the_xml_are_edited_in_place() {
        let cvs: String = (0..9).map(|i| format!("<cv p=\"{} 0 {}\"/>", i % 3, i / 3)).collect();
        let text = format!(r#"<i3D name="t" version="1.6"><Files/><Materials/><Shapes><NurbSurface name="s" shapeId="1" numU="3" numV="3">{cvs}</NurbSurface></Shapes><Scene><Shape name="a" shapeId="1" nodeId="1"/></Scene></i3D>"#);
        let m = MapDocument::from_document(i3dxml::Document::parse(text).unwrap(), None, Default::default());
        let n = m.find_by_name("a").unwrap();
        let m = edit(m, n);
        assert!(m.shapes().is_none(), "keine Shapes-Datei nötig");
        assert!(m.document().write().contains(r#"numU="4" numV="4""#));
        assert_eq!(m.document().write().matches("<cv ").count(), 16);
    }

    /// Endet mit einem Raster von 4 × 4.
    fn edit(mut m: MapDocument, n: NodeId) -> MapDocument {
        let before = m.spline_surface(n).unwrap().clone();
        m.take_changes();
        m.begin_transaction("Ziehen");
        for k in 1..=4 {
            let mut s = m.spline_surface(n).unwrap().clone();
            s.points[4].y = k as f32;
            m.set_spline_surface(n, &s).unwrap();
        }
        m.commit_transaction();
        assert_eq!(m.spline_surface(n).unwrap().point(1, 1).y, 4.0);
        assert_eq!(m.spline_surface(n).unwrap().eval(0.5, 0.5), Vec3::new(1.0, 1.0, 1.0));
        assert_eq!(m.take_changes().meshes_changed, [1]);
        assert!(m.undo());
        assert_eq!(m.take_changes().meshes_changed, [1]);
        assert_eq!(*m.spline_surface(n).unwrap(), before);
        assert!(m.redo());

        let mut s = m.spline_surface(n).unwrap().clone();
        assert!(!s.remove_line(Axis::U, 0), "mindestens drei");
        assert_eq!(s.insert_line(Axis::U, 0), 1);
        assert_eq!((s.num_u, s.num_v), (4, 3));
        assert_eq!((s.point(1, 0), s.point(3, 2)), (Vec3::new(0.5, 0.0, 0.0), Vec3::new(2.0, 0.0, 2.0)));
        assert_eq!(s.insert_line(Axis::V, 2), 2, "am Ende davor");
        assert_eq!(s.point(0, 2), Vec3::new(0.0, 0.0, 1.5));
        m.set_spline_surface(n, &s).unwrap();
        assert_eq!(*m.spline_surface(n).unwrap(), s);
        let mut t = s.clone();
        assert!(t.remove_line(Axis::V, 2) && t.remove_line(Axis::U, 1));
        assert_eq!(t.points[4].y, 4.0);
        m.set_spline_surface(n, &t).unwrap();
        assert_eq!(*m.spline_surface(n).unwrap(), t);
        assert!(m.undo());
        m.take_changes();
        assert_eq!(*m.spline_surface(n).unwrap(), s, "ein Undo-Schritt");

        let dir = std::env::temp_dir().join(format!("be-surface-{}-{}", m.name(n), std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let target = dir.join("s.i3d");
        m.save(&target).unwrap();
        let back = MapDocument::open(&target).unwrap();
        let node = back.find_by_name(&m.name(n)).unwrap();
        assert_eq!(*back.spline_surface(node).unwrap(), s);
        assert!(back.mesh(node).is_some());
        // in eine andere Map kopiert bleibt es eine bearbeitbare Oberfläche
        let mut other = map();
        other.insert_object(InsertKind::SplineSurface).unwrap();
        let copied = other.import_i3d(&target, false).unwrap().into_iter().find(|&c| other.name(c) == m.name(n)).unwrap();
        assert_eq!(other.shape_id(copied), Some(2));
        assert_eq!(*other.spline_surface(copied).unwrap(), s);
        std::fs::remove_dir_all(&dir).unwrap();
        m
    }
}
