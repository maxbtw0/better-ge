//! Szenen-Aktionen des Field Toolkits. Jede öffentliche Funktion ist **ein** Undo-Schritt.

use glam::{Mat4, Vec2, Vec3};

use super::{geom, note_text, Field, FIELDS_ROOT_CALLBACK};
use crate::command::Command;
use crate::document::MapDocument;
use crate::math::{fmt_vec3, Transform};
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Terrainhöhe an Welt-x/z.
pub type HeightFn<'a> = &'a dyn Fn(f32, f32) -> Option<f32>;

impl MapDocument {
    /// `f` als ein Undo-Schritt (bei Fehler alles zurück). Verschachtelt: läuft in der äußeren Transaktion.
    pub fn with_transaction<T>(&mut self, label: &str, f: impl FnOnce(&mut Self) -> Result<T>) -> Result<T> {
        let outer = !self.in_transaction();
        if outer {
            self.begin_transaction(label);
        }
        let r = f(self);
        if outer {
            match &r {
                Ok(_) => self.commit_transaction(),
                Err(_) => self.cancel_transaction(),
            }
        }
        r
    }

    fn world_of(&self, n: NodeId) -> Mat4 {
        self.world_matrix(n).unwrap_or(Mat4::IDENTITY)
    }

    /// Lokale Translation unter `parent` für eine Weltposition.
    fn local_pos(&self, parent: Option<NodeId>, world: Vec3) -> Vec3 {
        parent.map_or(world, |p| self.world_of(p).inverse().transform_point3(world))
    }

    fn create_tg(&mut self, parent: Option<NodeId>, name: &str, translation: Vec3) -> Result<NodeId> {
        let mut attrs = vec![("name".to_string(), name.to_string())];
        if translation != Vec3::ZERO {
            attrs.push(("translation".into(), fmt_vec3(translation)));
        }
        Ok(self.execute(Command::CreateNode { parent, index: None, tag: "TransformGroup".into(), attrs })?.created.expect("created"))
    }

    /// GE „Feld-Rootnode erstellen“: `fields` unter dem obersten Node `gameplay` (sonst unter der Szene) mit
    /// UserAttribute `onCreate`. Existiert schon eine Wurzel, wird sie zurückgegeben.
    pub fn create_fields_root(&mut self) -> Result<NodeId> {
        if let Some(r) = self.fields_root() {
            return Ok(r);
        }
        let parent = self.roots().into_iter().find(|&n| self.name(n) == "gameplay");
        self.with_transaction("Feld-Wurzel erstellen", |m| {
            let root = m.create_tg(parent, "fields", Vec3::ZERO)?;
            m.set_user_attribute(root, "onCreate", "scriptCallback", FIELDS_ROOT_CALLBACK)?;
            Ok(root)
        })
    }

    /// Nächster freier Name `fieldNN` (NN = Anzahl + 1, bei Kollision weiterzählen).
    pub fn next_field_name(&self) -> String {
        let set = self.field_set();
        let names: std::collections::HashSet<String> = set.root.map(|r| self.children(r).into_iter().map(|c| self.name(c)).collect()).unwrap_or_default();
        let mut i = set.fields.len() + set.others.len() + 1;
        loop {
            let n = format!("field{i:02}");
            if !names.contains(&n) {
                return n;
            }
            i += 1;
        }
    }

    /// Neues Feld aus Weltpunkten (≥ 3). Der Feld-Node sitzt auf `center` (Zeichenmodus: Polygon-Mitte auf dem
    /// Terrain), Indikatoren und Notiz ebenda. Legt bei Bedarf die Feld-Wurzel an. Wählt das Feld aus.
    pub fn create_field(&mut self, points: &[Vec3], center: Vec3) -> Result<NodeId> {
        if points.len() < 3 {
            return Err(SceneError::Invalid("ein Feld braucht mindestens 3 Punkte".into()));
        }
        let name = self.next_field_name();
        let field = self.with_transaction("Feld erstellen", |m| {
            let root = m.create_fields_root()?;
            let field = m.create_tg(Some(root), &name, m.local_pos(Some(root), center))?;
            let poly = m.create_tg(Some(field), "polygonPoints", Vec3::ZERO)?;
            for (i, &p) in points.iter().enumerate() {
                let local = m.local_pos(Some(poly), p);
                m.create_tg(Some(poly), &format!("point{}", i + 1), local)?;
            }
            let ind = m.create_tg(Some(field), "nameIndicator", Vec3::ZERO)?;
            let area = geom::area_ha(&points.iter().map(|p| Vec2::new(p.x, p.z)).collect::<Vec<_>>());
            m.execute(Command::CreateNode {
                parent: Some(ind),
                index: None,
                tag: "Note".into(),
                attrs: vec![
                    ("name".into(), "Note".into()),
                    ("text".into(), note_text(&name, area)),
                    ("color".into(), "4278190080".into()),
                    ("fixedSize".into(), "true".into()),
                ],
            })?;
            m.create_tg(Some(field), "teleportIndicator", Vec3::ZERO)?;
            for (k, t, v) in [
                ("angle", "integer", "0"),
                ("missionAllowed", "boolean", "true"),
                ("missionOnlyGrass", "boolean", "false"),
                ("nameIndicatorIndex", "string", "1"),
                ("polygonIndex", "string", "0"),
                ("teleportIndicatorIndex", "string", "2"),
            ] {
                m.set_user_attribute(field, k, t, v)?;
            }
            Ok(field)
        })?;
        self.selection.set([field]);
        Ok(field)
    }

    fn field_or_err(&self, node: NodeId) -> Result<Field> {
        let f = self.field_of(node).ok_or_else(|| SceneError::Invalid("kein Feld ausgewählt".into()))?;
        self.field_set().fields.into_iter().find(|x| x.node == f).ok_or_else(|| SceneError::Invalid("Feld liegt nicht unter der Feld-Wurzel".into()))
    }

    /// Setzt den Feld-Node auf `target` (Welt), alle Kinder behalten ihre Weltlage.
    pub fn move_field_pivot(&mut self, field: NodeId, target: Vec3) -> Result<()> {
        let f = self.field_or_err(field)?;
        let parent = self.parent(f.node);
        let old = self.local_transform(f.node);
        let new_world = {
            let mut w = self.world_of(f.node);
            w.w_axis = target.extend(1.0);
            w
        };
        let new_local = Transform { translation: self.local_pos(parent, target), ..old };
        let inv = new_world.inverse();
        let mut nodes = vec![(f.node, new_local)];
        for c in self.children(f.node) {
            let t = Transform::from_matrix(&(inv * self.world_of(c)));
            nodes.push((c, t));
        }
        self.with_transaction("Feld-Pivot", |m| {
            m.execute(Command::SetTransforms { nodes })?;
            Ok(())
        })
    }

    /// GE „Feld-Pivot anpassen“: Node auf Punkt 1.
    pub fn adjust_field_pivot(&mut self, field: NodeId) -> Result<()> {
        let f = self.field_or_err(field)?;
        let p = f.points.first().ok_or_else(|| SceneError::Invalid("Feld ohne Polygonpunkte".into()))?.world;
        self.move_field_pivot(f.node, p)
    }

    /// Node in die Polygon-Mitte (Polylabel) auf Terrainhöhe (GE-Aktion „Node ins Polygon verschieben“).
    pub fn center_field_pivot(&mut self, field: NodeId, height: HeightFn) -> Result<()> {
        let f = self.field_or_err(field)?;
        let l = f.label().ok_or_else(|| SceneError::Invalid("Polygon hat weniger als 3 Punkte".into()))?;
        let y = height(l.x, l.y).unwrap_or(f.world.y);
        self.move_field_pivot(f.node, Vec3::new(l.x, y, l.y))
    }

    /// Polygonpunkte auf Terrainhöhe.
    pub fn align_field_points(&mut self, field: NodeId, height: HeightFn) -> Result<usize> {
        let f = self.field_or_err(field)?;
        let mut nodes = Vec::new();
        for p in &f.points {
            let Some(y) = height(p.world.x, p.world.z) else { continue };
            if (y - p.world.y).abs() < 1e-4 {
                continue;
            }
            let parent = self.parent(p.node);
            let t = self.local_transform(p.node);
            nodes.push((p.node, Transform { translation: self.local_pos(parent, Vec3::new(p.world.x, y, p.world.z)), ..t }));
        }
        let n = nodes.len();
        if n > 0 {
            self.with_transaction("Punkte ausrichten", |m| m.execute(Command::SetTransforms { nodes }).map(|_| ()))?;
        }
        Ok(n)
    }

    /// Punkte `point1…n` benennen.
    pub fn rename_field_points(&mut self, field: NodeId) -> Result<usize> {
        let f = self.field_or_err(field)?;
        let cmds: Vec<Command> = f
            .points
            .iter()
            .enumerate()
            .filter(|(i, p)| self.name(p.node) != format!("point{}", i + 1))
            .map(|(i, p)| Command::Rename { node: p.node, name: format!("point{}", i + 1) })
            .collect();
        let n = cmds.len();
        if n > 0 {
            self.execute_all("Punkte umbenennen", cmds)?;
        }
        Ok(n)
    }

    /// Notiz-Text („name&#xA;x.xx ha“) aktualisieren; `true` wenn geändert.
    pub fn update_field_note(&mut self, field: NodeId) -> Result<bool> {
        let f = self.field_or_err(field)?;
        let Some(note) = f.note else { return Ok(false) };
        let text = f.note_text();
        if self.attr(note, "text").as_deref() == Some(text.as_str()) {
            return Ok(false);
        }
        self.execute(Command::SetAttribute { node: note, name: "text".into(), value: Some(text) })?;
        Ok(true)
    }

    /// Feld umbenennen und Notiz nachziehen.
    pub fn rename_field(&mut self, field: NodeId, name: &str) -> Result<()> {
        let f = self.field_or_err(field)?;
        self.with_transaction("Feld umbenennen", |m| {
            if f.name != name {
                m.execute(Command::Rename { node: f.node, name: name.into() })?;
            }
            m.update_field_note(f.node)?;
            Ok(())
        })
    }

    /// GE „Polygonpunkte vereinfachen“ (Visvalingam-Whyatt, Schwelle m²): überflüssige Punkt-Nodes löschen,
    /// Rest umbenennen und auf das Terrain setzen. Rückgabe: entfernte Punkte.
    pub fn simplify_field_points(&mut self, field: NodeId, threshold: f32, height: HeightFn) -> Result<usize> {
        let f = self.field_or_err(field)?;
        let keep = geom::simplify_vw(&f.polygon_xz(), threshold);
        let removed: Vec<NodeId> = f.points.iter().enumerate().filter(|(i, _)| !keep.contains(i)).map(|(_, p)| p.node).collect();
        let n = removed.len();
        if n == 0 {
            return Ok(0);
        }
        self.with_transaction("Punkte vereinfachen", |m| {
            for node in removed {
                m.execute(Command::DeleteNode { node })?;
            }
            m.rename_field_points(f.node)?;
            m.align_field_points(f.node, height)?;
            m.update_field_note(f.node)?;
            Ok(n)
        })
    }

    /// Polygonpunkt einfügen (nach Punkt `after`, Weltposition).
    pub fn insert_field_point(&mut self, field: NodeId, after: usize, world: Vec3) -> Result<NodeId> {
        let f = self.field_or_err(field)?;
        let poly = f.polygon.ok_or_else(|| SceneError::Invalid("Feld ohne polygonPoints".into()))?;
        let local = self.local_pos(Some(poly), world);
        self.with_transaction("Punkt einfügen", |m| {
            let n = m
                .execute(Command::CreateNode {
                    parent: Some(poly),
                    index: Some((after + 1).min(f.points.len())),
                    tag: "TransformGroup".into(),
                    attrs: vec![("name".into(), "point".into()), ("translation".into(), fmt_vec3(local))],
                })?
                .created
                .expect("created");
            m.rename_field_points(f.node)?;
            m.update_field_note(f.node)?;
            Ok(n)
        })
    }

    /// Feld-Nodes in genau dieser Reihenfolge an den Anfang der Feld-Wurzel setzen.
    pub fn reorder_fields(&mut self, order: &[NodeId]) -> Result<()> {
        let root = self.fields_root().ok_or_else(|| SceneError::Invalid("keine Feld-Wurzel".into()))?;
        if self.children(root).iter().take(order.len()).eq(order.iter()) {
            return Ok(());
        }
        self.move_scene_nodes(order, Some(root), Some(0)).map(|_| ())
    }

    /// UserAttribute eines Felds setzen (`angle` integer, `missionAllowed`/`missionOnlyGrass` boolean).
    pub fn set_field_attribute(&mut self, field: NodeId, name: &str, kind: &str, value: &str) -> Result<()> {
        let f = self.field_or_err(field)?;
        self.set_user_attribute(f.node, name, kind, value)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::PathConfig;

    fn map() -> MapDocument {
        let xml = r#"<i3D name="t"><Files/><Scene>
  <TransformGroup name="gameplay" translation="5 0 0" nodeId="1"/>
</Scene></i3D>"#;
        let d = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
        MapDocument::from_document(d, None, PathConfig::default())
    }

    fn square(x: f32, z: f32, s: f32) -> Vec<Vec3> {
        vec![Vec3::new(x, 1.0, z), Vec3::new(x + s, 1.0, z), Vec3::new(x + s, 2.0, z + s), Vec3::new(x, 2.0, z + s)]
    }

    #[test]
    fn create_field_builds_ge_structure_in_one_undo_step() {
        let mut m = map();
        let before = m.document().to_bytes().unwrap();
        let f = m.create_field(&square(100.0, 200.0, 100.0), Vec3::new(150.0, 1.5, 250.0)).unwrap();
        let set = m.field_set();
        assert_eq!(set.fields.len(), 1);
        let fd = &set.fields[0];
        assert_eq!(fd.node, f);
        assert_eq!(fd.name, "field01");
        assert_eq!(m.name(m.parent(set.root.unwrap()).unwrap()), "gameplay");
        assert!((fd.world - Vec3::new(150.0, 1.5, 250.0)).length() < 1e-4, "Node in der Mitte: {:?}", fd.world);
        assert_eq!(fd.points.len(), 4);
        assert!((fd.points[2].world - Vec3::new(200.0, 2.0, 300.0)).length() < 1e-3);
        assert!((fd.area_ha() - 1.0).abs() < 1e-5);
        assert_eq!(m.attr(fd.note.unwrap(), "text").unwrap(), "field01&#xA;1.00 ha");
        assert!(String::from_utf8_lossy(&m.document().to_bytes().unwrap()).contains("field01&amp;#xA;1.00 ha"), "GE-Escaping");
        assert_ne!(fd.teleport_indicator, fd.name_indicator);
        assert_eq!(fd.attribute("angle"), Some("0"));
        assert_eq!(m.selection.nodes(), &[f]);
        assert!(m.undo());
        assert!(!m.can_undo(), "ein Undo-Schritt");
        assert_eq!(m.document().to_bytes().unwrap(), before);
    }

    #[test]
    fn pivot_center_align_simplify() {
        let mut m = map();
        let mut pts = square(0.0, 0.0, 100.0);
        pts.insert(1, Vec3::new(50.0, 1.0, 0.0)); // überflüssig
        let f = m.create_field(&pts, Vec3::new(50.0, 0.0, 50.0)).unwrap();
        m.adjust_field_pivot(f).unwrap();
        let fd = m.field_set().fields.remove(0);
        assert!((fd.world - pts[0]).length() < 1e-4);
        for (p, q) in fd.points.iter().zip(&pts) {
            assert!((p.world - *q).length() < 1e-3, "Punkte bleiben");
        }
        let h = |_x: f32, z: f32| Some(z * 0.1);
        m.center_field_pivot(f, &h).unwrap();
        let fd = m.field_set().fields.remove(0);
        assert!((fd.world - Vec3::new(50.0, 5.0, 50.0)).length() < 1.0, "{:?}", fd.world);
        assert_eq!(m.align_field_points(f, &h).unwrap(), 5);
        assert!(m.field_set().fields[0].points.iter().all(|p| (p.world.y - p.world.z * 0.1).abs() < 1e-3));
        assert_eq!(m.simplify_field_points(f, 5.0, &h).unwrap(), 1);
        let fd = m.field_set().fields.remove(0);
        assert_eq!(fd.points.len(), 4);
        assert_eq!(m.name(fd.points[1].node), "point2");
        m.rename_field(f, "field07").unwrap();
        assert_eq!(m.attr(m.field_set().fields[0].note.unwrap(), "text").unwrap(), "field07&#xA;1.00 ha");
    }

    #[test]
    fn reorder_moves_block_to_front() {
        let mut m = map();
        let a = m.create_field(&square(0.0, 0.0, 10.0), Vec3::ZERO).unwrap();
        let b = m.create_field(&square(20.0, 0.0, 10.0), Vec3::ZERO).unwrap();
        assert_eq!(m.name(b), "field02");
        m.reorder_fields(&[b, a]).unwrap();
        let set = m.field_set();
        assert_eq!(set.fields.iter().map(|f| f.node).collect::<Vec<_>>(), vec![b, a]);
    }
}
