//! Materialien (Standard-Texturen ohne GIANTS-Shader): CPU-Beschreibung, GPU-Layout, Render-Pass.

use bytemuck::{Pod, Zeroable};

use crate::textures::TextureId;

/// In welchem Pass ein Material gezeichnet wird.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum MaterialPass {
    #[default]
    Opaque,
    /// Alpha-Test (Ausschnitt) aus dem Diffuse-Alpha.
    Cutout,
    /// Alpha-Blending (`alphaBlending="true"`), ohne Tiefenschreiben.
    Blend,
}

impl MaterialPass {
    pub const ALL: [MaterialPass; 3] = [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend];

    pub fn index(self) -> usize {
        self as usize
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
    /// Diffuse-Alpha als Ausschnitt verwenden (Alpha-Test bei 0,5).
    pub alpha_test: bool,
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
        }
    }
}

impl MaterialDesc {
    pub fn pass(&self) -> MaterialPass {
        if self.blend {
            MaterialPass::Blend
        } else if self.alpha_test && self.diffuse.is_some() {
            MaterialPass::Cutout
        } else {
            MaterialPass::Opaque
        }
    }

    pub(crate) fn gpu(&self) -> GpuMaterial {
        let t = |id: Option<TextureId>| id.map_or(0, |i| i.0);
        GpuMaterial {
            color: self.color,
            pbr: [self.smoothness, self.metallic, self.occlusion, self.bump_depth],
            textures: [t(self.diffuse), t(self.normal), t(self.gloss), t(self.emissive)],
            params: [if self.pass() == MaterialPass::Cutout { 0.5 } else { 0.0 }, 0.0, 0.0, 0.0],
        }
    }
}

/// GPU-Layout; identisch zu `struct Material` in `scene.wgsl` (64 Byte). Textur-Index 0 = keine.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuMaterial {
    pub color: [f32; 4],
    /// Glätte, Metalligkeit, Verdeckung, Bump-Tiefe.
    pub pbr: [f32; 4],
    /// Diffuse, Normal, Gloss, Emissive.
    pub textures: [u32; 4],
    /// x = Alpha-Test-Schwelle (0 = aus).
    pub params: [f32; 4],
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
        assert_eq!(std::mem::size_of::<GpuMaterial>(), 64);
    }
}
