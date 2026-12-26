//! „Attribute übertragen“: Eigenschaften eines Nodes gruppenweise auf andere übernehmen (Werkzeugleiste, Python-API).
//!
//! Übernommen wird der Zustand der Quelle, also auch „nicht gesetzt“: Ein Ziel mit Rigid Body verliert ihn, wenn die
//! Quelle keinen hat. Ausnahme sind Benutzerattribute, dort bleiben zusätzliche Einträge des Ziels erhalten.
//! Passt eine Gruppe nicht zum Typ von Quelle oder Ziel, wird sie übersprungen und im Bericht gezählt.

use serde::{Deserialize, Serialize};

use crate::attributes::{fields_for, Applies, Tab, UserAttrEdit, VISIBILITY_CONDITION_ATTRS};
use crate::command::Command;
use crate::document::MapDocument;
use crate::graph::NodeKind;
use crate::math::Transform;
use crate::{NodeId, SceneError};

type Result<T> = std::result::Result<T, SceneError>;

/// Attribute der Gruppe [`Group::Visibility`] neben `visibility` und den Sichtbarkeitsbedingungen.
const VISIBILITY_ATTRS: &[&str] = &["clipDistance", "minClipDistance", "objectMask"];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Group {
    Visibility,
    RigidBody,
    Shape,
    Material,
    UserAttributes,
    Transform,
}

impl Group {
    pub const ALL: [Group; 6] = [Group::Visibility, Group::RigidBody, Group::Shape, Group::Material, Group::UserAttributes, Group::Transform];

    pub fn label(self) -> &'static str {
        match self {
            Group::Visibility => t!("Visibility and clip distance"),
            Group::RigidBody => t!("Rigid Body"),
            Group::Shape => t!("Shape options"),
            Group::Material => "Material",
            Group::UserAttributes => t!("User attributes"),
            Group::Transform => t!("Transformation"),
        }
    }

    /// Name in der Python-API.
    pub fn key(self) -> &'static str {
        match self {
            Group::Visibility => "visibility",
            Group::RigidBody => "rigidBody",
            Group::Shape => "shape",
            Group::Material => "material",
            Group::UserAttributes => "userAttributes",
            Group::Transform => "transform",
        }
    }
}

/// Ausgewählte Gruppen (Transformation standardmäßig aus).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Groups {
    pub visibility: bool,
    pub rigid_body: bool,
    pub shape: bool,
    pub material: bool,
    pub user_attributes: bool,
    pub transform: bool,
}

impl Default for Groups {
    fn default() -> Self {
        Self { visibility: true, rigid_body: true, shape: true, material: true, user_attributes: true, transform: false }
    }
}

impl Groups {
    pub const NONE: Groups = Groups { visibility: false, rigid_body: false, shape: false, material: false, user_attributes: false, transform: false };

    pub fn get_mut(&mut self, g: Group) -> &mut bool {
        match g {
            Group::Visibility => &mut self.visibility,
            Group::RigidBody => &mut self.rigid_body,
            Group::Shape => &mut self.shape,
            Group::Material => &mut self.material,
            Group::UserAttributes => &mut self.user_attributes,
            Group::Transform => &mut self.transform,
        }
    }

    pub fn iter(mut self) -> impl Iterator<Item = Group> {
        Group::ALL.into_iter().filter(move |&g| *self.get_mut(g))
    }
}

/// Ergebnis von [`MapDocument::transfer_attributes`].
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TransferReport {
    /// Ziele ohne die Quelle selbst.
    pub targets: usize,
    /// Ziele, bei denen mindestens eine Gruppe passte.
    pub applied: usize,
    /// Je Gruppe die Zahl der Ziele, zu denen sie nicht passt.
    pub skipped: Vec<(Group, usize)>,
    /// Material-Slots von Zielen ohne Gegenstück in der Quelle (behalten ihr Material).
    pub kept_slots: usize,
}

impl std::fmt::Display for TransferReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", t!("{} object(s) transferred", self.applied))?;
        let nothing = self.targets - self.applied;
        if nothing > 0 {
            write!(f, "{}", t!(", {nothing} without a matching type"))?;
        }
        for (i, (g, n)) in self.skipped.iter().enumerate() {
            write!(f, "{}", t!("{} {} on {n}", if i == 0 { t!("; skipped:") } else { "," }, g.label()))?;
        }
        if self.kept_slots > 0 {
            write!(f, "{}", t!("; {} extra material slot(s) unchanged", self.kept_slots))?;
        }
        Ok(())
    }
}

impl MapDocument {
    /// Hat `node` diese Gruppe überhaupt (als Quelle wie als Ziel)?
    pub fn transferable(&self, node: NodeId, group: Group) -> bool {
        let kind = self.kind(node);
        // Eine Referenz zeigt nur auf eine andere Datei, der Editor sperrt ihre Eigenschaften bis auf die Lage.
        if !self.is_node(node) || (kind == NodeKind::ReferenceNode && group != Group::Transform) {
            return false;
        }
        match group {
            Group::Visibility => true,
            Group::RigidBody => Applies::Group.matches(kind),
            // Splines sind in der i3d ebenfalls <Shape>
            Group::Shape => kind == NodeKind::Shape && self.spline(node).is_none(),
            Group::Material => kind == NodeKind::Shape && self.spline(node).is_none() && !self.slots(node).is_empty(),
            Group::UserAttributes => self.node_id_attr(node).is_some(),
            Group::Transform => kind != NodeKind::TerrainTransformGroup,
        }
    }

    fn slots(&self, node: NodeId) -> Vec<Option<u32>> {
        self.attr(node, "materialIds").map(|v| i3dxml::id_list(&v).collect()).unwrap_or_default()
    }

    /// Übernimmt die Gruppen `groups` von `source` auf `targets` (die Quelle selbst zählt nicht als Ziel). Ein
    /// Undo-Schritt, bei Fehlern bleibt alles beim Alten.
    ///
    /// Material: Slot für Slot nach Index samt Instanz-Parametern. Hat das Ziel mehr Slots, behalten die übrigen ihr
    /// Material; überzählige Slots der Quelle entfallen (die Zahl der Slots gehört zum Mesh).
    pub fn transfer_attributes(&mut self, source: NodeId, targets: &[NodeId], groups: Groups) -> Result<TransferReport> {
        if !self.is_node(source) {
            return Err(SceneError::NotASceneNode(source));
        }
        let mut seen = std::collections::HashSet::from([source]);
        let targets: Vec<NodeId> = targets.iter().copied().filter(|&n| seen.insert(n)).collect();
        if let Some(&n) = targets.iter().find(|&&n| !self.is_node(n)) {
            return Err(SceneError::NotASceneNode(n));
        }
        let mut report = TransferReport { targets: targets.len(), ..Default::default() };
        let mut fits: std::collections::HashSet<NodeId> = Default::default();
        self.with_transaction(t!("Transfer attributes"), |m| {
            for group in groups.iter() {
                let list: Vec<NodeId> =
                    if m.transferable(source, group) { targets.iter().copied().filter(|&n| m.transferable(n, group)).collect() } else { Vec::new() };
                if list.len() < targets.len() {
                    report.skipped.push((group, targets.len() - list.len()));
                }
                fits.extend(&list);
                match group {
                    Group::Visibility => m.transfer_visibility(source, &list)?,
                    Group::RigidBody => m.transfer_rigid_body(source, &list)?,
                    Group::Shape => {
                        let names: Vec<_> = fields_for(Tab::Shape, NodeKind::Shape).map(|f| f.name).collect();
                        m.transfer_raw(source, &list, &names)?;
                    }
                    Group::Material => report.kept_slots = m.transfer_materials(source, &list)?,
                    Group::UserAttributes => m.transfer_user_attributes(source, &list)?,
                    Group::Transform => {
                        let transform = m.local_transform(source);
                        let nodes: Vec<_> = (list.into_iter().map(|n| (n, m.local_transform(n))))
                            // Kameras haben keine Skalierung
                            .map(|(n, old)| (n, old, if m.kind(n) == NodeKind::Camera { Transform { scale: old.scale, ..transform } } else { transform }))
                            .filter(|(_, old, new)| old != new)
                            .map(|(n, _, new)| (n, new))
                            .collect();
                        if !nodes.is_empty() {
                            m.execute(Command::SetTransforms { nodes })?;
                        }
                    }
                }
            }
            Ok::<_, SceneError>(())
        })?;
        report.applied = fits.len();
        Ok(report)
    }

    /// XML-Attribute wörtlich übernehmen, in der Quelle fehlende entfernen.
    fn transfer_raw(&mut self, source: NodeId, targets: &[NodeId], names: &[&str]) -> Result<()> {
        let values: Vec<Option<String>> = names.iter().map(|n| self.attr(source, n)).collect();
        for &node in targets {
            for (&name, value) in names.iter().zip(&values) {
                if self.attr(node, name) != *value {
                    self.execute(Command::SetAttribute { node, name: name.into(), value: value.clone() })?;
                }
            }
        }
        Ok(())
    }

    fn transfer_visibility(&mut self, source: NodeId, targets: &[NodeId]) -> Result<()> {
        let visible = self.own_visibility(source);
        for &node in targets {
            if self.own_visibility(node) != visible {
                self.execute(Command::SetVisibility { node, visible })?;
            }
        }
        self.transfer_raw(source, targets, &[VISIBILITY_ATTRS, VISIBILITY_CONDITION_ATTRS].concat())
    }

    fn transfer_rigid_body(&mut self, source: NodeId, targets: &[NodeId]) -> Result<()> {
        let body = self.rigid_body(source);
        let names: Vec<_> = fields_for(Tab::RigidBody, NodeKind::Shape).map(|f| f.name).collect();
        for &node in targets {
            if self.rigid_body(node) != body {
                // räumt auch die Kinder eines Verbunds auf
                self.set_rigid_body(node, body)?;
            }
        }
        self.transfer_raw(source, targets, &names)
    }

    /// Liefert die Zahl der Ziel-Slots ohne Gegenstück.
    fn transfer_materials(&mut self, source: NodeId, targets: &[NodeId]) -> Result<usize> {
        let from = self.slots(source);
        let params = self.instance_parameters(source);
        let mut kept = 0;
        for &node in targets {
            let old = self.attr(node, "materialIds").unwrap_or_default();
            let count = i3dxml::id_list(&old).count();
            kept += count.saturating_sub(from.len());
            let new = |i: usize, id| from.get(i).copied().flatten().or(id);
            if i3dxml::id_list(&old).enumerate().any(|(i, id)| new(i, id) != id) {
                let ids = i3dxml::map_id_list(&old, new);
                self.execute(Command::SetAttribute { node, name: "materialIds".into(), value: Some(ids) })?;
            }
            // Instanz-Parameter gehören zum Material des Slots: alte weg, die der Quelle dazu
            let taken = |i: u32| (i as usize) < count.min(from.len());
            let current = self.instance_parameters(node);
            for p in current.iter().filter(|p| taken(p.material_index)) {
                if !params.iter().any(|q| q.material_index == p.material_index && q.name == p.name) {
                    self.execute(Command::SetInstanceParameter { shape: node, material_index: p.material_index, name: p.name.clone(), value: None })?;
                }
            }
            for p in params.iter().filter(|p| taken(p.material_index) && !current.contains(p)) {
                let value = Some(p.value.clone());
                self.execute(Command::SetInstanceParameter { shape: node, material_index: p.material_index, name: p.name.clone(), value })?;
            }
        }
        Ok(kept)
    }

    fn transfer_user_attributes(&mut self, source: NodeId, targets: &[NodeId]) -> Result<()> {
        let attrs = self.user_attributes(source);
        let mut edits = Vec::new();
        for (&node, old) in targets.iter().zip(self.user_attributes_of(targets)) {
            for a in &attrs {
                if !old.iter().any(|o| (&o.name, &o.kind, &o.value) == (&a.name, &a.kind, &a.value)) {
                    edits.push(UserAttrEdit { node, name: a.name.clone(), value: Some((a.kind.clone(), a.value.clone())) });
                }
            }
        }
        if edits.is_empty() {
            return Ok(());
        }
        self.edit_user_attributes(t!("Transfer attributes"), &edits)
    }
}
