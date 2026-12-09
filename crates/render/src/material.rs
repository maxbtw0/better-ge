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
}

impl MaterialPass {
    pub const ALL: [MaterialPass; 4] = [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend, MaterialPass::Impostor];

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

/// Material, wie die App es übergibt.
#[derive(Clone, Copy, Debug, PartialEq)]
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
    /// Impostoren Gesamtfaktor).
    pub backface_diffuse: [f32; 2],
    /// Rückseiten mit umgedrehter Normale beleuchten (Standard für doppelseitige Shapes; Baum-Laub nur mit
    /// `isBackFaceNormalFlipped` > 0).
    pub flip_backface_normal: bool,
    pub billboard: Option<BillboardParams>,
    /// Foliage-Billboard (`fruitGrowthFoliageShader`, Variante `BILLBOARD*`): Quad zur Kamera, 8 Ansichten im Atlas.
    pub foliage_billboard: bool,
    /// Foliage `PLANT_ROTATION`: Drehung = Zufall in ±x + y (rad) statt beliebig.
    pub plant_rotation: Option<[f32; 2]>,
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
            flip_backface_normal: true,
            billboard: None,
            foliage_billboard: false,
            plant_rotation: None,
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
        if self.is_billboard() && !self.blend {
            MaterialPass::Impostor
        } else if self.blend {
            MaterialPass::Blend
        } else if self.alpha_test && self.alpha_available() {
            MaterialPass::Cutout
        } else {
            MaterialPass::Opaque
        }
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
        GpuMaterial {
            color: self.color,
            pbr: [self.smoothness, self.metallic, self.occlusion, self.bump_depth],
            textures: [t(self.diffuse), t(self.normal), t(self.gloss), t(self.emissive)],
            params: [
                match self.pass() {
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
        }
    }
}

/// GPU-Layout; identisch zu `struct Material` in `mesh.wgsl` (128 Byte). Textur-Index 0 = keine.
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
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 128);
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
