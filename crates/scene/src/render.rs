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

/// Die Sonne der Szene: ein gewöhnliches `<Light type="directional">` (der Name `sun` ist nur Konvention; bei
/// mehreren gewinnt das mit Namen `sun`, sonst das erste). Unsichtbare Lichter zählen nicht.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SunLight {
    pub split_lambda: f32,
    pub split_count: usize,
    pub shadow_far: f32,
    pub extrusion: f32,
    pub node: NodeId,
    /// Richtung **zur** Sonne (Welt, normiert): GIANTS-Lichter strahlen entlang ihrer lokalen −Z-Achse.
    pub direction: glam::Vec3,
    /// `color` (linear, Standard 1 1 1).
    pub color: glam::Vec3,
    /// `castShadowMap`.
    pub cast_shadow: bool,
}

/// Punkt- oder Spotlicht der Szene (Weltkoordinaten).
#[derive(Clone, Debug, PartialEq)]
pub struct LocalLight {
    pub right: glam::Vec3,
    pub profile: Option<std::path::PathBuf>,
    pub scattering: f32,
    pub scatter_angle: f32,
    pub shadow_bias: f32,
    pub shadow_far: f32,
    pub node: NodeId,
    pub position: glam::Vec3,
    /// Abstrahlrichtung (lokale −Z-Achse, normiert).
    pub direction: glam::Vec3,
    pub color: glam::Vec3,
    /// `range` (Standard 500).
    pub range: f32,
    /// Voller Öffnungswinkel in Grad (`coneAngle`), `None` = Punktlicht.
    pub cone_angle: Option<f32>,
    /// `dropOff` (Spot, Standard 5).
    pub drop_off: f32,
    pub diffuse: bool,
    pub specular: bool,
    pub cast_shadow: bool,
}

/// Alle sichtbaren Lichtquellen der Szene.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SceneLights {
    pub sun: Option<SunLight>,
    pub local: Vec<LocalLight>,
    /// Lichter-Knoten der Szene (auch unsichtbare): Änderungen an ihnen oder Vorfahren erfordern Neuberechnung.
    pub nodes: Vec<NodeId>,
}

impl crate::document::MapDocument {
    /// Sichtbare Lichter der Szene: Sonne (siehe [`SunLight`]) sowie Punkt- und Spotlichter.
    pub fn scene_lights(&self) -> SceneLights {
        let mut out = SceneLights { sun: self.sun_light(), ..Default::default() };
        let num = |n, name: &str, default: f32| self.attr(n, name).and_then(|v| v.trim().parse::<f32>().ok()).unwrap_or(default);
        for &n in self.nodes() {
            if self.kind(n) != crate::graph::NodeKind::Light {
                continue;
            }
            out.nodes.push(n);
            let kind = self.attr(n, "type");
            let spot = kind.as_deref() == Some("spot");
            if !(spot || kind.as_deref() == Some("point")) || !self.is_visible(n) {
                continue;
            }
            let Some(w) = self.world_matrix(n) else { continue };
            let z = glam::Mat3::from_mat4(w).z_axis;
            let flag = |name: &str, default: bool| self.attr(n, name).map_or(default, |v| v.trim() == "true");
            out.local.push(LocalLight {
                right: w.x_axis.truncate().normalize_or(glam::Vec3::X),
                profile: self.attr(n, "iesProfileFileId").and_then(|v| v.parse().ok())
                    .and_then(|id| self.file(id)).map(|f| f.path.clone()),
                scattering: if flag("scattering", false) { num(n, "scatteringIntensity", 1.0).max(0.0) } else { 0.0 },
                scatter_angle: num(n, "scatteringConeAngle", 0.0),
                shadow_bias: num(n, "depthMapBias", 0.0012),
                shadow_far: num(n, "shadowFarDistance", 1000.0),
                node: n,
                position: w.w_axis.truncate(),
                direction: -z.normalize_or(glam::Vec3::Z),
                color: self.light_color(n),
                range: num(n, "range", 500.0).max(0.0),
                cone_angle: spot.then(|| num(n, "coneAngle", 60.0)),
                drop_off: num(n, "dropOff", 5.0),
                diffuse: flag("emitDiffuse", true),
                specular: flag("emitSpecular", true),
                cast_shadow: flag("castShadowMap", false),
            });
        }
        out
    }

    fn light_color(&self, n: NodeId) -> glam::Vec3 {
        self.attr(n, "color")
            .and_then(|c| crate::attributes::parse_color(&c))
            .map_or(glam::Vec3::ONE, |v| glam::Vec3::new(v[0] as f32, v[1] as f32, v[2] as f32))
    }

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
            let color = self.light_color(n);
            let named = self.name(n).eq_ignore_ascii_case("sun");
            let cast_shadow = self.attr(n, "castShadowMap").is_some_and(|v| v.trim() == "true");
            let num = |key| self.attr(n, key).and_then(|v| v.trim().parse::<f32>().ok()).filter(|v| v.is_finite());
            let l = SunLight {
                node: n, direction: z.normalize(), color, cast_shadow,
                split_lambda: num("shadowMapSplitDistancesParameter").unwrap_or(0.9).clamp(0.0, 1.0),
                split_count: num("numShadowMapSplits").unwrap_or(1.).max(1.) as usize,
                shadow_far: num("shadowFarDistance").unwrap_or(1000.).max(1.0),
                extrusion: num("shadowExtrusionDistance").unwrap_or(400.).max(0.0),
            };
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
    fn point_and_spot_lights_are_collected_in_world_space() {
        let m = map(r#"<TransformGroup name="g" translation="10 0 0" nodeId="1">
<Light name="p" translation="0 5 0" type="point" color="0.25 0.5 1" range="6" nodeId="2"/>
<Light name="s" translation="0 4 0" rotation="-90 0 0" type="spot" range="13" coneAngle="115" dropOff="4" emitSpecular="false" castShadowMap="true" nodeId="3"/>
<Light name="off" type="point" visibility="false" nodeId="4"/></TransformGroup>
<Light name="sun" type="directional" rotation="-90 0 0" nodeId="5"/>"#);
        let l = m.scene_lights();
        assert_eq!(l.nodes.len(), 4);
        assert!(l.sun.is_some_and(|s| !s.cast_shadow));
        assert_eq!(l.local.len(), 2, "unsichtbares Licht fehlt");
        let p = &l.local[0];
        assert_eq!((p.position, p.color, p.range, p.cone_angle), (glam::Vec3::new(10.0, 5.0, 0.0), glam::Vec3::new(0.25, 0.5, 1.0), 6.0, None));
        let s = &l.local[1];
        assert!(s.direction.abs_diff_eq(glam::Vec3::NEG_Y, 1e-5), "Spot zeigt nach unten: {}", s.direction);
        assert_eq!((s.cone_angle, s.drop_off, s.diffuse, s.specular, s.cast_shadow), (Some(115.0), 4.0, true, false, true));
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
