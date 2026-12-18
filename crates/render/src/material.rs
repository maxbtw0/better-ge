//! Materialien: CPU-Beschreibung, GPU-Layout, Render-Pass.
//!
//! Standard-Texturen (Diffuse/Normal/Gloss/Emissive) plus die ausgewerteten Teile der GIANTS-Custom-Shader
//! ([`ShaderFamily`], siehe `docs/format/shaders.md`): Alpha aus einer Maske (`mMaskMap`/`alphaMap`),
//! Jahreszeiten-Atlas der Baum-Diffuse-Maps, Halbkugel-Oktaeder-Impostor.

use bytemuck::{Pod, Zeroable};

pub use assets::shader_xml::ShaderFamily;

use crate::textures::TextureId;

/// In welchem Pass ein Material gezeichnet wird.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialPass {
    #[default]
    Opaque,
    /// Alpha-Test (Ausschnitt).
    Cutout,
    /// Alpha-Blending (`alphaBlending="true"`), ohne Tiefenschreiben.
    Blend,
    /// Halbkugel-Oktaeder-Impostor (eigene Shader-Einstiegspunkte `vs_billboard`/`fs_billboard`, Alpha-Test).
    Impostor,
    /// Wasserfläche, zeichnet mit Farbe und Tiefe der bereits gerenderten Szene.
    Water,
    /// Im aktuellen Wetter bzw. in der aktuellen Jahreszeit unsichtbar.
    Hidden,
}

impl MaterialPass {
    pub const DRAWN: [MaterialPass; 5] = [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend, MaterialPass::Impostor, MaterialPass::Water];

    pub fn index(self) -> usize {
        self as usize
    }
}

/// Woher der Alpha-Wert (Ausschnitt) kommt.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum AlphaSource {
    /// Alpha-Kanal der Diffuse Map (bzw. `diffuseColor`).
    #[default]
    Diffuse,
    /// Rot-Kanal der Maske (`alphaMap`, Variante `ALPHA_MAP`, einkanalig BC4).
    MaskRed,
    /// Jahreszeiten-Maske der Baum-Shader (`mMaskMap`, Variante `SEASONAL`): Alpha = R (Äste) + G (Blätter).
    SeasonalMask,
}

impl AlphaSource {
    fn gpu(self) -> u32 {
        self as u32
    }
}

/// Parameter des Halbkugel-Oktaeder-Impostors (`billboardSemiOctahedronShader`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BillboardParams {
    /// `aabbCenter` (Objektraum).
    pub center: [f32; 3],
    /// `aabbHalfExtent` (Objektraum).
    pub half_extent: [f32; 3],
    /// `atlasGridSize.x` (Kacheln pro Zeile/Spalte, Standard 8).
    pub grid: f32,
}

impl Default for BillboardParams {
    fn default() -> Self {
        Self { center: [0.0; 3], half_extent: [1.0; 3], grid: 8.0 }
    }
}

/// Vertex Paint für projizierte Terrain-Decals. `T` ist die Texturreferenz der jeweiligen Ladephase.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VertexPaint<T> {
    pub diffuse: Option<T>,
    pub normal: Option<T>,
    pub noise: Option<T>,
    pub alpha: Option<T>,
    pub uv_scale: [f32; 2],
    pub alpha_shift: f32,
    pub alpha_adjust: [f32; 2],
    pub terrain_format: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OceanParams {
    pub bump_speed_scale: [f32; 3],
    pub fog_color: [f32; 4],
    pub fog_depth: [f32; 4],
    pub wind_scale: f32,
    pub wind_min: f32,
    pub flow_scale_speed_distort: [f32; 4],
    pub depth_scale: f32,
    pub ssr_roughness: f32,
    pub simple: bool,
    pub disable_ssr: bool,
}

impl Default for OceanParams {
    fn default() -> Self {
        Self {
            bump_speed_scale: [-1.0, -3.75, 0.02],
            fog_color: [0.05, 0.103, 0.13, 1.0],
            fog_depth: [1.8, 1.5, 1.0, 1.0],
            wind_scale: 0.125,
            wind_min: 0.01,
            flow_scale_speed_distort: [0.5, 10.0, 1.0, 0.5],
            depth_scale: 0.5,
            ssr_roughness: 0.0,
            simple: false,
            disable_ssr: false,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OceanMaterial {
    pub params: OceanParams,
    pub flow: Option<TextureId>,
    pub refraction_scale: f32,
    pub refraction_bump: f32,
    pub ssr: bool,
}

/// Material, wie die App es übergibt.
#[derive(Clone, Debug, PartialEq)]
pub struct MaterialDesc {
    /// Diffuse-Farbe (linear, RGBA) – wird verwendet, wenn keine Diffuse Map gesetzt/geladen ist.
    pub color: [f32; 4],
    /// Glätte 0..1 (ohne Gloss Map).
    pub smoothness: f32,
    /// Metalligkeit 0..1 (ohne Gloss Map).
    pub metallic: f32,
    /// Umgebungsverdeckung 0..1 (ohne Gloss Map).
    pub occlusion: f32,
    /// Stärke der Normal Map (GE „Bump Tiefe“, Standard 1).
    pub bump_depth: f32,
    pub diffuse: Option<TextureId>,
    pub normal: Option<TextureId>,
    pub gloss: Option<TextureId>,
    pub emissive: Option<TextureId>,
    /// Material verlangt Alpha-Blending.
    pub blend: bool,
    /// Alpha-Test (Ausschnitt) mit `alpha_threshold` aus `alpha_source`.
    pub alpha_test: bool,
    pub alpha_threshold: f32,
    pub alpha_source: AlphaSource,
    /// Maske für [`AlphaSource::MaskRed`]/[`AlphaSource::SeasonalMask`].
    pub mask: Option<TextureId>,
    /// Darstellungsfamilie (Custom-Shader).
    pub family: ShaderFamily,
    /// Diffuse Map ist ein 2×2-Jahreszeiten-Atlas (Bild oben links Frühling, oben rechts Sommer, unten links Herbst,
    /// unten rechts Äste/Winter); gezeigt wird Sommer.
    pub season_atlas: bool,
    /// `backfaceDiffuseScale` der Baum-Shader: Licht von hinten (x = Faktor für |N·L|, y = Grundwert bzw. bei
    /// Impostoren Gesamtfaktor). Foliage nutzt x für Transluzenz und y für den Exponenten der gebackenen AO.
    pub backface_diffuse: [f32; 2],
    /// Rückseiten mit umgedrehter Normale beleuchten. Im GE nur auf Verlangen des Shaders (Baum-Laub mit
    /// `isBackFaceNormalFlipped` > 0); sonst behalten sie die Normale der Vorderseite (Testszene T14a).
    pub flip_backface_normal: bool,
    pub billboard: Option<BillboardParams>,
    /// Foliage-Billboard (`fruitGrowthFoliageShader`, Variante `BILLBOARD*`): Quad zur Kamera, 8 Ansichten im Atlas.
    pub foliage_billboard: bool,
    /// Foliage `PLANT_ROTATION`: Drehung = Zufall in ±x + y (rad) statt beliebig.
    pub plant_rotation: Option<[f32; 2]>,
    pub vertex_paint: Option<VertexPaint<TextureId>>,
    pub hidden: bool,
    pub ocean: Option<OceanMaterial>,
    pub gsl_program: Option<crate::gsl::Binding<TextureId>>,
}

impl Default for MaterialDesc {
    fn default() -> Self {
        Self {
            color: [0.3, 0.3, 0.29, 1.0],
            smoothness: 0.0,
            metallic: 0.0,
            occlusion: 1.0,
            bump_depth: 1.0,
            diffuse: None,
            normal: None,
            gloss: None,
            emissive: None,
            blend: false,
            alpha_test: false,
            alpha_threshold: 0.5,
            alpha_source: AlphaSource::Diffuse,
            mask: None,
            family: ShaderFamily::Standard,
            season_atlas: false,
            backface_diffuse: [0.0, 0.0],
            flip_backface_normal: false,
            billboard: None,
            foliage_billboard: false,
            plant_rotation: None,
            vertex_paint: None,
            hidden: false,
            ocean: None,
            gsl_program: None,
        }
    }
}

/// GPU-Kennungen der Familien (siehe `mesh.wgsl`).
pub const FAMILY_STANDARD: u32 = 0;
pub const FAMILY_TREE_BRANCH: u32 = 1;
pub const FAMILY_BILLBOARD: u32 = 2;
pub const FAMILY_FOLIAGE: u32 = 3;

impl MaterialDesc {
    /// Alpha-Quelle ist geladen (sonst kein Alpha-Test).
    fn alpha_available(&self) -> bool {
        match self.alpha_source {
            AlphaSource::Diffuse => self.diffuse.is_some(),
            AlphaSource::MaskRed | AlphaSource::SeasonalMask => self.mask.is_some(),
        }
    }

    pub fn pass(&self) -> MaterialPass {
        if self.hidden {
            MaterialPass::Hidden
        } else if self.ocean.is_some() {
            MaterialPass::Water
        } else if self.is_billboard() && !self.blend {
            MaterialPass::Impostor
        } else if self.blend {
            MaterialPass::Blend
        } else if self.tests_alpha() || self.gsl_program.as_ref().is_some_and(|p| p.program.cutout) {
            MaterialPass::Cutout
        } else {
            MaterialPass::Opaque
        }
    }

    /// Alpha-Test aus Shader bzw. Diffuse-Alpha, sofern das übersetzte Programm ihn nicht abschaltet.
    fn tests_alpha(&self) -> bool {
        let off = self.gsl_program.as_ref().is_some_and(|p| p.program.alpha_test == crate::gslc::AlphaTest::Off);
        !off && self.alpha_test && self.alpha_available()
    }

    /// Material verlangt Ausschnitt, die Alpha-Quelle ist aber noch nicht geladen (Foliage wartet damit, statt
    /// volle Quads zu zeigen).
    pub fn waiting_for_alpha(&self) -> bool {
        self.alpha_test && !self.alpha_available()
    }

    /// Wird als Impostor gezeichnet (Vertex-Shader platziert die Kachel zur Kamera).
    pub fn is_billboard(&self) -> bool {
        self.family == ShaderFamily::BillboardOctahedron && self.billboard.is_some()
    }

    fn gpu_family(&self) -> u32 {
        match self.family {
            ShaderFamily::TreeBranch => FAMILY_TREE_BRANCH,
            ShaderFamily::BillboardOctahedron if self.billboard.is_some() => FAMILY_BILLBOARD,
            ShaderFamily::FruitGrowthFoliage => FAMILY_FOLIAGE,
            _ => FAMILY_STANDARD,
        }
    }

    pub(crate) fn gpu(&self) -> GpuMaterial {
        let t = |id: Option<TextureId>| id.map_or(0, |i| i.0);
        let bb = self.billboard.unwrap_or_default();
        let source = if self.alpha_available() { self.alpha_source } else { AlphaSource::Diffuse };
        let ocean = self.ocean;
        GpuMaterial {
            color: self.color,
            pbr: [self.smoothness, self.metallic, self.occlusion, self.bump_depth],
            textures: [t(self.diffuse), t(self.normal), t(self.gloss), t(self.emissive)],
            params: [
                match self.pass() {
                    // Programme, die nur selbst verwerfen (`clip`), haben keine Alpha-Schwelle.
                    MaterialPass::Cutout if self.gsl_program.as_ref().is_some_and(|p| p.program.alpha_test == crate::gslc::AlphaTest::Off) => 0.0,
                    MaterialPass::Cutout => self.alpha_threshold,
                    MaterialPass::Impostor if self.alpha_test && self.alpha_available() => self.alpha_threshold,
                    _ => 0.0,
                },
                self.backface_diffuse[0],
                self.backface_diffuse[1],
                if self.flip_backface_normal { 1.0 } else { 0.0 },
            ],
            shader: [self.gpu_family(), t(self.mask), source.gpu(), self.season_atlas as u32],
            bb_center: [bb.center[0], bb.center[1], bb.center[2], bb.grid.max(2.0)],
            bb_extent: [bb.half_extent[0], bb.half_extent[1], bb.half_extent[2], 0.0],
            plant: match self.plant_rotation {
                Some([x, y]) => [x, y, 1.0, 0.0],
                None => [0.0; 4],
            },
            paint_maps: self.vertex_paint.map_or([0; 4], |p| [t(p.diffuse), t(p.normal), t(p.noise), t(p.alpha)]),
            paint_params: self.vertex_paint.map_or([0.0; 4], |p| {
                [p.uv_scale[0], p.uv_scale[1], p.alpha_shift, if p.terrain_format { 2.0 } else { 1.0 }]
            }),
            paint_alpha: self.vertex_paint.map_or([0.0; 4], |p| [p.alpha_adjust[0], p.alpha_adjust[1], 0.0, 0.0]),
            water_fog_color: ocean.map_or([0.0; 4], |o| o.params.fog_color),
            water_fog_depth: ocean.map_or([0.0; 4], |o| o.params.fog_depth),
            water_bump: ocean.map_or([0.0; 4], |o| {
                let [x, y, scale] = o.params.bump_speed_scale;
                [x, y, scale, o.refraction_bump]
            }),
            water_flow: ocean.map_or([0.0; 4], |o| o.params.flow_scale_speed_distort),
            water_surface: ocean.map_or([0.0; 4], |o| [o.params.wind_scale, o.params.wind_min, o.params.depth_scale, o.refraction_scale]),
            gsl: [0; 4],
            gsl_params: [[0.0; 4]; crate::gslc::MAX_PARAMS],
            gsl_maps: [[0; 4]; crate::gslc::MAX_MAPS / 4],
            gsl_layers: [[0; 4]; crate::gslc::MAX_MAPS / 4 + 1],
            water_options: ocean.map_or([0; 4], |o| {
                [t(o.flow), o.params.simple as u32, o.ssr as u32, o.params.ssr_roughness.to_bits()]
            }),
        }
    }
}

/// GPU-Layout; identisch zu `struct Material` in `mesh.wgsl`. Textur-Index 0 = keine.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuMaterial {
    pub color: [f32; 4],
    /// Glätte, Metalligkeit, Verdeckung, Bump-Tiefe.
    pub pbr: [f32; 4],
    /// Diffuse, Normal, Gloss, Emissive.
    pub textures: [u32; 4],
    /// x = Alpha-Test-Schwelle (0 = aus), yz = `backfaceDiffuseScale`, w = Rückseiten-Normale umdrehen (1).
    pub params: [f32; 4],
    /// x = Familie, y = Masken-Textur, z = Alpha-Quelle, w = Jahreszeiten-Atlas.
    pub shader: [u32; 4],
    /// Impostor: xyz = `aabbCenter`, w = Rastergröße.
    pub bb_center: [f32; 4],
    /// Impostor: xyz = `aabbHalfExtent`.
    pub bb_extent: [f32; 4],
    /// Foliage: x/y = `plantRotate` (Zufall ±x, fester Winkel y), z = aktiv.
    pub plant: [f32; 4],
    /// Vertex Paint: Diffuse, Normal, Alpha-Noise, Alpha-Maske.
    pub paint_maps: [u32; 4],
    /// Vertex Paint: UV-Skalierung, alphaShift, Modus (0 = aus, 1 = Standard, 2 = Terrain-Format).
    pub paint_params: [f32; 4],
    /// Vertex Paint: Kontrast und Helligkeit der Alpha-Maske.
    pub paint_alpha: [f32; 4],
    pub water_fog_color: [f32; 4],
    pub water_fog_depth: [f32; 4],
    pub water_bump: [f32; 4],
    pub water_flow: [f32; 4],
    pub water_surface: [f32; 4],
    pub water_options: [u32; 4],
    pub gsl: [u32; 4],
    pub gsl_params: [[f32; 4]; crate::gslc::MAX_PARAMS],
    pub gsl_maps: [[u32; 4]; crate::gslc::MAX_MAPS / 4],
    /// Schichten je Texturkennung (`TexturePool::layers`): Material-Texturen, dann Custom-Maps.
    pub gsl_layers: [[u32; 4]; crate::gslc::MAX_MAPS / 4 + 1],
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pass_selection_and_gpu_layout() {
        let mut m = MaterialDesc::default();
        assert_eq!(m.pass(), MaterialPass::Opaque);
        m.alpha_test = true;
        assert_eq!(m.pass(), MaterialPass::Opaque, "Alpha-Test nur mit Diffuse Map");
        m.diffuse = Some(TextureId(3));
        assert_eq!(m.pass(), MaterialPass::Cutout);
        assert_eq!(m.gpu().params[0], 0.5);
        assert_eq!(m.gpu().textures, [3, 0, 0, 0]);
        m.blend = true;
        assert_eq!(m.pass(), MaterialPass::Blend);
        assert_eq!(m.gpu().params[0], 0.0);
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 1200);
    }

    #[test]
    fn mask_alpha_needs_loaded_mask() {
        let mut m = MaterialDesc {
            family: ShaderFamily::TreeBranch,
            alpha_test: true,
            alpha_source: AlphaSource::SeasonalMask,
            diffuse: Some(TextureId(1)),
            ..Default::default()
        };
        assert_eq!(m.pass(), MaterialPass::Opaque, "Maske noch nicht geladen");
        assert_eq!(m.gpu().shader[2], AlphaSource::Diffuse as u32);
        m.mask = Some(TextureId(7));
        assert_eq!(m.pass(), MaterialPass::Cutout);
        assert_eq!(m.gpu().shader, [FAMILY_TREE_BRANCH, 7, AlphaSource::SeasonalMask as u32, 0]);
    }

    #[test]
    fn billboard_family_needs_params() {
        let mut m = MaterialDesc { family: ShaderFamily::BillboardOctahedron, ..Default::default() };
        assert!(!m.is_billboard());
        assert_eq!(m.gpu().shader[0], FAMILY_STANDARD);
        m.billboard = Some(BillboardParams { center: [0.0, 12.0, 0.0], half_extent: [11.0, 13.0, 13.0], grid: 8.0 });
        assert!(m.is_billboard());
        assert_eq!(m.pass(), MaterialPass::Impostor);
        assert_eq!(m.gpu().params[0], 0.0, "ohne Alpha-Quelle kein Ausschnitt");
        m.alpha_test = true;
        m.diffuse = Some(TextureId(2));
        assert_eq!(m.gpu().params[0], 0.5);
        let g = m.gpu();
        assert_eq!(g.shader[0], FAMILY_BILLBOARD);
        assert_eq!(g.bb_center, [0.0, 12.0, 0.0, 8.0]);
    }
}
