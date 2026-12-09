//! Render extraction: shape instances with world matrices, grouped by shapeId for instancing.

use std::collections::BTreeMap;

use glam::Mat4;
use i3dxml::{Document, NodeId};

/// Filter for [`crate::MapDocument::render_instances`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExtractOptions {
    /// Skip shapes that are hidden themselves or by an ancestor (`visibility="false"`). Default `true`.
    pub only_visible: bool,
    /// Skip `nonRenderable="true"` shapes (collision helpers etc.). Default `true`.
    pub skip_non_renderable: bool,
}

impl Default for ExtractOptions {
    fn default() -> Self {
        ExtractOptions { only_visible: true, skip_non_renderable: true }
    }
}

impl ExtractOptions {
    /// Every shape node, regardless of visibility/renderability.
    pub const ALL: ExtractOptions = ExtractOptions { only_visible: false, skip_non_renderable: false };
}

/// One `<Shape>` node to draw.
#[derive(Clone, Debug, PartialEq)]
pub struct RenderInstance {
    pub node: NodeId,
    /// Entity id in the `.i3d.shapes` file.
    pub shape_id: u32,
    pub world: Mat4,
    /// `materialIds` (comma separated in the i3d; one per mesh subset).
    pub material_ids: Vec<u32>,
    pub non_renderable: bool,
    pub casts_shadows: bool,
    pub receive_shadows: bool,
    /// `clipDistance` (view distance) if set.
    pub clip_distance: Option<f32>,
    /// `doubleSided="true"`: render without backface culling (GE default: single sided).
    pub double_sided: bool,
    /// `renderedInViewports` (default true).
    pub rendered_in_viewports: bool,
}

impl RenderInstance {
    pub(crate) fn read(doc: &Document, node: NodeId, world: Mat4) -> Option<RenderInstance> {
        let mut inst = RenderInstance {
            node,
            shape_id: u32::MAX,
            world,
            material_ids: Vec::new(),
            non_renderable: false,
            casts_shadows: false,
            receive_shadows: false,
            clip_distance: None,
            double_sided: false,
            rendered_in_viewports: true,
        };
        for (k, v) in doc.attrs(node) {
            match k {
                "shapeId" => inst.shape_id = v.trim().parse().ok()?,
                "materialIds" => {
                    inst.material_ids = v.split(',').filter_map(|p| p.trim().parse().ok()).collect();
                }
                "nonRenderable" => inst.non_renderable = v == "true",
                "castsShadows" => inst.casts_shadows = v == "true",
                "receiveShadows" => inst.receive_shadows = v == "true",
                "clipDistance" => inst.clip_distance = v.trim().parse().ok(),
                "doubleSided" => inst.double_sided = v == "true",
                "renderedInViewports" => inst.rendered_in_viewports = v != "false",
                _ => {}
            }
        }
        (inst.shape_id != u32::MAX).then_some(inst)
    }
}

impl RenderInstance {
    /// Shadow-only proxy [H]: `renderedInViewports="false"` together with `castsShadows="true"` (basegame: ~500
    /// shapes, e.g. the `proxyMesh` of trees next to `LOD0`/`LOD1`, typically `receiveShadows="false"`).
    /// Terrain decals (`renderedInViewports="false"`, `castsShadows="false"`) are not affected.
    pub fn is_shadow_proxy(&self) -> bool {
        !self.rendered_in_viewports && self.casts_shadows
    }
}

/// Indices into `instances` grouped by shapeId (ascending), for instanced drawing.
pub fn group_by_shape(instances: &[RenderInstance]) -> BTreeMap<u32, Vec<usize>> {
    let mut m: BTreeMap<u32, Vec<usize>> = BTreeMap::new();
    for (i, inst) in instances.iter().enumerate() {
        m.entry(inst.shape_id).or_default().push(i);
    }
    m
}
