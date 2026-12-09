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

/// Die Sonne der Szene: erstes `<Light type="directional">`, bevorzugt mit Namen `sun` (mapUS: `sun`, FS25-Maps
/// haben genau eine). Unsichtbare Lichter zählen nicht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunLight {
    pub node: NodeId,
    /// Richtung **zur** Sonne (Welt, normiert): GIANTS-Lichter strahlen entlang ihrer lokalen −Z-Achse.
    pub direction: glam::Vec3,
    /// `color` (linear, Standard 1 1 1).
    pub color: glam::Vec3,
}

impl crate::document::MapDocument {
    /// Sonne der Szene (siehe [`SunLight`]).
    pub fn sun_light(&self) -> Option<SunLight> {
        let mut best: Option<(bool, SunLight)> = None;
        for &n in self.nodes() {
            if self.kind(n) != crate::graph::NodeKind::Light || self.attr(n, "type").as_deref() != Some("directional") || !self.is_visible(n) {
                continue;
            }
            let Some(w) = self.world_matrix(n) else { continue };
            let z = glam::Mat3::from_mat4(w).z_axis;
            if z.length_squared() < 1e-12 {
                continue;
            }
            let color = self
                .attr(n, "color")
                .map(|c| c.split_ascii_whitespace().filter_map(|v| v.parse::<f32>().ok()).collect::<Vec<_>>())
                .filter(|v| v.len() >= 3)
                .map_or(glam::Vec3::ONE, |v| glam::Vec3::new(v[0], v[1], v[2]));
            let named = self.name(n).eq_ignore_ascii_case("sun");
            let l = SunLight { node: n, direction: z.normalize(), color };
            if best.as_ref().is_none_or(|(b, _)| named && !*b) {
                best = Some((named, l));
            }
        }
        best.map(|b| b.1)
    }
}

#[cfg(test)]
mod sun_tests {
    use crate::paths::PathConfig;

    fn map(scene: &str) -> crate::document::MapDocument {
        let xml = format!(r#"<?xml version="1.0" encoding="iso-8859-1"?><i3D name="t" version="1.6"><Scene>{scene}</Scene></i3D>"#);
        let doc = i3dxml::Document::from_bytes(xml.as_bytes()).unwrap();
        crate::document::MapDocument::from_document(doc, None, PathConfig::with_data_dir("C:/game/data"))
    }

    /// mapUS-Sonne: `rotation="-47.2604 -28.1861 0"` → Richtung zur Sonne ≈ (−0,321, 0,734, 0,598) (47° hoch).
    #[test]
    fn sun_from_directional_light() {
        let m = map(r#"<Light name="spot" type="spot" rotation="-90 0 0" nodeId="1"/>
<TransformGroup name="g" rotation="0 0 0" nodeId="2"><Light name="sun" translation="0 400 0" rotation="-47.2604 -28.1861 0" type="directional" color="1 0.9 0.8" nodeId="3"/></TransformGroup>"#);
        let s = m.sun_light().unwrap();
        assert_eq!(m.name(s.node), "sun");
        assert!((s.direction - glam::Vec3::new(-0.321, 0.734, 0.598)).length() < 0.01, "{}", s.direction);
        assert_eq!(s.color, glam::Vec3::new(1.0, 0.9, 0.8));
    }

    #[test]
    fn prefers_light_named_sun_and_ignores_hidden() {
        let m = map(r#"<Light name="fill" type="directional" rotation="-90 0 0" nodeId="1"/>
<Light name="sun" type="directional" rotation="-30 0 0" nodeId="2"/>
<Light name="sun2" type="directional" rotation="-60 0 0" visibility="false" nodeId="3"/>"#);
        let s = m.sun_light().unwrap();
        assert_eq!(m.name(s.node), "sun");
        assert_eq!(s.color, glam::Vec3::ONE);
        // rotation −90° um X: lokale +Z zeigt nach oben
        let only = map(r#"<Light name="l" type="directional" rotation="-90 0 0" nodeId="1"/>"#).sun_light().unwrap();
        assert!((only.direction - glam::Vec3::Y).length() < 1e-4);
        assert!(map(r#"<Light name="p" type="point" nodeId="1"/>"#).sun_light().is_none());
    }

    #[test]
    fn sun_direction_follows_parent_rotation_and_is_independent_of_light_translation() {
        let moved = map(r#"<TransformGroup name="g" translation="85 10 5" nodeId="1">
<Light name="sun" translation="100 400 -50" rotation="-30 0 0" type="directional" nodeId="2"/></TransformGroup>"#);
        let rotated = map(r#"<TransformGroup name="g" translation="85 10 5" rotation="0 90 0" nodeId="1">
<Light name="sun" translation="100 400 -50" rotation="-30 0 0" type="directional" nodeId="2"/></TransformGroup>"#);
        let direction = moved.sun_light().unwrap().direction;
        assert!(direction.abs_diff_eq(glam::Vec3::new(0.0, 0.5, 0.8660254), 1e-5));
        assert!(rotated.sun_light().unwrap().direction.abs_diff_eq(glam::Vec3::new(0.8660254, 0.5, 0.0), 1e-5));
    }
}
