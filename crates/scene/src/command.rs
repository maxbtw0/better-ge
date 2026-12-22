//! Editor commands. Every document change goes through [`Command`]s executed by
//! [`crate::MapDocument::execute`]; each is undoable (see `history.rs` for the exact-undo mechanism).

use i3dxml::NodeId;

use crate::math::Transform;

/// A document edit. Plain data (ids, strings), so it can be built from UI, scripts or bindings.
#[derive(Clone, Debug, PartialEq)]
pub enum Command {
    /// Set (`Some`) or remove (`None`) an attribute of any element (value unescaped).
    SetAttribute { node: NodeId, name: String, value: Option<String> },
    /// Write `translation`/`rotation`/`scale` of a scene node. Components that did not change keep their
    /// stored text; attributes that are absent and default (0 / 1) stay absent.
    SetTransform { node: NodeId, transform: Transform },
    /// [`Command::SetTransform`] for several nodes as one edit (gizmo drag of a multi-selection: consecutive
    /// batches of the same nodes merge into one delta inside a transaction).
    SetTransforms { nodes: Vec<(NodeId, Transform)> },
    /// `visibility="false"` or removes the attribute (visible is the default).
    SetVisibility { node: NodeId, visible: bool },
    Rename { node: NodeId, name: String },
    /// Create an element. `parent: None` = `<Scene>`. `index` counts scene-node children of the parent
    /// (element children for parents outside the scene; `None` = append). Attributes are placed in GE order. Scene nodes without `nodeId` get a fresh one.
    CreateNode { parent: Option<NodeId>, index: Option<usize>, tag: String, attrs: Vec<(String, String)> },
    /// Remove a node with its subtree.
    DeleteNode { node: NodeId },
    /// [`Command::DeleteNode`] for several nodes as one edit. Nodes inside another listed node are deleted with it.
    DeleteNodes { nodes: Vec<NodeId> },
    /// Reparent/reorder. `new_parent: None` = `<Scene>`; `index` as in `CreateNode` (counted without the
    /// moved node). `keep_world`: rewrite the local transform so the world transform stays the same.
    MoveNode { node: NodeId, new_parent: Option<NodeId>, index: Option<usize>, keep_world: bool },
    /// Assign (`Some(filename)`) or remove (`None`) a texture slot of a `<Material>` element
    /// (`slot` = child tag: `Texture`, `Normalmap`, `Glossmap`, `Emissivemap`, ...). `filename` is written as is
    /// (e.g. `$data/...` or relative to the i3d); an existing `<File>` with the same filename is reused,
    /// otherwise a new one with `fileId = max + 1` is appended to `<Files>`. Other attributes of an existing
    /// slot element (e.g. `bumpDepth`) are kept. Unused `<File>` entries are not removed.
    SetMaterialTexture { material: NodeId, slot: String, filename: Option<String> },
    /// Assign a `<Custommap name fileId>` override or remove it to use the shader's default texture.
    SetCustomMap { material: NodeId, name: String, filename: Option<String> },
    /// Set (`Some(value)`) or remove (`None`) a `<CustomParameter name value>` child of a `<Material>` (custom-shader
    /// parameter override). A new element goes after the last `<CustomParameter>`, otherwise first (GE 10 order:
    /// `CustomParameter, Custommap, Texture, …`).
    SetCustomParameter { material: NodeId, name: String, value: Option<String> },
    /// Assign (`Some(filename)`) or remove (`None`) the custom shader of a `<Material>` (`customShaderId`).
    /// The `<File>` is reused or created as in [`Command::SetMaterialTexture`]. Variation, parameters and
    /// custom maps are left alone (combine with other commands).
    SetCustomShader { material: NodeId, filename: Option<String> },
    /// Set (`Some(value)`) or remove (`None`) a per-shape-instance shader parameter of a `<Shape>`:
    /// `<PerInstanceMaterialParameters><PerInstanceMaterialParameter nodeId><CustomParameter materialIndex name value>`.
    /// Section and entry are created (section after `<Materials>`, entries sorted by `nodeId`) and removed
    /// again when they become empty. `value` is written as is (GE: every component followed by a space).
    SetInstanceParameter { shape: NodeId, material_index: u32, name: String, value: Option<String> },
    /// Point the attribute `attr` of any element (e.g. `detailMapId` of a terrain `<Layer>`) at the `<File>` with
    /// `filename` (reused or created as in [`Command::SetMaterialTexture`]); `None` removes the attribute.
    SetFileRef { node: NodeId, attr: String, filename: Option<String> },
}

impl Command {
    /// Short human readable label for the undo menu.
    pub fn label(&self) -> String {
        match self {
            Command::SetAttribute { name, .. } => format!("Attribut {name}"),
            Command::SetTransform { .. } | Command::SetTransforms { .. } => "Transformieren".into(),
            Command::SetVisibility { .. } => "Sichtbarkeit".into(),
            Command::Rename { .. } => "Umbenennen".into(),
            Command::CreateNode { tag, .. } => format!("{tag} erstellen"),
            Command::DeleteNode { .. } | Command::DeleteNodes { .. } => "Löschen".into(),
            Command::MoveNode { .. } => "Verschieben".into(),
            Command::SetMaterialTexture { slot, filename: Some(_), .. } => format!("{slot} zuweisen"),
            Command::SetMaterialTexture { slot, filename: None, .. } => format!("{slot} entfernen"),
            Command::SetCustomMap { name, filename: Some(_), .. } => format!("{name} zuweisen"),
            Command::SetCustomMap { name, filename: None, .. } => format!("{name} zurücksetzen"),
            Command::SetCustomParameter { name, value: Some(_), .. } => format!("Shader-Parameter {name}"),
            Command::SetCustomParameter { name, value: None, .. } => format!("Shader-Parameter {name} zurücksetzen"),
            Command::SetCustomShader { filename: Some(_), .. } => "Shader zuweisen".into(),
            Command::SetCustomShader { filename: None, .. } => "Shader entfernen".into(),
            Command::SetInstanceParameter { name, value: Some(_), .. } => format!("Instanz-Parameter {name}"),
            Command::SetInstanceParameter { name, value: None, .. } => format!("Instanz-Parameter {name} zurücksetzen"),
            Command::SetFileRef { attr, filename: Some(_), .. } => format!("{attr} zuweisen"),
            Command::SetFileRef { attr, filename: None, .. } => format!("{attr} entfernen"),
        }
    }
}

/// Result of executing a command.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CommandOutput {
    /// Node created by `CreateNode`.
    pub created: Option<NodeId>,
}

/// What changed since the last [`crate::MapDocument::take_changes`] (for incremental UI/renderer updates).
/// Lists are sorted and deduplicated.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ChangeSet {
    /// Scene nodes were added, removed or reordered/reparented (scenegraph view must be rebuilt).
    pub structure_changed: bool,
    /// Old and new parents when the only structural edits were scenegraph moves.
    /// A root-level move lists the Scene element as a parent.
    pub move_parents: Option<Vec<NodeId>>,
    /// Data-Plane-Rechtecke (fileId, [x, y, w, h] in Texeln), deren Pixel sich geändert haben.
    pub planes_changed: Vec<(u32, [usize; 4])>,
    /// Heightmap-Rechtecke ([x, y, w, h] in Texeln), deren Höhen sich geändert haben (Terrain-Pinsel, Undo).
    pub heights_changed: Vec<[usize; 4]>,
    /// Rechtecke der gepackten Textur-Weights, die sich geändert haben.
    pub weights_changed: Vec<[usize; 4]>,
    /// Terrain-Textur-Layer (`<Layers>`-Kinder, deren Dateien oder Einstellungen) haben sich geändert: Layer-Tabelle,
    /// Texturen und die (ggf. umnummerierten) Weights neu übernehmen.
    pub terrain_layers_changed: bool,
    /// `<FoliageSystem>` (MultiLayer, FoliageTypes) oder eine Foliage-Density-Map wurde strukturell geändert
    /// (Typ hinzugefügt/gelöscht, Kanäle umgebaut): Foliage neu laden.
    pub foliage_changed: bool,
    /// shapeIds, deren Spline-CVs sich geändert haben.
    pub splines_changed: Vec<u32>,
    /// shapeIds, deren Shapes-Entity ersetzt, angelegt oder entfernt wurde (Mesh neu hochladen).
    pub meshes_changed: Vec<u32>,
    /// Scene nodes that appeared (create, undo of delete, ...).
    pub added: Vec<NodeId>,
    /// Scene nodes that disappeared; their ids are dead now.
    pub removed: Vec<NodeId>,
    /// Elements whose attributes may have changed (scene nodes and others, e.g. `Material`). Pure transform and
    /// visibility edits are reported in `transforms_changed` only.
    pub attributes_changed: Vec<NodeId>,
    /// Scene nodes whose world matrix or effective visibility may have changed (whole subtrees).
    pub transforms_changed: Vec<NodeId>,
    /// `<Files>` / `<Materials>` tables were rebuilt.
    pub files_changed: bool,
    pub materials_changed: bool,
}

impl ChangeSet {
    pub fn is_empty(&self) -> bool {
        *self == ChangeSet::default()
    }

    pub(crate) fn normalize(&mut self) {
        for v in [&mut self.added, &mut self.removed, &mut self.attributes_changed, &mut self.transforms_changed] {
            v.sort_unstable();
            v.dedup();
        }
        self.splines_changed.sort_unstable();
        self.splines_changed.dedup();
        self.meshes_changed.sort_unstable();
        self.meshes_changed.dedup();
        if let Some(parents) = &mut self.move_parents {
            parents.sort_unstable();
            parents.dedup();
        }
    }
}
