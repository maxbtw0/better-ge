//! render – eigener wgpu-Renderer für Better GE.
//!
//! Unabhängig von egui: Die API arbeitet ausschließlich mit `wgpu::Device`, `wgpu::Queue` und
//! `wgpu::RenderPass`. Die App bindet den Renderer über einen egui_wgpu-Paint-Callback ein.
//!
//! Ablauf pro Frame:
//! 1. [`SceneRenderer::prepare`] (Kamera, geänderte Instanzdaten hochladen, Culling, Draw-Liste),
//! 2. [`SceneRenderer::render`] in einen Pass auf das [`RenderTarget`],
//! 3. [`Blitter::draw`] ins Ausgabebild.
//!
//! Geometrie wird CPU-seitig als [`GeometryBatch`] gesammelt (z. B. im Lade-Thread) und auf einmal
//! hochgeladen; Instanzen kommen als [`SceneInstance`] in Slot-Reihenfolge.

#[macro_use]
extern crate i18n;

pub mod culling;
pub mod decal;
pub mod foliage;
pub mod foliage_gpu;
mod decal_gpu;
pub mod geometry;
pub mod icon;
pub mod lights;
mod ies;
pub mod material;
pub mod math;
pub mod mesh;
pub mod mesh_view;
pub mod renderer;
pub mod shader_disk;
pub mod shadow;
mod shadow_gpu;
pub mod target;
pub mod terrain;
pub mod terrain_textures;
pub mod texture_demand;
pub mod textures;

pub use glam;
pub use wgpu;

pub use math::{perspective_reverse_z, CameraParams, CameraUniform, DrawCommand, Instance, Vertex};
pub use mesh::{MeshData, MeshError, OwnedMesh};
pub use culling::{world_sphere, Frustum, LodRange};
pub use geometry::{GeometryBatch, MeshPart, MeshRange};
pub mod day;
mod environment;
pub mod exposure;
mod film;
pub mod gsl;
pub mod gslc;
pub use material::{AlphaSource, BillboardParams, MaterialDesc, MaterialPass, ShaderFamily};
pub use renderer::{Background, IconTarget, GROUND_PARALLAX_DISTANCE, draw_list_index, CullVariant, DebugView, Magnifier, MeshId, RenderSettings, RenderStats, RendererConfig, SceneInstance, SceneRenderer, SelectionStyle, DEFAULT_SELECTION_COLOR, DRAW_LISTS};
pub use textures::{request_texture_features, TextureCaps, TextureId, TexturePool};
pub use assets;

/// WGSL-Quelltexte (aus Teilen zusammengesetzt).
pub(crate) mod shaders {
    const COMMON: &str = concat!(include_str!("shaders/tonemap.wgsl"), include_str!("shaders/common.wgsl"));

    /// Meshes mit Materialien; `bindless` = Textur-Binding-Array, sonst ohne Texturen.
    pub fn mesh(bindless: bool) -> String {
        let tex = if bindless { include_str!("shaders/textures_bindless.wgsl") } else { include_str!("shaders/textures_none.wgsl") };
        format!("{COMMON}
{tex}
{}", include_str!("shaders/mesh.wgsl"))
    }

    /// Terrain mit Textur-Layern; `bindless` = Layertexturen aus dem Binding-Array (Gruppe 2).
    pub fn terrain(bindless: bool) -> String {
        let tex = if bindless { include_str!("shaders/terrain_tex_bindless.wgsl") } else { include_str!("shaders/terrain_tex_none.wgsl") };
        format!("{COMMON}
{tex}
{}", include_str!("shaders/terrain.wgsl"))
    }

    /// Aufs Terrain projizierte Decals (Mesh-Shading aus mesh.wgsl, eigener Vertex-Shader).
    pub fn decal(bindless: bool) -> String {
        format!("{}
{}", mesh(bindless), include_str!("shaders/decal.wgsl"))
    }

    /// Foliage-Instanzen (Mesh-Shading aus mesh.wgsl, eigene Vertex-Shader).
    pub fn foliage(bindless: bool) -> String {
        format!("{}
{}", mesh(bindless), include_str!("shaders/foliage.wgsl"))
    }

    /// `base` (Mesh-, Terrain- oder Foliage-Shader) mit den Einstiegen `entries` der zählenden Debug-Ansichten.
    /// `kind` = `renderer::debug_passes::PassKind`.
    pub fn overdraw(base: &str, entries: &str, kind: u32) -> String {
        let common = include_str!("shaders/overdraw.wgsl").replace("= 0u; // OVERDRAW_KIND", &format!("= {kind}u;"));
        let (enable, common) = match kind {
            0 => ("", common
                .replace("// OVERDRAW_INPUT", "@builtin(barycentric_no_perspective) bary: vec3<f32>,")
                .replace("// OVERDRAW_AREA", "let dx = dpdx(o.bary.xy);\n        let dy = dpdy(o.bary.xy);\n        area = 0.5 / max(abs(dx.x * dy.y - dx.y * dy.x), 1e-9);")),
            1 => ("enable primitive_index;\n", common
                .replace("// OVERDRAW_INPUT", "@builtin(primitive_index) prim: u32,")
                .replace("// OVERDRAW_ID", "prim = o.prim;")),
            _ => ("", common),
        };
        format!("{enable}{base}\n{common}\n{entries}")
    }

    pub fn ocean(bindless: bool, msaa: bool) -> String {
        let depth = if msaa {
            "var water_depth: texture_depth_multisampled_2d;"
        } else {
            "var water_depth: texture_depth_2d;"
        };
        // textureLoad nimmt bei MSAA den Sample-Index, sonst die Mip-Stufe.
        format!("{}\n@group(2) @binding(1) {depth}\n{}", mesh(bindless), include_str!("shaders/ocean.wgsl"))
    }

    /// Gitter, Linien.
    pub fn scene() -> String {
        format!("{COMMON}
{}", include_str!("shaders/scene.wgsl"))
    }
}
pub use foliage::{DensityMap, FoliageDesc, FoliageField, FoliageGroup, FoliageInstance, FoliageLodDesc, FoliageMapLayer, FoliagePart, FoliageStateDesc, FoliageSubLayer, FoliageTypeDesc};
pub use decal::{DecalSource, DecalVertex, TerrainDecal};
pub use terrain::{TerrainChunk, TerrainData};
pub use terrain_textures::{
    GroundLayerDesc, GroundTables, TerrainDisplacementRef, TerrainLayerDesc, TerrainWeightsRef, GROUND_SPRAY_VALUES, GROUND_TYPE_VALUES, MAX_GROUND_LAYERS, MAX_TERRAIN_LAYERS,
    TERRAIN_FALLBACK_INDEX,
};
pub use target::{Blitter, RenderTarget};
pub use shadow::{ShadowSettings, CASCADES};
pub use lights::{LocalLight, MAX_LOCAL_LIGHTS};

#[cfg(test)]
mod shader_tests {
    use naga::valid::Capabilities;

    fn validate_with(src: &str, caps: Capabilities) {
        let module = naga::front::wgsl::parse_str(src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
        builtin_indices_only_in_entry_points(&module);
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps)
            .validate(&module)
            .unwrap_or_else(|e| panic!("{}", e.emit_to_string(src)));
    }


    /// `instance_index`/`vertex_index` nur direkt im Entry Point lesen: naga addiert für DX12 (HLSL) den
    /// `first_instance`/`first_vertex`-Offset nur dort. Reicht ein Entry Point seine Eingabe-Struktur an eine
    /// Hilfsfunktion weiter, fehlt der Offset, und jeder Draw liest die Instanzen des ersten (früherer Bug: fast
    /// alle deckenden Meshes und alle Schatten verschwanden).
    fn builtin_indices_only_in_entry_points(module: &naga::Module) {
        use naga::{Binding, BuiltIn, TypeInner};
        let is_index = |b: &Option<Binding>| matches!(b, Some(Binding::BuiltIn(BuiltIn::InstanceIndex | BuiltIn::VertexIndex)));
        for (_, f) in module.functions.iter() {
            for arg in &f.arguments {
                let carries = is_index(&arg.binding)
                    || matches!(&module.types[arg.ty].inner, TypeInner::Struct { members, .. } if members.iter().any(|m| is_index(&m.binding)));
                assert!(!carries, "Hilfsfunktion {:?} bekommt instance_index/vertex_index – unter DX12 fehlt dort der Draw-Offset", f.name);
            }
        }
    }

    #[test]
    fn helper_taking_instance_index_is_rejected() {
        let src = "struct I { @builtin(instance_index) i: u32 };
fn helper(in: I) -> u32 { return in.i; }
@vertex fn vs(in: I) -> @builtin(position) vec4<f32> { return vec4<f32>(f32(helper(in))); }";
        let module = naga::front::wgsl::parse_str(src).unwrap();
        assert!(std::panic::catch_unwind(|| builtin_indices_only_in_entry_points(&module)).is_err());
    }

    fn validate(src: &str) {
        validate_with(src, Capabilities::default());
    }

    #[test]
    fn scene_shader_is_valid() {
        validate(&super::shaders::scene());
    }

    #[test]
    fn mesh_shader_is_valid_with_and_without_bindless() {
        validate(&super::shaders::mesh(false));
        validate_with(
            &super::shaders::mesh(true),
            Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        );
    }

    #[test]
    fn terrain_shader_is_valid_with_and_without_bindless() {
        validate(&super::shaders::terrain(false));
        validate_with(
            &super::shaders::terrain(true),
            Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        );
    }

    #[test]
    fn decal_shader_is_valid_with_and_without_bindless() {
        validate(&super::shaders::decal(false));
        validate_with(
            &super::shaders::decal(true),
            Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        );
    }

    #[test]
    fn foliage_shader_is_valid_with_and_without_bindless() {
        validate(&super::shaders::foliage(false));
        validate_with(
            &super::shaders::foliage(true),
            Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
        );
    }

    /// Jede DebugView hat im Shader eine Konstante mit demselben Wert und einen Fall in debug_shade.
    #[test]
    fn every_debug_view_is_handled_in_the_shader() {
        let src = include_str!("shaders/common.wgsl");
        let body = &src[src.find("fn debug_shade(").expect("debug_shade")..];
        for v in super::DebugView::ALL.iter().skip(1) {
            let n = *v as u32;
            let found = body.lines().filter_map(|l| l.trim().strip_prefix("case ")?.split_once(':'))
                .any(|(labels, _)| labels.split(',').any(|l| l.trim() == format!("{n}u")));
            assert!(found, "{v:?} ({n}) fehlt in debug_shade");
        }
        let consts = src.lines().filter(|l| l.starts_with("const DBG_")).count();
        assert_eq!(consts, super::DebugView::ALL.len() - 1, "DBG_-Konstanten");
        assert!(src.contains("const DBG_TERRAIN_SLOPES: u32 = 19u;"));
        assert!(src.contains("const DBG_ALBEDO: u32 = 1u;"));
    }

    #[test]
    fn overdraw_shaders_are_valid() {
        let bindless = Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING;
        for kind in 0..3 {
            for b in [false, true] {
                for (base, entries) in [
                    (super::shaders::mesh(b), include_str!("shaders/overdraw_mesh.wgsl")),
                    (super::shaders::terrain(b), include_str!("shaders/overdraw_terrain.wgsl")),
                    (super::shaders::foliage(b), include_str!("shaders/overdraw_foliage.wgsl")),
                ] {
                    let caps = Capabilities::SHADER_BARYCENTRICS | Capabilities::PRIMITIVE_INDEX;
                    validate_with(&super::shaders::overdraw(&base, entries, kind), if b { caps | bindless } else { caps });
                }
            }
        }
    }

    #[test]
    fn day_blend_shader_is_valid() {
        validate(include_str!("shaders/day_blend.wgsl"));
    }

    #[test]
    fn blit_shader_is_valid() {
        validate(concat!(include_str!("shaders/tonemap.wgsl"), include_str!("shaders/blit.wgsl")));
    }

    #[test]
    fn ocean_shader_is_valid_with_and_without_msaa_and_bindless() {
        for msaa in [false, true] {
            validate(&super::shaders::ocean(false, msaa));
            validate_with(
                &super::shaders::ocean(true, msaa),
                Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY | Capabilities::TEXTURE_AND_SAMPLER_BINDING_ARRAY_NON_UNIFORM_INDEXING,
            );
        }
    }
}
