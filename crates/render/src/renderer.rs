//! Szenen-Renderer: Geometrie-Arena, Instanzen mit CPU-Culling, Draw-Liste, Terrain, Pipelines.
//!
//! Aufbau (vorbereitet für GPU-driven Rendering):
//! - **Geometrie-Arena**: alle Meshes liegen in *einem* Vertex- und *einem* Indexpuffer
//!   (`base_vertex`/`first_index` pro Mesh, siehe [`GeometryBatch`]).
//! - **Instanzen**: ein globaler Storage-Buffer (`array<Instance>`), nach Mesh sortiert. Die Instanzen
//!   werden in Slot-Reihenfolge übergeben ([`SceneRenderer::set_scene_instances`]) und einzeln
//!   aktualisiert ([`SceneRenderer::update_instances`]) – nur geänderte Instanzen gehen zur GPU.
//! - **Culling** (CPU, pro Frame bei Kamera-/Instanzänderung): Sichtbarkeit, `clipDistance`, LOD-Bereich,
//!   Frustum gegen die Bounding-Sphere. Ergebnis ist eine Indexliste (`visible: array<u32>`) und pro Mesh
//!   ein [`DrawCommand`] im Layout von `DrawIndexedIndirectArgs`. Später kann ein Compute-Shader dieselbe
//!   Struktur erzeugen.

use std::borrow::Cow;
use std::sync::Arc;
use std::time::Instant;

use glam::{Mat4, Vec3, Vec4};
use rayon::prelude::*;
use wgpu::util::DeviceExt;

use crate::environment::Environment;
use crate::culling::{within_view_distance, world_sphere, Frustum, LodRange};
use crate::geometry::{GeometryBatch, MeshRange};
use crate::material::{GpuMaterial, MaterialDesc, MaterialPass};
use crate::math::{CameraParams, CameraUniform, DrawCommand, Instance, Vertex};
use crate::terrain::{patch_mesh, TerrainChunk, TerrainData};
use crate::shadow::{LightBox, ShadowSettings, ShadowUniform, CASCADES};
use crate::shadow_gpu::{shadow_kind, ShadowGpu, SHADOW_KINDS};
use crate::target::RenderTarget;
use crate::terrain_textures::{TerrainLayerDesc, TerrainTextures, TerrainWeightsRef};
use crate::texture_demand::{DemandScan, DemandView};
use crate::textures::{TextureCaps, TextureId, TexturePool};

/// Konfiguration der Render-Ziele, für die die Pipelines gebaut werden.
#[derive(Clone, Copy, Debug)]
pub struct RendererConfig {
    pub color_format: wgpu::TextureFormat,
    pub depth_format: wgpu::TextureFormat,
    pub sample_count: u32,
}

impl Default for RendererConfig {
    fn default() -> Self {
        Self {
            color_format: crate::target::HDR_FORMAT,
            depth_format: crate::target::DEPTH_FORMAT,
            sample_count: crate::target::DEFAULT_MSAA,
        }
    }
}

/// Standard-Sonnenintensität (Lambert-Skala vor dem Tonemapping). Abgestimmt an der Händlerfläche von mapUS:
/// besonnter Asphalt ≈ Mittelfarbe der Textur (vorher 1,5 → deutlich zu hell gegenüber dem GE).
pub const DEFAULT_SUN_INTENSITY: f32 = 1.0;

/// Hintergrund des schattierten Viewports.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Background {
    /// Himmel mit Wolken und Sonne.
    #[default]
    Sky,
    /// Gleichmäßiges Grau wie im GIANTS Editor (Szenen ohne Terrain).
    Grey,
    /// Dunkel ([`RenderSettings::clear_color`]), solange nichts geöffnet ist.
    Dark,
}

/// Anzeigefarbe von [`Background::Grey`] (sRGB), gemessen an GE-Screenshots: 168/255.
const GREY_BACKGROUND: f32 = 168.0 / 255.0;

impl RenderSettings {
    /// Vorschau, soweit die Ansicht sie zeigt: Debug-Ansichten ohne Farbkurve bleiben bei der festen Beleuchtung.
    fn active_day(&self) -> Option<&crate::day::DayPreview> {
        self.day.as_ref().filter(|_| self.debug_view.tonemapped())
    }

    fn sky_visible(&self) -> bool {
        self.background == Background::Sky && !self.wireframe
    }

    /// Farbe freier Pixel vor dem Blit. Debug-Ansichten überspringen dort die Farbkurve.
    fn background_color(&self) -> [f64; 4] {
        if self.background != Background::Grey || self.wireframe {
            return self.clear_color;
        }
        let display = Vec3::splat(srgb_to_linear(self.viewport_grey));
        let c = if self.debug_view == DebugView::Standard { inverse_aces(display) } else { display };
        [c.x as f64, c.y as f64, c.z as f64, 1.0]
    }
}

/// Darstellungsoptionen (später: Viewport-Menü).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RenderSettings {
    pub weather: [f32; 4],
    /// Umgebungsvorschau (Uhrzeit, Jahreszeit, Wetter); `None` = feste Beleuchtung aus der Szene.
    pub day: Option<crate::day::DayPreview>,
    pub show_grid: bool,
    pub show_axes: bool,
    pub show_terrain: bool,
    /// Hintergrund des schattierten Viewports (Drahtgitter: immer dunkel).
    pub background: Background,
    /// Neutraler Hintergrund in sRGB (0–1).
    pub viewport_grey: f32,
    /// Drahtgitter statt schattiert (nur wenn das Gerät `POLYGON_MODE_LINE` hat).
    pub wireframe: bool,
    /// Darstellung ausgewählter Objekte.
    pub selection_style: SelectionStyle,
    /// Auswahlfarbe (sRGB, 0–1). Gilt für Einfärbung, Drahtgitter und die Markierung ausgeblendeter Meshes.
    pub selection_color: Vec3,
    /// `clipDistance` beachten (aus = unbegrenzte Sichtweite; LOD-Bereiche gelten immer).
    pub use_view_distance: bool,
    /// Terrain-Detail: Chunk wird unterteilt, solange Abstand < Chunkgröße · Faktor.
    pub terrain_detail: f32,
    /// Richtung *zur* Sonne.
    pub sun_direction: Vec3,
    pub sun_intensity: f32,
    /// Sonnenfarbe (linear, `color` des Richtungslichts).
    pub sun_color: Vec3,
    /// Sonnenschatten (Cascaded Shadow Maps).
    pub shadows: ShadowSettings,
    /// Die Sonne wirft Schatten (`castShadowMap` des Richtungslichts; ohne Szenenlicht aus). Gilt zusätzlich zu
    /// `shadows.enabled` (Benutzereinstellung).
    pub sun_shadows: bool,
    /// Hintergrundfarbe (linear).
    pub clear_color: [f64; 4],
    /// Materialtexturen verwenden (aus = nur Farben/Zahlenwerte).
    pub textures: bool,
    /// Normal Maps verwenden.
    pub normal_maps: bool,
    /// Normal Maps in DirectX-Konvention (Y−) lesen; Standard OpenGL (Y+), an mapUS plausibilisiert [H].
    pub normal_map_directx: bool,
    /// Faktor für das Umgebungslicht.
    pub ambient: f32,
    /// Terrain-Textur-Layer anzeigen (aus = einfarbig).
    pub terrain_textures: bool,
    /// Layer-Index für Terrain-Texel ohne Gewicht (Summe 0).
    pub terrain_fallback_layer: u32,
    /// Foliage (Gras, Feldfrüchte, Bodenbewuchs, Steine) anzeigen.
    pub show_foliage: bool,
    /// Faktor auf die Foliage-Sichtweiten (`viewDistance` der Foliage-XMLs).
    pub foliage_distance: f32,
    /// Feldboden (DetailLayer `groundDetail`: gegrubbert, gepflügt, …) anzeigen.
    pub ground_detail: bool,
    /// Faktor auf das Bodenrelief: Displacement (Grund-Layer und Feldboden) und Parallax des Feldbodens (0 = flach).
    pub ground_parallax: f32,
    /// Pflugschar (`customLayer` von „plowed“) auf gepflügten Feldern einblenden. GIANTS blendet sie nur, wo das Spiel
    /// zur Laufzeit ein Flag in die Displacement-Karte schreibt (hinter dem Pflug) – im Editor gibt es das nicht.
    pub plow_share: bool,
    /// Debug-Ansicht (Ansicht → Debug, wie im GIANTS Editor). `Standard` = normale Beleuchtung.
    pub debug_view: DebugView,
    /// Weiche Schatten (PCF-Filter); aus = harte Kanten (ein Vergleich je Pixel).
    pub soft_shadows: bool,
    pub ge_lighting: bool,
    /// Auswahl hervorheben (Ansicht → Anzeigen → Ausgewählt).
    pub show_selection: bool,
    /// Terrain-Decals projizieren (Ansicht → Anzeigen → Terrain-Decals).
    pub show_decals: bool,
    /// Terrain-Drahtgitter über dem schattierten Terrain (Ansicht → Anzeigen → Terrain Drahtgitter).
    pub terrain_wireframe: bool,
    /// Pixel-Lupe um den Mauszeiger (Ansicht → Pixel-Lupenmodus); None = aus.
    pub magnifier: Option<Magnifier>,
}

/// Pixel-Lupe: vergrößert einen Kreis um `center` (Pixel im Zielbild, oben links = 0) im Blit.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Magnifier {
    pub center: [f32; 2],
    /// Radius des Lupenkreises in Pixeln.
    pub radius: f32,
    /// Vergrößerung (z. B. 8 = ein Quellpixel wird 8×8 Pixel groß, ohne Filterung).
    pub zoom: f32,
}

/// Debug-Ansichten (Ansicht → Debug). Reihenfolge = Shader-Konstante (`as u32`), siehe common.wgsl.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum DebugView {
    #[default]
    Standard = 0,
    // Material
    Albedo = 1,
    Normals = 2,
    TangentSpaceNormals = 3,
    Smoothness = 4,
    Metalness = 5,
    AmbientOcclusion = 6,
    VertexColor = 7,
    VertexAlpha = 8,
    AlphaTestBlend = 9,
    // Beleuchtung
    DiffuseLighting = 10,
    SpecularLighting = 11,
    IndirectLighting = 12,
    ShadowSplits = 13,
    // Leistung
    TriangleDensity = 14,
    MipLevels = 15,
    DrawCalls = 16,
    MeshLod = 17,
    // Misc
    Depth = 18,
    TerrainSlopes = 19,
    // Nachträglich ergänzt (Reihenfolge = Shader-Konstante, nicht Menü)
    BakedAmbientOcclusion = 20,
    ScreenSpaceAmbientOcclusion = 21,
    SpecularOcclusion = 22,
    Wetness = 23,
    Porosity = 24,
    ClearCoatIntensity = 25,
    ClearCoatSmoothness = 26,
    ParallaxHeight = 27,
    Parallax = 28,
    Custom1 = 29,
    Custom2 = 30,
    LightGrid = 31,
    ShadowCasters = 32,
    ShadingRate = 33,
    QuadOverdraw = 34,
    AlphaOverdraw = 35,
    ZPassOverdraw = 36,
    MotionVectors = 37,
}

impl DebugView {
    /// Alle Ansichten in Shader-Reihenfolge (Index = `as u32`).
    pub const ALL: [DebugView; 38] = [
        DebugView::Standard,
        DebugView::Albedo,
        DebugView::Normals,
        DebugView::TangentSpaceNormals,
        DebugView::Smoothness,
        DebugView::Metalness,
        DebugView::AmbientOcclusion,
        DebugView::VertexColor,
        DebugView::VertexAlpha,
        DebugView::AlphaTestBlend,
        DebugView::DiffuseLighting,
        DebugView::SpecularLighting,
        DebugView::IndirectLighting,
        DebugView::ShadowSplits,
        DebugView::TriangleDensity,
        DebugView::MipLevels,
        DebugView::DrawCalls,
        DebugView::MeshLod,
        DebugView::Depth,
        DebugView::TerrainSlopes,
        DebugView::BakedAmbientOcclusion,
        DebugView::ScreenSpaceAmbientOcclusion,
        DebugView::SpecularOcclusion,
        DebugView::Wetness,
        DebugView::Porosity,
        DebugView::ClearCoatIntensity,
        DebugView::ClearCoatSmoothness,
        DebugView::ParallaxHeight,
        DebugView::Parallax,
        DebugView::Custom1,
        DebugView::Custom2,
        DebugView::LightGrid,
        DebugView::ShadowCasters,
        DebugView::ShadingRate,
        DebugView::QuadOverdraw,
        DebugView::AlphaOverdraw,
        DebugView::ZPassOverdraw,
        DebugView::MotionVectors,
    ];

    /// Ob die GPU die Ansicht darstellen kann (Dreiecksdichte hat ohne Zusatzpass eine Näherung).
    pub fn supported(self, features: wgpu::Features) -> bool {
        self != DebugView::QuadOverdraw || features.contains(wgpu::Features::PRIMITIVE_INDEX)
    }

    /// Der Blit wendet das Tonemapping an. Die AO-Ansichten brauchen es, weil der Blit ihnen erst die Verdeckung aus dem
    /// Tiefenbild gibt; die Beleuchtungsansichten rechnen es selbst (`debug_shade`), alle übrigen zeigt der GE ohne.
    pub fn tonemapped(self) -> bool {
        matches!(self, DebugView::Standard | DebugView::AmbientOcclusion | DebugView::ScreenSpaceAmbientOcclusion)
    }

    /// Ansichten mit eigener Farbskala für Zähler, ohne Himmel, Gitter und Auswahl.
    pub fn counts(self) -> bool {
        matches!(self, DebugView::QuadOverdraw | DebugView::AlphaOverdraw | DebugView::ZPassOverdraw)
    }
}

/// Darstellung ausgewählter Objekte im Viewport.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SelectionStyle {
    /// Ganzes Objekt in der Auswahlfarbe einfärben (mit Leuchtrand).
    #[default]
    Tint,
    /// Objekt normal schattiert, Dreieckskanten in der Auswahlfarbe darüber (wie im GE). Braucht
    /// `POLYGON_MODE_LINE`; ohne wird eingefärbt.
    Wireframe,
}

/// Standard-Auswahlfarbe (sRGB): Gelb-Orange, entspricht der früher fest eingebauten Farbe (linear 1 / 0,45 / 0,05).
pub const DEFAULT_SELECTION_COLOR: Vec3 = Vec3::new(1.0, 0.70, 0.25);

fn srgb_to_linear(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

/// Umkehrung von `tonemap_aces` (tonemap.wgsl): Linearwert, der nach dem Tonemapping die lineare Farbe `y` ergibt.
/// Damit erscheinen Auswahl-Drahtgitter und Linien genau in der eingestellten Farbe. Bei kräftigen Farben sind
/// einzelne Kanäle negativ (das HDR-Ziel speichert sie).
fn inverse_aces(y: Vec3) -> Vec3 {
    use glam::Mat3;
    // Zeilen wie im Shader
    let input = Mat3::from_cols_array(&[0.59719, 0.35458, 0.04823, 0.07600, 0.90834, 0.01566, 0.02840, 0.13383, 0.83777]).transpose();
    let output = Mat3::from_cols_array(&[1.60475, -0.53108, -0.07367, -0.10208, 1.10813, -0.00605, -0.00327, -0.07276, 1.07602]).transpose();
    let t = output.inverse() * y.clamp(Vec3::ZERO, Vec3::splat(0.95));
    let curve = |t: f32| {
        // (1 − t·0,983729)·v² + (0,0245786 − t·0,432951)·v − (0,000090537 + t·0,238081) = 0
        let (a, b, c) = (1.0 - t * 0.983729, 0.0245786 - t * 0.432951, -(0.000090537 + t * 0.238081));
        (-b + (b * b - 4.0 * a * c).max(0.0).sqrt()) / (2.0 * a)
    };
    input.inverse() * Vec3::new(curve(t.x), curve(t.y), curve(t.z)) / 1.5
}

/// Blit-Parameter aus den Einstellungen: Debug-Ansicht (ohne Tonemapping) und Pixel-Lupe.
pub(crate) fn blit_uniform(st: &RenderSettings) -> crate::target::BlitUniform {
    let mut u = crate::target::BlitUniform::default();
    u.flags[0] = if st.debug_view.tonemapped() { 0.0 } else { 1.0 };
    u.flags[3] = match st.debug_view {
        DebugView::QuadOverdraw => 2.0,
        v if v.counts() => 1.0,
        _ => 0.0,
    };
    if let Some(m) = st.magnifier {
        u.magnifier = [m.center[0], m.center[1], m.radius.max(0.0), m.zoom.max(1.0)];
        u.flags[1] = 1.0;
    }
    if let Some(d) = st.active_day() {
        u.env = [1.0, d.exposure, d.shadows_max, d.highlights_min];
        u.grading = d.grading;
    }
    u
}

impl SelectionStyle {
    /// Uniform-Werte: rgb = Farbe (linear; beim Drahtgitter vor dem Tonemapping), w = 1, wenn Meshes eingefärbt werden.
    pub fn uniform(self, srgb: Vec3, wire_available: bool) -> [f32; 4] {
        let lin = Vec3::new(srgb_to_linear(srgb.x), srgb_to_linear(srgb.y), srgb_to_linear(srgb.z));
        if self == SelectionStyle::Wireframe && wire_available {
            inverse_aces(lin).extend(0.0).to_array()
        } else {
            lin.extend(1.0).to_array()
        }
    }
}

/// Pipeline einer Auswahl-Einblendung nach dem transparenten Pass.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SelectionOverlay {
    /// Halbtransparente Fläche (ausgeblendete, aber ausgewählte Meshes).
    HiddenFill,
    /// Kanten in der Auswahlfarbe.
    Wire,
}

/// Welche Draw-Listen mit welcher Einblendung gezeichnet werden.
fn selection_overlays(style: SelectionStyle, wire_available: bool) -> Vec<(SelectionOverlay, usize)> {
    if style == SelectionStyle::Wireframe && wire_available {
        // auch ausgeblendete ausgewählte Meshes nur als Kanten (wie im GE)
        vec![(SelectionOverlay::Wire, HIDDEN_HIGHLIGHT_LIST), (SelectionOverlay::Wire, SELECTION_WIRE_LIST)]
    } else {
        vec![(SelectionOverlay::HiddenFill, HIDDEN_HIGHLIGHT_LIST)]
    }
}

/// Reichweite (m) des Feldboden-Parallax; ausgeblendet ab 60 % davon.
pub const GROUND_PARALLAX_DISTANCE: f32 = 60.0;

impl Default for RenderSettings {
    fn default() -> Self {
        Self {
            weather: [0.3, 0.0, 0.0, 0.0],
            day: None,
            show_grid: true,
            show_axes: true,
            show_terrain: true,
            background: Background::Sky,
            viewport_grey: GREY_BACKGROUND,
            wireframe: false,
            selection_style: SelectionStyle::Tint,
            selection_color: DEFAULT_SELECTION_COLOR,
            use_view_distance: true,
            terrain_detail: 2.0,
            sun_direction: Vec3::new(0.45, 0.8, 0.35),
            sun_intensity: DEFAULT_SUN_INTENSITY,
            sun_color: Vec3::new(1.0, 0.96, 0.9),
            shadows: ShadowSettings::default(),
            sun_shadows: true,
            clear_color: [0.012, 0.013, 0.016, 1.0],
            textures: true,
            normal_maps: true,
            normal_map_directx: false,
            ambient: 1.0,
            terrain_textures: true,
            terrain_fallback_layer: 0,
            show_foliage: true,
            foliage_distance: 1.0,
            ground_detail: true,
            ground_parallax: 1.0,
            plow_share: false,
            debug_view: DebugView::Standard,
            soft_shadows: true,
            ge_lighting: false,
            show_selection: true,
            show_decals: true,
            terrain_wireframe: false,
            magnifier: None,
        }
    }
}

/// Handle auf ein hochgeladenes Mesh (einen Indexbereich der Arena).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct MeshId(pub u32);

/// Eine Instanz, wie die App sie übergibt (Slot-Reihenfolge).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SceneInstance {
    /// Nur für die Vorschau, unabhängig von der Dokument-Sichtbarkeit.
    pub invalid_attributes: bool,
    pub uv0_as_uv1: bool,
    pub overrides: crate::gsl::Overrides,
    pub mesh: MeshId,
    pub model: Mat4,
    /// Linearer RGB-Grundfarbwert (nur Anzeige ohne Material, z. B. Tests).
    pub color: Vec4,
    /// Index in die Materialtabelle ([`SceneRenderer::set_materials`]); 0 = Standardmaterial.
    pub material: u32,
    /// Sichtweite (`f32::INFINITY` = unbegrenzt).
    pub clip_distance: f32,
    pub lod: Option<LodRange>,
    pub visible: bool,
    pub selected: bool,
    /// Auch dann eine Auswahl-Markierung zeichnen, wenn das Mesh im Hauptpass ausgeblendet ist.
    pub highlight_hidden: bool,
    /// `doubleSided="true"`: ohne Backface-Culling zeichnen (sonst einseitig wie im GE).
    pub double_sided: bool,
    /// Impostor (`billboardSemiOctahedronShader`, Baum-LOD1). Die Platzierung zur Kamera und die Kachelwahl macht
    /// der Vertex-Shader anhand der Material-Familie ([`crate::MaterialDesc::billboard`]); das Flag dient der App
    /// (doppelseitig) und steht informativ in `Instance.params.y`.
    pub billboard: bool,
    /// Mesh nicht zeichnen, Slot aber behalten (z. B. terrainDecal, das nur projiziert erscheint; die
    /// Projektion nutzt Material/Auswahl/Sichtbarkeit dieses Slots).
    pub hide_mesh: bool,
    /// `castsShadows`: wirft Sonnenschatten.
    pub casts_shadows: bool,
    /// `receiveShadows`: empfängt Sonnenschatten.
    pub receive_shadows: bool,
    /// Schatten-Proxy (`renderedInViewports="false"` + `castsShadows`): nur im Shadow-Pass [H].
    pub shadow_only: bool,
}

/// Rasterizer-Variante einer Instanz: Culling (einseitig/doppelseitig) × Windung (gespiegelt bei negativer
/// Determinante der Weltmatrix). Jede Variante hat je Material-Pass eine eigene Pipeline.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct CullVariant {
    pub double_sided: bool,
    /// Weltmatrix spiegelt (det < 0) → Dreiecke erscheinen im Uhrzeigersinn, `FrontFace::Cw`.
    pub mirrored: bool,
}

impl CullVariant {
    pub const COUNT: usize = 4;
    pub const ALL: [CullVariant; 4] = [
        CullVariant { double_sided: false, mirrored: false },
        CullVariant { double_sided: false, mirrored: true },
        CullVariant { double_sided: true, mirrored: false },
        CullVariant { double_sided: true, mirrored: true },
    ];

    /// Variante für eine Instanz.
    pub fn of(double_sided: bool, model: &Mat4) -> CullVariant {
        CullVariant { double_sided, mirrored: model.determinant() < 0.0 }
    }

    pub fn index(self) -> usize {
        self.double_sided as usize * 2 + self.mirrored as usize
    }

    /// Culling-Modus der Pipeline.
    pub fn cull_mode(self) -> Option<wgpu::Face> {
        (!self.double_sided).then_some(wgpu::Face::Back)
    }

    /// Windung der Vorderseite: Meshes sind CCW modelliert (an mapUS verifiziert); eine spiegelnde
    /// Weltmatrix dreht die Windung im Bild um. Projektion ohne Y-Flip, Reverse-Z ändert nur die Tiefe.
    pub fn front_face(self) -> wgpu::FrontFace {
        if self.mirrored {
            wgpu::FrontFace::Cw
        } else {
            wgpu::FrontFace::Ccw
        }
    }
}

/// Anzahl Draw-Listen: Material-Pass × Cull-Variante.
pub const DRAW_LISTS: usize = MaterialPass::DRAWN.len() * CullVariant::COUNT;
const HIDDEN_HIGHLIGHT_LIST: usize = DRAW_LISTS;
/// Sichtbare ausgewählte Meshes für das Auswahl-Drahtgitter ([`SelectionStyle::Wireframe`]).
const SELECTION_WIRE_LIST: usize = DRAW_LISTS + 1;
const SCENE_DRAW_LISTS: usize = DRAW_LISTS + 2;

/// Index der Draw-Liste (Pass-weise hintereinander: deckend, Ausschnitt, Blending).
pub fn draw_list_index(pass: MaterialPass, variant: CullVariant) -> usize {
    pass.index() * CullVariant::COUNT + variant.index()
}

impl SceneInstance {
    pub fn new(mesh: MeshId, model: Mat4) -> Self {
        Self {
            mesh,
            overrides: Default::default(),
            model,
            color: Vec4::new(0.5, 0.5, 0.5, 1.0),
            material: 0,
            clip_distance: f32::INFINITY,
            lod: None,
            visible: true,
            selected: false,
            highlight_hidden: false,
            double_sided: false,
            billboard: false,
            invalid_attributes: false,
            uv0_as_uv1: false,
            hide_mesh: false,
            casts_shadows: false,
            receive_shadows: false,
            shadow_only: false,
        }
    }

    /// a > 1.5 markiert die Auswahl (Shader hebt hervor).
    fn color_alpha(&self) -> f32 {
        if self.selected { 2.0 } else { 1.0 }
    }

    /// GPU-Daten; `lod_code` = LOD-Stufe + 1 (0 = keine LOD-Gruppe) für die Debug-Ansicht MeshLod.
    fn gpu(&self, lod_code: u32) -> Instance {
        let mut c = self.color;
        c.w = self.color_alpha();
        let mut i = Instance::new(self.model, c);
        i.params[0] = self.material;
        i.params[1] = self.billboard as u32 | ((self.uv0_as_uv1 as u32) << 1) | (lod_code.min(63) << 2) | ((self.casts_shadows as u32) << 8);
        i.params[2] = self.receive_shadows as u32;
        i.params[3] = self.overrides.mask;
        i.overrides = self.overrides.values;
        i
    }
}

/// Statistik für Statusleiste/Overlay.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RenderStats {
    pub meshes: u32,
    /// Alle Instanzen (inkl. ausgeblendeter/gecullter).
    pub instances: u32,
    /// Nach Culling gezeichnete Instanzen.
    pub visible_instances: u32,
    pub draw_calls: u32,
    /// Gezeichnete Dreiecke (Meshes + Terrain).
    pub triangles: u64,
    pub terrain_chunks: u32,
    /// Gezeichnete aufs Terrain projizierte terrainDecals.
    pub terrain_decals: u32,
    /// Sichtbare Draws im Wasserpass.
    pub water_draws: u32,
    /// Sichtbarer zeitabhängiger Materialshader, etwa Schaum oder Wasserfall.
    pub animated_shader: bool,
    /// Dauer des letzten CPU-Cullings in ms.
    pub cull_ms: f32,
    /// CPU-Zeit des letzten Bildes für Vorbereiten und Aufzeichnen aller Pässe in ms.
    pub frame_ms: f32,
    /// Geladene Materialtexturen und ihr Grafikspeicher.
    pub textures: u32,
    pub texture_bytes: u64,
    /// Terrain-Weights + Farbkarte (Bytes; Layertexturen zählen zu `texture_bytes`).
    pub terrain_texture_bytes: u64,
    pub foliage: crate::foliage_gpu::FoliageStats,
    /// Schatten ferner Kaskaden folgen noch: ein weiteres Bild nötig.
    pub shadows_outdated: bool,
    /// Shadow-Pässe (alle Kaskaden): Caster-Instanzen, Draws, Dreiecke.
    pub shadow_instances: u32,
    pub shadow_draws: u32,
    pub shadow_triangles: u64,
}

/// Wachsender GPU-Puffer (Kapazität verdoppelt sich; Inhalt wird bei Bedarf GPU-seitig kopiert).
pub(crate) struct GrowBuffer {
    pub(crate) buffer: wgpu::Buffer,
    capacity: u64,
    len: u64,
    usage: wgpu::BufferUsages,
    label: &'static str,
}

impl GrowBuffer {
    pub(crate) fn new(device: &wgpu::Device, label: &'static str, usage: wgpu::BufferUsages, capacity: u64) -> Self {
        let usage = usage | wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::COPY_SRC;
        let capacity = capacity.max(256);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(label), size: capacity, usage, mapped_at_creation: false });
        Self { buffer, capacity, len: 0, usage, label }
    }

    /// Stellt Kapazität sicher (ohne Inhalt zu erhalten); `true`, wenn der Puffer neu angelegt wurde.
    fn reserve(&mut self, device: &wgpu::Device, needed: u64) -> bool {
        if needed <= self.capacity {
            return false;
        }
        let new_cap = grow_capacity(self.capacity, needed);
        self.buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(self.label),
            size: new_cap,
            usage: self.usage,
            mapped_at_creation: false,
        });
        self.capacity = new_cap;
        true
    }

    /// Ersetzt den Inhalt; `true`, wenn der Puffer neu angelegt wurde.
    pub(crate) fn write_all(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8]) -> bool {
        let padded = align_to(bytes.len() as u64, wgpu::COPY_BUFFER_ALIGNMENT);
        let grew = self.reserve(device, padded);
        if bytes.len() as u64 == padded {
            if !bytes.is_empty() {
                queue.write_buffer(&self.buffer, 0, bytes);
            }
        } else {
            let mut v = bytes.to_vec();
            v.resize(padded as usize, 0);
            queue.write_buffer(&self.buffer, 0, &v);
        }
        self.len = padded;
        grew
    }
}

impl GrowBuffer {
    /// Hängt Daten an und erhält den bisherigen Inhalt (bei Vergrößerung GPU-seitige Kopie in einen neuen
    /// Puffer). `max` begrenzt die Kapazität (Gerätelimit). Rückgabe: Byte-Offset der angehängten Daten und
    /// ob der Puffer neu angelegt wurde; `None`, wenn das Limit überschritten würde.
    fn append(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, bytes: &[u8], max: u64) -> Option<(u64, bool)> {
        let padded = align_to(bytes.len() as u64, wgpu::COPY_BUFFER_ALIGNMENT);
        let offset = self.len;
        let needed = offset + padded;
        if needed > max {
            return None;
        }
        let mut grew = false;
        if needed > self.capacity {
            let new_cap = grow_capacity(self.capacity, needed).min(max).max(needed);
            let buffer = device.create_buffer(&wgpu::BufferDescriptor { label: Some(self.label), size: new_cap, usage: self.usage, mapped_at_creation: false });
            if offset > 0 {
                let mut enc = device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("GrowBuffer::append") });
                enc.copy_buffer_to_buffer(&self.buffer, 0, &buffer, 0, offset);
                queue.submit([enc.finish()]);
            }
            self.buffer = buffer;
            self.capacity = new_cap;
            grew = true;
        }
        if !bytes.is_empty() {
            if bytes.len() as u64 == padded {
                queue.write_buffer(&self.buffer, offset, bytes);
            } else {
                let mut v = bytes.to_vec();
                v.resize(padded as usize, 0);
                queue.write_buffer(&self.buffer, offset, &v);
            }
        }
        self.len = needed;
        Some((offset, grew))
    }
}

/// Neue Kapazität: mindestens `needed`, sonst Verdopplung, große Puffer um ein Viertel.
pub(crate) fn grow_capacity(current: u64, needed: u64) -> u64 {
    let mut cap = current.max(256);
    while cap < needed {
        cap = if cap < LARGE_BUFFER { cap.saturating_mul(2) } else { align_to(cap.saturating_add(cap / 4), 256) };
    }
    cap
}

const LARGE_BUFFER: u64 = 256 << 20;

/// Reserve in der Geometrie-Arena für später eingefügte Meshes: Ein voller Puffer müsste sonst schon beim ersten
/// eingefügten Körper komplett umkopiert werden.
const GEOMETRY_RESERVE: u64 = 16 << 20;

/// Bindung eines Storage-Puffers, höchstens `max` Byte (Gerätelimit `max_storage_buffer_binding_size`; die
/// Kapazität eines [`GrowBuffer`] kann es durch die Verdopplung überschreiten).
pub(crate) fn storage_binding(buf: &GrowBuffer, max: u64) -> wgpu::BufferBinding<'_> {
    let size = buf.capacity.min(max & !255);
    wgpu::BufferBinding { buffer: &buf.buffer, offset: 0, size: std::num::NonZeroU64::new(size) }
}

/// Anzahl Instanzen, die in ein Storage-Binding von höchstens `max` Byte passen.
fn max_bound_instances(max: u64) -> usize {
    ((max & !255) / std::mem::size_of::<Instance>() as u64) as usize
}

pub(crate) fn align_to(v: u64, align: u64) -> u64 {
    v.div_ceil(align) * align
}

/// Culling-Daten einer Instanz (in Mesh-sortierter Reihenfolge).
#[derive(Clone, Copy, Debug)]
struct CullEntry {
    sphere: Vec4,
    clip_distance: f32,
    lod: Option<LodRange>,
    visible: bool,
    hide_mesh: bool,
    highlight_hidden: bool,
    selected: bool,
    material: u32,
    variant: CullVariant,
    casts: bool,
    shadow_only: bool,
}

/// Instanzen nach Mesh sortiert + Culling. Reine CPU-Logik (testbar ohne GPU).
#[derive(Default)]
pub(crate) struct InstanceSet {
    /// sortierte Position → Slot
    sorted: Vec<u32>,
    /// Slot → sortierte Position
    slot_pos: Vec<u32>,
    /// Slot → Mesh
    slot_mesh: Vec<MeshId>,
    /// One contiguous range per mesh and streamed batch. Earlier GPU indices stay stable.
    mesh_runs: Vec<Vec<std::ops::Range<usize>>>,
    cull: Vec<CullEntry>,
    gpu: Vec<Instance>,
    /// Sortierte Positionen, deren GPU-Daten sich geändert haben.
    dirty: Vec<u32>,
    dirty_all: bool,
    /// Kaskaden, deren Schatten sich durch [`Self::update`] seit dem letzten Bild geändert hat (Bitmaske).
    shadow_change: u32,
}

/// LOD-Code je Instanz für die Debug-Ansicht MeshLod: 0 = keine LOD-Gruppe, sonst Stufe + 1. Die Stufe ist der Rang
/// von `min` unter den verschiedenen LOD-Bereichen mit demselben `center` (alle LODs einer Gruppe teilen ihr Zentrum).
/// Gilt je hinzugefügtem Block; über Blöcke verteilte Gruppen werden getrennt gezählt [Näherung].
fn lod_codes(instances: &[SceneInstance]) -> Vec<u32> {
    let key = |c: Vec3| [(c.x + 0.0).to_bits(), (c.y + 0.0).to_bits(), (c.z + 0.0).to_bits()];
    let mut groups: std::collections::HashMap<[u32; 3], Vec<f32>> = std::collections::HashMap::new();
    for l in instances.iter().filter_map(|i| i.lod) {
        groups.entry(key(l.center)).or_default().push(l.min + 0.0);
    }
    for mins in groups.values_mut() {
        mins.sort_by(f32::total_cmp);
        mins.dedup();
    }
    instances
        .iter()
        .map(|i| {
            i.lod.map_or(0, |l| {
                let rank = groups[&key(l.center)].iter().position(|&m| m == l.min + 0.0).unwrap_or(0);
                (rank as u32 + 1).min(63)
            })
        })
        .collect()
}

/// Sorted, unique dirty indices. Merge small gaps to amortize staging allocations.
/// Charge each write an estimated 4 KiB and bound the number of queue calls.
fn upload_ranges(dirty: &[u32], len: usize, stride: usize) -> Vec<std::ops::Range<usize>> {
    let mut ranges: Vec<std::ops::Range<usize>> = Vec::new();
    let mut cost = 0;
    for &index in dirty {
        let i = index as usize;
        if let Some(last) = ranges.last_mut().filter(|r| (i - r.end) * stride <= 4096) {
            cost += (i + 1 - last.end) * stride;
            last.end = i + 1;
        } else {
            ranges.push(i..i + 1);
            cost += stride + 4096;
        }
        if cost >= len * stride + 4096 || ranges.len() > 1024 {
            return vec![0..len];
        }
    }
    ranges
}

#[test]
fn upload_ranges_follow_cost_and_fragmentation() {
    assert_eq!(upload_ranges(&(100..5100).collect::<Vec<_>>(), 718748, 192), [100..5100]);
    assert_eq!(upload_ranges(&[1, 3, 99], 1000, 192), [1..4, 99..100]);
    assert!(upload_ranges(&[], 0, 192).is_empty());
    assert_eq!(upload_ranges(&(0..50000).step_by(40).collect::<Vec<_>>(), 50000, 192), [0..50000]);
}

/// Bereich und kleinster Casterradius jeder gezeichneten Kaskade (`None` = wird ohnehin neu gezeichnet).
pub(crate) type DrawnCascades = [Option<(LightBox, f32)>; CASCADES];

/// Bitmaske der Kaskaden, deren Schatten sich durch die Änderung einer Instanz ändert. Auswahl und Markierung zählen nicht.
fn changed_cascades(drawn: &DrawnCascades, old: (&CullEntry, &Instance), new: (&CullEntry, &Instance)) -> u32 {
    let casts = |c: &CullEntry| c.casts && c.visible && !c.hide_mesh;
    let key = |(c, g): (&CullEntry, &Instance)| (casts(c), c.clip_distance, c.lod, c.material, g.model, g.overrides);
    if key(old) == key(new) {
        return 0;
    }
    let mut mask = 0;
    for c in [old.0, new.0].into_iter().filter(|c| casts(c)) {
        for (k, cascade) in drawn.iter().enumerate() {
            let hit = cascade.as_ref().is_some_and(|(area, min_radius)| c.sphere.w >= *min_radius && area.intersects_sphere(c.sphere));
            mask |= u32::from(hit) << k;
        }
    }
    mask
}

/// Wendet `f` parallel auf die nach Position sortierten, eindeutigen Einträge (Position, Slot) an. `base` = Position
/// des ersten Elements von `cull`/`gpu`. Rückgabe: alle Bitmasken von `f` vereint.
fn scatter(items: &[(u32, u32)], base: usize, cull: &mut [CullEntry], gpu: &mut [Instance], f: &(impl Fn(u32, &mut CullEntry, &mut Instance) -> u32 + Sync)) -> u32 {
    let mut out = 0;
    if items.len() <= 1024 {
        for &(p, slot) in items {
            out |= f(slot, &mut cull[p as usize - base], &mut gpu[p as usize - base]);
        }
        return out;
    }
    let (left, right) = items.split_at(items.len() / 2);
    let mid = right[0].0 as usize;
    let (cull_left, cull_right) = cull.split_at_mut(mid - base);
    let (gpu_left, gpu_right) = gpu.split_at_mut(mid - base);
    let (a, b) = rayon::join(|| scatter(left, base, cull_left, gpu_left, f), || scatter(right, mid, cull_right, gpu_right, f));
    a | b
}

impl InstanceSet {
    /// Baut die Menge neu. Instanzen mit unbekanntem Mesh (`mesh >= spheres.len()`) werden ignoriert.
    pub fn set(&mut self, instances: &[SceneInstance], mesh_spheres: &[Vec4]) {
        *self = Self::default();
        self.append(instances, mesh_spheres);
        self.dirty_all = true;
    }

    fn append(&mut self, instances: &[SceneInstance], mesh_spheres: &[Vec4]) {
        let base = self.sorted.len();
        let slot_base = self.slot_pos.len();
        let nm = mesh_spheres.len();
        let mut counts = vec![0u32; nm + 1];
        for i in instances {
            if (i.mesh.0 as usize) < nm {
                counts[i.mesh.0 as usize + 1] += 1;
            }
        }
        for m in 0..nm {
            counts[m + 1] += counts[m];
        }
        self.mesh_runs.resize_with(nm, Vec::new);
        for (runs, pair) in self.mesh_runs.iter_mut().zip(counts.windows(2)) {
            if pair[0] != pair[1] {
                runs.push(base + pair[0] as usize..base + pair[1] as usize);
            }
        }
        let total = base + counts[nm] as usize;
        let mut next = counts;
        let lod_codes = lod_codes(instances);
        self.sorted.resize(total, u32::MAX);
        self.slot_pos.resize(slot_base + instances.len(), u32::MAX);
        self.slot_mesh.extend(instances.iter().map(|i| i.mesh));
        self.cull.resize(total,
            CullEntry {
                sphere: Vec4::ZERO,
                clip_distance: 0.0,
                lod: None,
                visible: false,
                hide_mesh: false,
                highlight_hidden: false,
                selected: false,
                material: 0,
                variant: CullVariant::ALL[0],
                casts: false,
                shadow_only: false,
            });
        self.gpu.resize(total, Instance::new(Mat4::IDENTITY, Vec4::ZERO));
        for (slot, inst) in instances.iter().enumerate() {
            let m = inst.mesh.0 as usize;
            if m >= nm {
                continue;
            }
            let slot = slot_base + slot;
            let p = base + next[m] as usize;
            next[m] += 1;
            self.sorted[p] = slot as u32;
            self.slot_pos[slot] = p as u32;
            self.write(p, inst, mesh_spheres[m], lod_codes[slot - slot_base]);
        }

    }

    fn write(&mut self, p: usize, inst: &SceneInstance, local_sphere: Vec4, lod_code: u32) {
        self.cull[p] = Self::entry(inst, local_sphere);
        self.gpu[p] = inst.gpu(lod_code);
    }

    fn entry(inst: &SceneInstance, local_sphere: Vec4) -> CullEntry {
        CullEntry {
            sphere: world_sphere(&inst.model, local_sphere),
            clip_distance: inst.clip_distance,
            lod: inst.lod,
            visible: inst.visible && !inst.invalid_attributes,
            hide_mesh: inst.hide_mesh,
            highlight_hidden: inst.highlight_hidden && !inst.invalid_attributes,
            selected: inst.selected,
            material: inst.material,
            variant: CullVariant::of(inst.double_sided, &inst.model),
            casts: inst.casts_shadows || inst.shadow_only,
            shadow_only: inst.shadow_only,
        }
    }

    /// Aktualisiert die Slots `slots` aus `instances` (Index = Slot). `false` (nichts geändert), wenn ein Neuaufbau
    /// nötig ist (unbekannter Slot oder anderes Mesh).
    pub fn update(&mut self, slots: &[u32], instances: &[SceneInstance], mesh_spheres: &[Vec4], drawn: &DrawnCascades) -> bool {
        let positions: Option<Vec<(u32, u32)>> = slots
            .par_iter()
            .with_min_len(4096)
            .map(|&slot| {
                let p = *self.slot_pos.get(slot as usize)?;
                (p != u32::MAX && self.slot_mesh[slot as usize] == instances.get(slot as usize)?.mesh).then_some((p, slot))
            })
            .collect();
        let Some(mut positions) = positions else { return false };
        positions.par_sort_unstable();
        positions.dedup();
        let shadows = scatter(&positions, 0, &mut self.cull, &mut self.gpu, &|slot, cull: &mut CullEntry, gpu: &mut Instance| {
            let inst = &instances[slot as usize];
            // LOD-Stufe: bei unverändertem LOD-Bereich die beim Aufbau ermittelte behalten
            let lod_code = match (inst.lod, cull.lod) {
                (None, _) => 0,
                (Some(l), Some(old)) if (l.min, l.max) == (old.min, old.max) => (gpu.params[1] >> 2) & 63,
                (Some(l), _) => if l.min <= 0.0 { 1 } else { 2 },
            };
            let old = std::mem::replace(cull, Self::entry(inst, mesh_spheres[inst.mesh.0 as usize]));
            let old_gpu = std::mem::replace(gpu, inst.gpu(lod_code));
            changed_cascades(drawn, (&old, &old_gpu), (cull, gpu))
        });
        self.shadow_change |= shadows;
        if !self.dirty_all {
            self.dirty.extend(positions.iter().map(|p| p.0));
        }
        true
    }

    /// Wie [`Self::update`], wenn sich nur die Hervorhebung der Slots geändert hat. Bei sehr vielen (alles ausgewählt)
    /// ein Durchlauf über alle Instanzen, der sonst nichts anfasst.
    pub fn update_selection(&mut self, slots: &[u32], instances: &[SceneInstance], mesh_spheres: &[Vec4], drawn: &DrawnCascades) -> bool {
        if slots.len() < self.gpu.len() / 4 || instances.len() != self.slot_pos.len() {
            return self.update(slots, instances, mesh_spheres, drawn);
        }
        self.cull.par_iter_mut().zip(&mut self.gpu).zip(&self.sorted).with_min_len(4096).for_each(|((cull, gpu), &slot)| {
            let inst = &instances[slot as usize];
            cull.selected = inst.selected;
            cull.highlight_hidden = inst.highlight_hidden && !inst.invalid_attributes;
            gpu.color[3] = inst.color_alpha();
        });
        if !self.dirty_all {
            self.dirty.extend(0..self.gpu.len() as u32);
        }
        true
    }

    pub fn len(&self) -> usize {
        self.gpu.len()
    }

    /// Texturbedarf der Instanzen `range` (sortierte Positionen) je Material eintragen.
    fn texture_need(&self, view: &DemandView, range: std::ops::Range<usize>, meshes: &[MeshRange], passes: &[MaterialPass], need: &mut [f32]) {
        for p in range {
            let c = &self.cull[p];
            // Auch ausgeblendete Decal-Meshes: ihre Projektion nutzt dasselbe Material.
            if !c.visible || passes.get(c.material as usize) == Some(&MaterialPass::Hidden) {
                continue;
            }
            let Some(m) = meshes.get(self.slot_mesh[self.sorted[p] as usize].0 as usize) else { continue };
            if let Some(n) = need.get_mut(c.material as usize) {
                *n = n.max(view.instance(c.sphere, c.clip_distance, c.lod.as_ref(), m.sphere.w, m.uv_density));
            }
        }
    }

    /// Culling-Daten eines Slots für die Decal-Projektion.
    fn slot_cull(&self, slot: u32, passes: &[MaterialPass]) -> Option<crate::decal_gpu::SlotCull> {
        let p = *self.slot_pos.get(slot as usize)?;
        let c = self.cull.get(p as usize)?;
        let visible = c.visible && passes.get(c.material as usize) != Some(&MaterialPass::Hidden);
        Some(crate::decal_gpu::SlotCull { gpu_index: p, visible, clip_distance: c.clip_distance, lod: c.lod })
    }

    /// Culling: füllt `visible` (sortierte Positionen) und `draws` je Draw-Liste ([`draw_list_index`]:
    /// Material-Pass × [`CullVariant`]). `passes[material]` = Pass des Materials (unbekannte Materialien:
    /// deckend), gefolgt von der Markierung ausgeblendeter Shapes. In `visible` liegen die Instanzen
    /// listenweise hintereinander, `first_instance` zeigt hinein.
    #[allow(clippy::too_many_arguments)]
    pub fn cull(
        &self,
        meshes: &[MeshRange],
        passes: &[MaterialPass],
        frustum: &Frustum,
        cam: Vec3,
        use_view_distance: bool,
        visible: &mut Vec<u32>,
        draws: &mut [Vec<DrawCommand>; SCENE_DRAW_LISTS],
    ) {
        self.cull_with_shadows(meshes, passes, frustum, cam, use_view_distance, visible, draws, None);
    }

    /// Wie [`Self::cull`], im selben Durchlauf (einmal Sichtbarkeit/LOD je Instanz) zusätzlich die Caster der
    /// Shadow-Pässe ([`ShadowCull`]); deren Listen liegen in `visible` hinter den Hauptlisten.
    #[allow(clippy::too_many_arguments)]
    pub fn cull_with_shadows(
        &self,
        meshes: &[MeshRange],
        passes: &[MaterialPass],
        frustum: &Frustum,
        cam: Vec3,
        use_view_distance: bool,
        visible: &mut Vec<u32>,
        draws: &mut [Vec<DrawCommand>; SCENE_DRAW_LISTS],
        shadow: Option<ShadowCull<'_>>,
    ) {
        // Mesh-Bereiche parallel, danach in Mesh-Reihenfolge aneinanderhängen.
        let shadow_boxes = shadow.as_ref().map(|sc| (sc.boxes, sc.min_radius));
        let parts: Vec<CullPart> = self
            .mesh_parts(meshes.len())
            .into_par_iter()
            .map(|m| self.cull_part(&meshes[m.clone()], &self.mesh_runs[m], passes, frustum, cam, use_view_distance, shadow_boxes))
            .collect();

        visible.clear();
        let mut join = |out: &mut Vec<DrawCommand>, lists: &mut dyn Iterator<Item = (&Vec<u32>, &Vec<DrawCommand>)>| {
            out.clear();
            for (list, draws) in lists {
                let offset = visible.len() as u32;
                out.extend(draws.iter().map(|d| DrawCommand { first_instance: d.first_instance + offset, ..*d }));
                visible.extend_from_slice(list);
            }
        };
        for (k, out) in draws.iter_mut().enumerate() {
            join(out, &mut parts.iter().map(|p| (&p.lists[k], &p.draws[k])));
        }
        if let Some(sc) = shadow {
            for (k, kinds) in sc.draws.iter_mut().enumerate() {
                for (t, out) in kinds.iter_mut().enumerate() {
                    join(out, &mut parts.iter().map(|p| (&p.shadow_lists[k][t], &p.shadow_draws[k][t])));
                }
            }
        }
    }

    /// Teilt die Meshes mit Instanzen (höchstens `meshes`) in Bereiche mit ähnlich vielen Instanzen.
    fn mesh_parts(&self, meshes: usize) -> Vec<std::ops::Range<usize>> {
        const PART: usize = 16 * 1024;
        let mut parts = Vec::new();
        let (mut start, mut count) = (0, 0);
        let runs = &self.mesh_runs[..meshes.min(self.mesh_runs.len())];
        for (m, r) in runs.iter().enumerate() {
            count += r.iter().map(|r| r.len()).sum::<usize>();
            if count >= PART || m + 1 == runs.len() {
                parts.push(start..m + 1);
                (start, count) = (m + 1, 0);
            }
        }
        parts
    }

    /// Culling eines Mesh-Bereichs; `first_instance` zählt innerhalb der jeweiligen Liste.
    #[allow(clippy::too_many_arguments)]
    fn cull_part(
        &self,
        meshes: &[MeshRange],
        runs: &[Vec<std::ops::Range<usize>>],
        passes: &[MaterialPass],
        frustum: &Frustum,
        cam: Vec3,
        use_view_distance: bool,
        shadow: Option<(&[LightBox; CASCADES], [f32; CASCADES])>,
    ) -> CullPart {
        let mut part = CullPart::default();
        let CullPart { lists, draws, shadow_lists: slists, shadow_draws: sdraws } = &mut part;
        let rot = shadow.as_ref().map_or(Mat4::IDENTITY, |sc| sc.0[0].rot);
        let mut firsts = [0usize; SCENE_DRAW_LISTS];
        let mut sfirsts = [[0usize; SHADOW_KINDS]; CASCADES];
        // Meshes, die nach dem letzten `set` angehängt wurden, haben noch keine Instanzen.
        for (range, runs) in meshes.iter().zip(runs) {
            if runs.is_empty() { continue; }
            for (f, l) in firsts.iter_mut().zip(lists.iter()) {
                *f = l.len();
            }
            for (f, l) in sfirsts.iter_mut().flatten().zip(slists.iter().flatten()) {
                *f = l.len();
            }
            for p in runs.iter().cloned().flatten() {
                let c = &self.cull[p];
                let mesh_visible = c.visible && !c.hide_mesh;
                if !mesh_visible && !c.highlight_hidden {
                    continue;
                }
                let clip = if use_view_distance { c.clip_distance } else { f32::INFINITY };
                let pass = passes.get(c.material as usize).copied().unwrap_or_default();
                let active = mesh_visible && pass != MaterialPass::Hidden && within_view_distance(c.sphere, clip, c.lod.as_ref(), cam);
                if c.highlight_hidden && (!active || c.shadow_only) && frustum.intersects_sphere(c.sphere.truncate(), c.sphere.w) {
                    lists[HIDDEN_HIGHLIGHT_LIST].push(p as u32);
                }
                if !active {
                    continue;
                }
                if let (Some(sc), true) = (shadow, c.casts) {
                    if let Some(kind) = shadow_kind(pass) {
                        let lc = rot.transform_point3(c.sphere.truncate());
                        let r = c.sphere.w;
                        for ((b, &min_r), list) in sc.0.iter().zip(&sc.1).zip(slists.iter_mut()) {
                            if r >= min_r
                                && lc.x + r >= b.min.x
                                && lc.x - r <= b.max.x
                                && lc.y + r >= b.min.y
                                && lc.y - r <= b.max.y
                                && lc.z + r >= b.min.z
                                && lc.z - r <= b.max.z
                            {
                                list[kind].push(p as u32);
                            }
                        }
                    }
                }
                if c.shadow_only || !frustum.intersects_sphere(c.sphere.truncate(), c.sphere.w) {
                    continue;
                }
                if pass == MaterialPass::Water
                    && !frustum.intersects_transformed_aabb(Mat4::from_cols_array_2d(&self.gpu[p].model), range.bounds)
                {
                    continue;
                }
                lists[draw_list_index(pass, c.variant)].push(p as u32);
                // Impostoren platziert erst vs_billboard; das Drahtgitter nutzt vs_mesh.
                if c.selected && pass != MaterialPass::Impostor {
                    lists[SELECTION_WIRE_LIST].push(p as u32);
                }
            }
            if range.index_count == 0 {
                continue;
            }
            let cmd = |count: usize, first: usize| DrawCommand {
                index_count: range.index_count,
                instance_count: count as u32,
                first_index: range.first_index,
                base_vertex: range.base_vertex,
                first_instance: first as u32,
            };
            for k in 0..SCENE_DRAW_LISTS {
                let count = lists[k].len() - firsts[k];
                if count > 0 {
                    draws[k].push(cmd(count, firsts[k]));
                }
            }
            if shadow.is_some() {
                for k in 0..CASCADES {
                    for t in 0..SHADOW_KINDS {
                        let count = slists[k][t].len() - sfirsts[k][t];
                        if count > 0 {
                            sdraws[k][t].push(cmd(count, sfirsts[k][t]));
                        }
                    }
                }
            }
        }
        part
    }
}

/// Teilergebnis von [`InstanceSet::cull_part`].
#[derive(Default)]
struct CullPart {
    lists: [Vec<u32>; SCENE_DRAW_LISTS],
    draws: [Vec<DrawCommand>; SCENE_DRAW_LISTS],
    shadow_lists: [[Vec<u32>; SHADOW_KINDS]; CASCADES],
    shadow_draws: [[Vec<DrawCommand>; SHADOW_KINDS]; CASCADES],
}

/// Caster-Auswahl der Shadow-Pässe für [`InstanceSet::cull_with_shadows`]: sichtbar, `castsShadows` oder
/// Schatten-Proxy, nicht ausgeblendet, LOD/Sichtweite wie im Bild (Hauptkamera), Material nicht überblendet,
/// Kugel in der Lichtbox der Kaskade und nicht kleiner als `min_radius` (unsichtbar kleine Caster).
pub(crate) struct ShadowCull<'a> {
    pub boxes: &'a [LightBox; CASCADES],
    pub min_radius: [f32; CASCADES],
    pub draws: &'a mut [[Vec<DrawCommand>; SHADOW_KINDS]; CASCADES],
}

struct TerrainGpu {
    data: std::sync::Arc<TerrainData>,
    uniform: wgpu::Buffer,
    _texture: wgpu::Texture,
    texture_view: wgpu::TextureView,
    chunks: GrowBuffer,
    chunk_list: Vec<TerrainChunk>,
    shadow_ranges: [std::ops::Range<u32>; CASCADES],
    bind_group: wgpu::BindGroup,
    visible: bool,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct TerrainUniform {
    model: [[f32; 4]; 4],
    /// width, height, heightScale, unitsPerPixel
    dims: [f32; 4],
    color: [f32; 4],
    /// Layer aktiv, Slots pro Texel, Standard-Layer, Anzahl Layer
    layer_params: [f32; 4],
    /// Weight-Map-Breite/-Höhe, lodBlendStart, lodBlendEnd
    lod_params: [f32; 4],
    /// Farbkarte vorhanden, Detailtexturen an, Detail-Normalen an, –
    detail_params: [f32; 4],
    /// Feldboden aktiv, Ground-Map-Größe, Parallax-Tiefenfaktor (0 = aus), Parallax-Reichweite (m)
    ground_params: [f32; 4],
    /// Wiederholungen der Distanz-Texturen über das Terrain, Displacement-Faktor (0 = aus), Displacement-Sichtweite,
    /// Ausblendstrecke (m)
    ground_params2: [f32; 4],
    /// Position der Hauptkamera (Welt; Displacement-Ausblendung auch im Shadow-Pass), Pflugschar-Anteil
    ground_params3: [f32; 4],
    /// Werte-Einfärbung: Breite, Höhe, aktiv
    overlay_params: [f32; 4],
}

/// Der Szenen-Renderer. Unabhängig von egui: arbeitet nur mit wgpu-Device/Queue/RenderPass.
pub struct SceneRenderer {
    config: RendererConfig,
    pub settings: RenderSettings,
    /// Punkt- und Spotlichter der Szene (pro Bild auf die sichtbaren, nächsten begrenzt).
    pub lights: std::sync::Arc<Vec<crate::lights::LocalLight>>,
    lights_buf: wgpu::Buffer,
    environment: Environment,

    vertices: GrowBuffer,
    indices: GrowBuffer,
    meshes: Vec<MeshRange>,
    mesh_spheres: Vec<Vec4>,

    set: InstanceSet,
    instances: GrowBuffer,
    visible_buf: GrowBuffer,
    visible: Vec<u32>,
    /// Draws je Material-Pass und Cull-Variante, gefolgt von der Auswahl ausgeblendeter Shapes.
    draws: [Vec<DrawCommand>; SCENE_DRAW_LISTS],
    cull_dirty: bool,
    last_cull: Option<(Mat4, Vec3, bool)>,
    stats: RenderStats,

    camera_buf: wgpu::Buffer,
    frame_layout: wgpu::BindGroupLayout,
    frame_bind_group: wgpu::BindGroup,

    /// Mesh-Pipelines je Draw-Liste ([`draw_list_index`]).
    mesh_layout: wgpu::PipelineLayout,
    shaders: ShaderManager,
    material_slots: Vec<usize>,
    mesh_runs: [Vec<PipelineRun>; SCENE_DRAW_LISTS],
    wanted_programs: Vec<Program>,
    material_programs: Vec<Option<Program>>,
    /// Warnung „zu viele Instanzen“ schon ausgegeben.
    instance_limit_warned: bool,
    base_mesh: Pending<BaseMesh>,
    /// `POLYGON_MODE_LINE` vorhanden: Drahtgitter-Pipelines gibt es.
    wire_ok: bool,
    water_input_layout: wgpu::BindGroupLayout,

    material_layout: wgpu::BindGroupLayout,
    material_buf: GrowBuffer,
    material_bind_group: wgpu::BindGroup,
    material_bind_dirty: bool,
    sampler: wgpu::Sampler,
    materials: Vec<GpuMaterial>,
    passes: Vec<MaterialPass>,
    pool: TexturePool,
    grid_pipeline: wgpu::RenderPipeline,
    sky_pipeline: wgpu::RenderPipeline,
    rain_pipeline: wgpu::RenderPipeline,
    /// Umgebungsbild der Uhrzeit, erst mit der ersten Vorschau angelegt.
    day_sky: Option<crate::day::DaySky>,
    /// [`Self::day_sky`] ist gebunden (sonst das Standardbild).
    day_probes: bool,
    /// Letzte Kamera war perspektivisch.
    perspective: bool,
    line_pipeline: wgpu::RenderPipeline,
    axis_lines: wgpu::Buffer,
    axis_vertex_count: u32,
    /// Zusätzliche Linien (Splines) als LineList: Puffer und Vertexzahl.
    scene_lines: Option<(wgpu::Buffer, u32)>,
    /// Kollisionen (Ansicht → Anzeigen → Physik): Puffer, Vertexzahl.
    overlay_lines: Option<(wgpu::Buffer, u32)>,
    /// mit, ohne Tiefentest
    overlay_line_pipelines: [wgpu::RenderPipeline; 2],
    /// `overlay_lines` durch alles hindurch zeigen.
    pub overlay_lines_on_top: bool,

    terrain_layout: wgpu::BindGroupLayout,
    base_terrain: Pending<BaseTerrain>,
    patch_vertices: wgpu::Buffer,
    patch_indices: wgpu::Buffer,
    patch_index_count: u32,
    terrain: Option<TerrainGpu>,
    terrain_tex: TerrainTextures,
    /// lodBlendStart/-End (m): Übergang Detailtexturen → Farbkarte.
    terrain_lod_blend: (f32, f32),
    /// Pipelines der gerade aktiven Debug-Ansicht, falls sie eigene braucht.
    debug_passes: Option<DebugPasses>,
    /// Feldboden-Displacement: Sichtweite und Ausblendstrecke (m, GIANTS `DisplacementLayer`).
    ground_displacement: (f32, f32),
    /// Radius der Feinunterteilung bei der letzten Chunk-Auswahl.
    last_fine: f32,
    /// Position der Hauptkamera (Displacement-Ausblendung).
    eye: Vec3,
    /// Aufs Terrain projizierte terrainDecals.
    decals: crate::decal_gpu::DecalGpu,
    foliage: crate::foliage_gpu::FoliageGpu,
    /// Je Material: (für Foliage darstellbar, Foliage-Billboard).
    material_foliage: Vec<(bool, bool)>,
    shadow: ShadowGpu,
    /// Sonne + Schatteneinstellungen des letzten Shadow-Cullings.
    last_shadow: Option<(Vec3, ShadowSettings)>,
    /// Einstellungen des letzten Frames (Änderung → Shadow Map neu zeichnen; ohne Pixel-Lupe).
    last_settings: Option<RenderSettings>,
    /// Blit-Parameter (Debug-Ansicht, Pixel-Lupe) aus den RenderSettings; [`Self::render`] kopiert sie in das
    /// Ziel ([`RenderTarget::blit_params`]), damit der Aufrufer des Blitters nichts übergeben muss.
    blit_params: wgpu::Buffer,
    /// Höhe des Viewports in Pixeln (Texturbedarf).
    pub viewport_height: u32,
    demand: DemandScan,
    demand_wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>,
    /// Schattenfänger, nur während [`Self::render_icon`].
    icon_ground: Option<icon::Catcher>,
    /// Texturbedarf des zuletzt gezeichneten Icons je Material (gilt zusätzlich zu dem des Viewports).
    icon_need: Vec<f32>,
    icon_need_changed: bool,
    /// Letzter Bedarf des Viewports, damit der des Icons sofort gilt und nicht erst nach dem nächsten Durchlauf.
    viewport_need: Option<Vec<f32>>,
    /// Projektion für die Schattenkaskaden, wenn die der Kamera nur einen Ausschnitt zeigt.
    cascade_proj: Option<Mat4>,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct LineVertex {
    position: [f32; 3],
    color: [f32; 4],
}

fn storage_entry(binding: u32, visibility: wgpu::ShaderStages, min: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(min),
        },
        count: None,
    }
}

fn fragment_texture_entry(binding: u32, sample_type: wgpu::TextureSampleType) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
        count: None,
    }
}

fn uniform_entry(binding: u32, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: wgpu::BufferSize::new(size),
        },
        count: None,
    }
}

fn mesh_pipeline(
    device: &wgpu::Device, config: RendererConfig, layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule, polygon_mode: wgpu::PolygonMode, pass: MaterialPass, variant: CullVariant,
    cache: Option<&wgpu::PipelineCache>,
) -> wgpu::RenderPipeline {
    let multisample = wgpu::MultisampleState { count: config.sample_count, mask: !0, alpha_to_coverage_enabled: false };
    let depth = |write: bool| {
        Some(wgpu::DepthStencilState {
            format: config.depth_format,
            depth_write_enabled: Some(write),
            // Reverse-Z.
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        })
    };
    let opaque_target = [Some(wgpu::ColorTargetState { format: config.color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })];
    let alpha_target = [Some(wgpu::ColorTargetState {
        format: config.color_format,
        // Wie die Engine: Farbe mit Alpha vormultipliziert.
        blend: Some(wgpu::BlendState::PREMULTIPLIED_ALPHA_BLENDING),
        write_mask: wgpu::ColorWrites::ALL,
    })];

    let mesh_vertices = [wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as u64,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Vertex::ATTRIBUTES,
    }];
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("mesh pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some(match pass {
                MaterialPass::Water => "vs_ocean",
                MaterialPass::Impostor => "vs_billboard",
                _ => "vs_mesh",
            }),
            buffers: &mesh_vertices,
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            // GE: einseitig (Backface-Culling), außer `doubleSided="true"`; gespiegelte Instanzen mit CW.
            front_face: variant.front_face(),
            cull_mode: if polygon_mode == wgpu::PolygonMode::Fill { variant.cull_mode() } else { None },
            polygon_mode,
            ..Default::default()
        },
        depth_stencil: depth(!matches!(pass, MaterialPass::Blend | MaterialPass::Water)),
        multisample,
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some(match pass {
                MaterialPass::Opaque => "fs_mesh",
                MaterialPass::Cutout => "fs_mesh_cutout",
                MaterialPass::Blend => "fs_mesh_blend",
                MaterialPass::Impostor => "fs_billboard",
                MaterialPass::Water => "fs_ocean",
                MaterialPass::Hidden => unreachable!("unsichtbare Materialien haben keine Pipeline"),
            }),
            targets: if pass == MaterialPass::Blend { &alpha_target } else { &opaque_target },
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache,
    })
}

/// Eingaben für [`build_mesh_shaders`] – alles klonbar, damit der Neubau in einem Hintergrund-Thread laufen kann.
#[derive(Clone)]
struct MeshShaderInputs {
    device: wgpu::Device,
    config: RendererConfig,
    bindless: bool,
    wire: bool,
    mesh_layout: wgpu::PipelineLayout,
    frame_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    terrain_layout: wgpu::BindGroupLayout,
    scene_layout: wgpu::BindGroupLayout,
    shadow_layout: wgpu::BindGroupLayout,
}

mod debug_passes;
mod icon;
mod pipelines;
mod local_shadows;
pub(crate) use local_shadows::LocalCasters;
pub(crate) use pipelines::{cached, PipelineRun, ShaderManager, split_draws};
use pipelines::Program;
pub use icon::IconTarget;
use debug_passes::{DebugPasses, PassKind};

pub(crate) struct MeshShaders {
    terrain: bool,
    /// Blend-Pipelines lesen die Szene dahinter (Brechung), Gruppe 2 wie beim Wasser.
    scene: bool,
    pipelines: Vec<wgpu::RenderPipeline>,
    wire: Option<wgpu::RenderPipeline>,
    hidden_highlight: wgpu::RenderPipeline,
    selection_wire: Option<wgpu::RenderPipeline>,
    pub(crate) shadow: Vec<wgpu::RenderPipeline>,
}

fn build_mesh_shaders(
    inp: &MeshShaderInputs, source: &str, terrain: bool, scene: bool, cache: Option<&wgpu::PipelineCache>,
) -> MeshShaders {
    let t = Instant::now();
    let device = &inp.device;
    let terrain_layout = terrain.then(|| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Placeables mit Terrain"),
        bind_group_layouts: &[Some(&inp.frame_layout), Some(&inp.material_layout), Some(&inp.terrain_layout)],
        immediate_size: 0,
    }));
    let layout = terrain_layout.as_ref().unwrap_or(&inp.mesh_layout);
    let scene_layout = scene.then(|| device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("Material mit Brechung"),
        bind_group_layouts: &[Some(&inp.frame_layout), Some(&inp.material_layout), Some(&inp.scene_layout)],
        immediate_size: 0,
    }));
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("mesh + GSL"), source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(source)),
    });
    let shadow = ShadowGpu::mesh_pipelines(device, &inp.shadow_layout, &inp.material_layout, &shader, cache);
    let mut pipelines = Vec::new();
    for pass in [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend] {
        for variant in CullVariant::ALL {
            debug_assert_eq!(pipelines.len(), draw_list_index(pass, variant));
            let layout = scene_layout.as_ref().filter(|_| pass == MaterialPass::Blend).unwrap_or(layout);
            pipelines.push(mesh_pipeline(device, inp.config, layout, &shader, wgpu::PolygonMode::Fill, pass, variant, cache));
        }
    }
    let (hidden_highlight, selection_wire) = selection_pipelines(device, inp.config, &inp.mesh_layout, &shader, cache);
    let wire = inp.wire.then(|| mesh_pipeline(device, inp.config, layout, &shader, wgpu::PolygonMode::Line, MaterialPass::Opaque, CullVariant::ALL[2], cache));
    tracing::debug!("{}", t!("GSL pipelines created ({:.2} s)", t.elapsed().as_secs_f32()));
    MeshShaders { terrain, scene, pipelines, wire, hidden_highlight, selection_wire, shadow }
}

/// Wert, den ein eigener Thread baut. Der erste Zugriff wartet darauf.
///
/// So erscheint das Fenster, bevor alle Grundshader fertig sind: Beim allerersten Start übersetzt sie auch der
/// Grafiktreiber, das dauert Sekunden. Eine leere Szene braucht davon nur Himmel, Raster und Linien.
pub(crate) struct Pending<T> {
    value: std::sync::OnceLock<T>,
    thread: std::sync::Mutex<Option<std::thread::JoinHandle<T>>>,
}

impl<T: Send + 'static> Pending<T> {
    pub(crate) fn spawn(build: impl FnOnce() -> T + Send + 'static) -> Self {
        // Naga und DXC brauchen bei großen Shadern viel Stack.
        let thread = std::thread::Builder::new().name("base-shader".into()).stack_size(crate::gslc::STACK).spawn(build).expect("Shader-Thread");
        Self { value: Default::default(), thread: std::sync::Mutex::new(Some(thread)) }
    }
}

impl<T> std::ops::Deref for Pending<T> {
    type Target = T;
    fn deref(&self) -> &T {
        self.value.get_or_init(|| {
            let thread = self.thread.lock().unwrap_or_else(|e| e.into_inner()).take().expect("Shader-Thread schon abgeholt");
            thread.join().unwrap_or_else(|e| std::panic::resume_unwind(e))
        })
    }
}

/// Pipelines des Mesh-Shaders ohne GSL.
struct BaseMesh {
    /// Index = [`draw_list_index`].
    pipelines: Vec<wgpu::RenderPipeline>,
    wire: Option<wgpu::RenderPipeline>,
    hidden_highlight: wgpu::RenderPipeline,
    /// Kanten ausgewählter Meshes ([`SelectionStyle::Wireframe`]).
    selection_wire: Option<wgpu::RenderPipeline>,
}

struct BaseTerrain {
    fill: wgpu::RenderPipeline,
    shadow: wgpu::RenderPipeline,
    wire: Option<wgpu::RenderPipeline>,
    /// Drahtgitter über dem schattierten Terrain ([`RenderSettings::terrain_wireframe`]).
    wire_overlay: Option<wgpu::RenderPipeline>,
}

fn terrain_pipeline(device: &wgpu::Device, config: RendererConfig, layout: &wgpu::PipelineLayout, terrain_shader: &wgpu::ShaderModule, polygon_mode: wgpu::PolygonMode, overlay: bool) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if overlay { "terrain wire overlay pipeline" } else { "terrain pipeline" }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: terrain_shader,
            entry_point: Some("vs_terrain"),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            }],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState { cull_mode: None, polygon_mode, ..Default::default() },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: config.depth_format,
            // Kanten über der eigenen Fläche: kein Tiefenschreiben, Bias zur Kamera (Reverse-Z: positiv = näher)
            depth_write_enabled: Some(!overlay),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: wgpu::StencilState::default(),
            bias: if overlay { wgpu::DepthBiasState { constant: 64, slope_scale: 1.0, clamp: 0.0 } } else { Default::default() },
        }),
        multisample: wgpu::MultisampleState { count: config.sample_count, mask: !0, alpha_to_coverage_enabled: false },
        fragment: Some(wgpu::FragmentState {
            module: terrain_shader,
            entry_point: Some(if overlay { "fs_terrain_wire" } else { "fs_terrain" }),
            targets: &[Some(wgpu::ColorTargetState { format: config.color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

fn terrain_shadow_pipeline(device: &wgpu::Device, layout: &wgpu::PipelineLayout, terrain_shader: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("terrain shadow"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: terrain_shader,
            entry_point: Some("vs_terrain_shadow"),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: 12,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &wgpu::vertex_attr_array![0 => Float32x3],
            }],
            compilation_options: Default::default(),
        },
        // Nur sonnenabgewandte Hänge werfen Schatten. So verdunkelt ein
        // beleuchteter Boden sich nicht selbst, auch bei abweichendem Detailgrad.
        primitive: wgpu::PrimitiveState { cull_mode: Some(wgpu::Face::Front), ..Default::default() },
        depth_stencil: Some(crate::shadow_gpu::depth_state()),
        multisample: Default::default(),
        fragment: None,
        multiview_mask: None,
        cache: None,
    })
}

fn selection_pipelines(device:&wgpu::Device, config:RendererConfig, layout:&wgpu::PipelineLayout, mesh_shader:&wgpu::ShaderModule, cache: Option<&wgpu::PipelineCache>)
    -> (wgpu::RenderPipeline, Option<wgpu::RenderPipeline>) {
    let wire_ok = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
    let make = |wire: bool| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if wire { "selection wireframe" } else { "hidden selection highlight" }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: mesh_shader,
            entry_point: Some(if wire { "vs_selection_wire" } else { "vs_mesh" }),
            buffers: &[wgpu::VertexBufferLayout {
                array_stride: std::mem::size_of::<Vertex>() as u64,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &Vertex::ATTRIBUTES,
            }],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState {
            polygon_mode: if wire { wgpu::PolygonMode::Line } else { wgpu::PolygonMode::Fill },
            cull_mode: None, ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: config.depth_format, depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
            stencil: Default::default(), bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState { count: config.sample_count, ..Default::default() },
        fragment: Some(wgpu::FragmentState {
            module: mesh_shader,
            entry_point: Some(if wire { "fs_selection_wire" } else { "fs_hidden_highlight" }),
            targets: &[Some(wgpu::ColorTargetState {
                format: config.color_format, blend: (!wire).then_some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        multiview_mask: None, cache,
    });
    (make(false), wire_ok.then(|| make(true)))
}

impl SceneRenderer {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, config: RendererConfig) -> Self {
        let caps = TextureCaps::from_device(device);
        tracing::info!(
            "{}", t!("Material textures: {} (BC {}, {} slots)",
            if caps.bindless { t!("Binding array") } else { t!("not available – colors only") },
            if caps.bc { t!("direct") } else { t!("decompressed by CPU") },
            caps.slots
        ));

        let camera_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("camera uniform"),
            size: std::mem::size_of::<CameraUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let base_entries = [
            uniform_entry(0, std::mem::size_of::<CameraUniform>() as u64),
            // Auch im Pixel-Shader: GSL-Programme lesen dort Instanzwerte (`instance.modelMatrix`, Parameter je Shape).
            storage_entry(1, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<Instance>() as u64),
            storage_entry(2, wgpu::ShaderStages::VERTEX, 4),
        ];
        // Hauptpässe: + Schattendaten (Uniform, Shadow-Map-Array, Vergleichs-Sampler); Shadow-Pässe nur 0–2
        let mut frame_entries = base_entries.to_vec();
        frame_entries.push(uniform_entry(3, std::mem::size_of::<ShadowUniform>() as u64));
        // Binding 6: Punkt-/Spotlichter (nach 4/5, siehe unten)
        frame_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 4,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
            count: None,
        });
        frame_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 5,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
            count: None,
        });
        frame_entries.push(uniform_entry(6, std::mem::size_of::<crate::lights::LocalLightsUniform>() as u64));
        frame_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 9,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Depth, view_dimension: wgpu::TextureViewDimension::D2Array, multisampled: false },
            count: None,
        });
        frame_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 7,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: true }, view_dimension: wgpu::TextureViewDimension::Cube, multisampled: false },
            count: None,
        });
        frame_entries.push(wgpu::BindGroupLayoutEntry {
            binding: 8,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        });
        let environment = Environment::gradient(device, queue);
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("frame layout"), entries: &frame_entries });
        let lights_buf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("local lights uniform"),
            size: std::mem::size_of::<crate::lights::LocalLightsUniform>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let shadow_frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some("shadow frame layout"), entries: &base_entries });
        let terrain_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("terrain layout"),
            entries: &[
                uniform_entry(0, std::mem::size_of::<TerrainUniform>() as u64),
                // Heightmap auch im Fragment-Shader (Selbstschatten des Displacements)
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage_entry(2, wgpu::ShaderStages::VERTEX, std::mem::size_of::<TerrainChunk>() as u64),
                // Weights und Layer-Tabelle auch im Vertex-Shader (Displacement der Grund-Layer)
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 4,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: false },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                storage_entry(5, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<crate::terrain_textures::GpuTerrainLayer>() as u64),
                fragment_texture_entry(6, wgpu::TextureSampleType::Float { filterable: true }),
                wgpu::BindGroupLayoutEntry {
                    binding: 7,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 8,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 9,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Uint, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
                    count: None,
                },
                storage_entry(10, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<crate::terrain_textures::GpuTerrainLayer>() as u64),
                storage_entry(11, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<crate::terrain_textures::GpuGroundMeta>() as u64),
                wgpu::BindGroupLayoutEntry {
                    binding: 12,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2Array,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 13,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                fragment_texture_entry(14, wgpu::TextureSampleType::Uint),
                fragment_texture_entry(15, wgpu::TextureSampleType::Float { filterable: true }),
            ],
        });

        let vertices = GrowBuffer::new(device, "geometry vertices", wgpu::BufferUsages::VERTEX, 1 << 16);
        let indices = GrowBuffer::new(device, "geometry indices", wgpu::BufferUsages::INDEX, 1 << 16);
        let instances = GrowBuffer::new(device, "instances", wgpu::BufferUsages::STORAGE, std::mem::size_of::<Instance>() as u64 * 1024);
        let visible_buf = GrowBuffer::new(device, "visible instances", wgpu::BufferUsages::STORAGE, 4 * 4096);

        let mut material_entries = vec![
            // Vertex-Stufe: Impostor-Parameter (Billboard-Familie)
            storage_entry(0, wgpu::ShaderStages::VERTEX_FRAGMENT, std::mem::size_of::<GpuMaterial>() as u64),
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ];
        if caps.bindless {
            material_entries.push(wgpu::BindGroupLayoutEntry {
                binding: 2,
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: std::num::NonZeroU32::new(caps.slots),
            });
        }
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material layout"),
            entries: &material_entries,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("material sampler"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            address_mode_w: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            anisotropy_clamp: 8,
            ..Default::default()
        });
        let pool = TexturePool::new(device, queue, caps);
        let mut shadow = ShadowGpu::new(device, shadow_frame_layout, std::mem::size_of::<CameraUniform>() as u64);
        let max_binding = device.limits().max_storage_buffer_binding_size;
        shadow.rebind(device, storage_binding(&instances, max_binding), &visible_buf.buffer);
        queue.write_buffer(&shadow.uniform, 0, bytemuck::bytes_of(&ShadowUniform::disabled()));
        let frame_bind_group = Self::make_frame_bind_group(device, &frame_layout, &camera_buf, storage_binding(&instances, max_binding), &visible_buf.buffer, &shadow, &lights_buf, &environment);
        let materials = vec![MaterialDesc::default().gpu()];
        let mut material_buf = GrowBuffer::new(device, "materials", wgpu::BufferUsages::STORAGE, 64 * 1024);
        material_buf.write_all(device, queue, bytemuck::cast_slice(&materials));
        let material_bind_group = Self::make_material_bind_group(device, &material_layout, &material_buf.buffer, &sampler, &pool);

        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("scene pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let mesh_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("mesh pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let water_input_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water input layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Depth,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: config.sample_count > 1,
                    },
                    count: None,
                },
            ],
        });
        let water_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water pipeline layout"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout), Some(&water_input_layout)],
            immediate_size: 0,
        });
        // Terrain: Gruppe 2 = Material-Bind-Group (Binding-Array mit den Layertexturen), falls vorhanden.
        let terrain_groups: Vec<Option<&wgpu::BindGroupLayout>> =
            if caps.bindless { vec![Some(&frame_layout), Some(&terrain_layout), Some(&material_layout)] } else { vec![Some(&frame_layout), Some(&terrain_layout)] };
        let terrain_pl = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain pipeline layout"),
            bind_group_layouts: &terrain_groups,
            immediate_size: 0,
        });

        let multisample = wgpu::MultisampleState { count: config.sample_count, mask: !0, alpha_to_coverage_enabled: false };
        let depth = |write: bool| {
            Some(wgpu::DepthStencilState {
                format: config.depth_format,
                depth_write_enabled: Some(write),
                // Reverse-Z.
                depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            })
        };
        let opaque_target = [Some(wgpu::ColorTargetState { format: config.color_format, blend: None, write_mask: wgpu::ColorWrites::ALL })];
        let alpha_target = [Some(wgpu::ColorTargetState {
            format: config.color_format,
            blend: Some(wgpu::BlendState::ALPHA_BLENDING),
            write_mask: wgpu::ColorWrites::ALL,
        })];

        let wire_ok = device.features().contains(wgpu::Features::POLYGON_MODE_LINE);
        let mk_sky = |shader: &wgpu::ShaderModule| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("sky pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_sky"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: config.depth_format,
                depth_write_enabled: Some(false),
                // Reverse-Z: Nur den noch leeren Hintergrund schattieren.
                depth_compare: Some(wgpu::CompareFunction::Equal),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_sky"),
                targets: &opaque_target,
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let mk_rain = |shader: &wgpu::ShaderModule| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rain pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_rain"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: depth(false),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_rain"),
                targets: &alpha_target,
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let mk_grid = |shader: &wgpu::ShaderModule| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grid pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState { module: shader, entry_point: Some("vs_grid"), buffers: &[], compilation_options: Default::default() },
            primitive: wgpu::PrimitiveState { cull_mode: None, ..Default::default() },
            depth_stencil: depth(false),
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_grid"),
                targets: &alpha_target,
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });

        let mk_line = |shader: &wgpu::ShaderModule, vs: &str, depth_stencil: Option<wgpu::DepthStencilState>| device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("line pipeline"),
            layout: Some(&layout),
            vertex: wgpu::VertexState {
                module: shader,
                entry_point: Some(vs),
                buffers: &[wgpu::VertexBufferLayout {
                    array_stride: std::mem::size_of::<LineVertex>() as u64,
                    step_mode: wgpu::VertexStepMode::Vertex,
                    attributes: &wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x4],
                }],
                compilation_options: Default::default(),
            },
            primitive: wgpu::PrimitiveState { topology: wgpu::PrimitiveTopology::LineList, ..Default::default() },
            depth_stencil,
            multisample,
            fragment: Some(wgpu::FragmentState {
                module: shader,
                entry_point: Some("fs_line"),
                targets: &alpha_target,
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        // Kollisionen: über dem Mesh, wahlweise ohne Tiefentest; schreiben selbst keine Tiefe
        let mk_overlay_lines = |shader: &wgpu::ShaderModule| [wgpu::CompareFunction::GreaterEqual, wgpu::CompareFunction::Always].map(|compare| {
            mk_line(shader, "vs_line_near", depth(false).map(|d| wgpu::DepthStencilState { depth_compare: Some(compare), ..d }))
        });

        let shadow_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("terrain shadow layout"),
            bind_group_layouts: &[Some(&shadow.layout), Some(&terrain_layout)],
            immediate_size: 0,
        });
        // Grundshader je Modul übersetzen, jede Gruppe auf einem eigenen Thread. Nacheinander kostete das beim Start 5 s.
        let module = |device: &wgpu::Device, label: &str, source: &str| device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some(label),
            source: wgpu::ShaderSource::Wgsl(Cow::Borrowed(source)),
        });
        let mesh_source: Arc<str> = crate::shaders::mesh(caps.bindless).into();
        let mesh_module = Arc::new(Pending::spawn({
            let (device, source) = (device.clone(), mesh_source.clone());
            move || module(&device, "mesh.wgsl", &source)
        }));
        let base_mesh = {
            let variants = |label: &'static str, pass: MaterialPass, layout: &wgpu::PipelineLayout| {
                let (device, source, m, layout) = (device.clone(), mesh_source.clone(), mesh_module.clone(), layout.clone());
                Pending::spawn(move || cached(&device, label, &source, &config, || {
                    CullVariant::ALL.map(|v| mesh_pipeline(&device, config, &layout, &m, wgpu::PolygonMode::Fill, pass, v, None))
                }))
            };
            let opaque = variants("mesh opaque", MaterialPass::Opaque, &mesh_layout);
            let others = [("mesh cutout", MaterialPass::Cutout), ("mesh blend", MaterialPass::Blend), ("mesh impostor", MaterialPass::Impostor)].map(|(l, p)| variants(l, p, &mesh_layout));
            let water = Pending::spawn({
                let (device, layout) = (device.clone(), water_layout);
                let source = crate::shaders::ocean(caps.bindless, config.sample_count > 1);
                move || {
                    let m = module(&device, "ocean.wgsl", &source);
                    cached(&device, "water", &source, &config, || CullVariant::ALL.map(|v| mesh_pipeline(&device, config, &layout, &m, wgpu::PolygonMode::Fill, MaterialPass::Water, v, None)))
                }
            });
            let (device, source, m, layout) = (device.clone(), mesh_source.clone(), mesh_module.clone(), mesh_layout.clone());
            Pending::spawn(move || {
                let (hidden_highlight, selection_wire) = cached(&device, "mesh selection", &source, &config, || selection_pipelines(&device, config, &layout, &m, None));
                let pipelines: Vec<_> = [&opaque].into_iter().chain(&others).chain([&water]).flat_map(|p| p.iter().cloned()).collect();
                debug_assert_eq!(pipelines.len(), DRAW_LISTS);
                // Drahtgitter: alle Kanten, ohne Culling. Nach „Opaque“, dann kommen die Stufen aus dem Speicher.
                let wire = cached(&device, "mesh wire", &source, &config, || {
                    wire_ok.then(|| mesh_pipeline(&device, config, &layout, &m, wgpu::PolygonMode::Line, MaterialPass::Opaque, CullVariant::ALL[2], None))
                });
                BaseMesh { pipelines, wire, hidden_highlight, selection_wire }
            })
        };
        shadow.pipelines = Some(Pending::spawn({
            let (device, layout, material_layout) = (device.clone(), shadow.layout.clone(), material_layout.clone());
            move || cached(&device, "mesh shadow", &mesh_source, &config, || ShadowGpu::mesh_pipelines(&device, &layout, &material_layout, &mesh_module, None))
        }));
        let base_terrain = Pending::spawn({
            let device = device.clone();
            let source = crate::shaders::terrain(caps.bindless);
            move || {
                let m = &module(&device, "terrain.wgsl", &source);
                let (device, source) = (&device, &source);
                std::thread::scope(|s| {
                    let overlay = std::thread::Builder::new().stack_size(crate::gslc::STACK).spawn_scoped(s, || cached(device, "terrain overlay", source, &config, || {
                        (wire_ok.then(|| terrain_pipeline(device, config, &terrain_pl, m, wgpu::PolygonMode::Line, true)), terrain_shadow_pipeline(device, &shadow_layout, m))
                    })).expect("Shader-Thread");
                    let (fill, wire) = cached(device, "terrain", source, &config, || {
                        let make = |mode| terrain_pipeline(device, config, &terrain_pl, m, mode, false);
                        (make(wgpu::PolygonMode::Fill), wire_ok.then(|| make(wgpu::PolygonMode::Line)))
                    });
                    let (wire_overlay, shadow) = overlay.join().unwrap_or_else(|e| std::panic::resume_unwind(e));
                    BaseTerrain { fill, shadow, wire, wire_overlay }
                })
            }
        });
        let decals = crate::decal_gpu::DecalGpu::new(device, &frame_layout, &material_layout, &config, caps.bindless, std::mem::size_of::<TerrainUniform>() as u64);
        let foliage = crate::foliage_gpu::FoliageGpu::new(device, &frame_layout, &material_layout, &shadow.layout, &config, caps.bindless);
        // Diese braucht jedes Bild.
        let scene_source = crate::shaders::scene();
        let m = module(device, "scene.wgsl", &scene_source);
        let (sky_pipeline, rain_pipeline, grid_pipeline, line_pipeline, overlay_line_pipelines) =
            cached(device, "scene", &scene_source, &config, || (mk_sky(&m), mk_rain(&m), mk_grid(&m), mk_line(&m, "vs_line", depth(true)), mk_overlay_lines(&m)));
        let blit_params = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("blit params (source)"),
            size: std::mem::size_of::<crate::target::BlitUniform>() as u64,
            usage: wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let axis = |p: [f32; 3], c: [f32; 4]| [LineVertex { position: [0.0; 3], color: c }, LineVertex { position: p, color: c }];
        let axis_data: Vec<LineVertex> = [
            axis([5.0, 0.0, 0.0], [1.0, 0.15, 0.15, 1.0]),
            axis([0.0, 5.0, 0.0], [0.2, 1.0, 0.2, 1.0]),
            axis([0.0, 0.0, 5.0], [0.25, 0.4, 1.0, 1.0]),
        ]
        .concat();
        let axis_lines = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("axis lines"),
            contents: bytemuck::cast_slice(&axis_data),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let (pv, pi) = patch_mesh();
        let patch_vertices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain patch vertices"),
            contents: bytemuck::cast_slice(&pv),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let patch_indices = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain patch indices"),
            contents: bytemuck::cast_slice(&pi),
            usage: wgpu::BufferUsages::INDEX,
        });

        Self {
            config,
            settings: RenderSettings::default(),
            vertices,
            indices,
            meshes: Vec::new(),
            mesh_spheres: Vec::new(),
            set: InstanceSet::default(),
            instances,
            visible_buf,
            visible: Vec::new(),
            draws: Default::default(),
            cull_dirty: true,
            last_cull: None,
            stats: RenderStats::default(),
            camera_buf,
            lights: Default::default(),
            lights_buf,
            environment,
            frame_layout,
            frame_bind_group,
            mesh_layout,
            shaders: ShaderManager::default(),
            material_slots: vec![0],
            mesh_runs: Default::default(),
            wanted_programs: Vec::new(),
            material_programs: Vec::new(),
            instance_limit_warned: false,
            base_mesh,
            wire_ok,
            water_input_layout,
            material_layout,
            material_buf,
            material_bind_group,
            material_bind_dirty: false,
            sampler,
            materials,
            passes: vec![MaterialPass::Opaque],
            pool,
            grid_pipeline,
            sky_pipeline,
            rain_pipeline,
            day_sky: None,
            day_probes: false,
            perspective: true,
            line_pipeline,
            axis_lines,
            axis_vertex_count: axis_data.len() as u32,
            scene_lines: None,
            overlay_lines: None,
            overlay_line_pipelines,
            overlay_lines_on_top: false,
            terrain_layout,
            base_terrain,
            patch_vertices,
            patch_indices,
            patch_index_count: pi.len() as u32,
            terrain: None,
            terrain_tex: TerrainTextures::new(device, queue),
            terrain_lod_blend: (200.0, 300.0),
            debug_passes: None,
            ground_displacement: (25.0, 5.0),
            last_fine: 0.0,
            eye: Vec3::ZERO,
            decals,
            foliage,
            material_foliage: vec![(true, false)],
            shadow,
            last_shadow: None,
            last_settings: None,
            blit_params,
            viewport_height: 1,
            demand: Default::default(),
            demand_wake: None,
            icon_ground: None,
            icon_need: Vec::new(),
            viewport_need: None,
            icon_need_changed: false,
            cascade_proj: None,
        }
    }

    fn make_frame_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        camera: &wgpu::Buffer,
        instances: wgpu::BufferBinding<'_>,
        visible: &wgpu::Buffer,
        shadow: &ShadowGpu,
        lights: &wgpu::Buffer,
        environment: &Environment,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: camera.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Buffer(instances) },
                wgpu::BindGroupEntry { binding: 2, resource: visible.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: shadow.uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&shadow.array_view) },
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::Sampler(&shadow.cmp_sampler) },
                wgpu::BindGroupEntry { binding: 6, resource: lights.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::TextureView(&environment.view) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Sampler(&environment.sampler) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&shadow.local_view) },
            ],
        })
    }

    fn make_material_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        materials: &wgpu::Buffer,
        sampler: &wgpu::Sampler,
        pool: &TexturePool,
    ) -> wgpu::BindGroup {
        let views = pool.views();
        let mut entries = vec![
            wgpu::BindGroupEntry { binding: 0, resource: materials.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
        ];
        if pool.caps().bindless {
            entries.push(wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureViewArray(&views) });
        }
        device.create_bind_group(&wgpu::BindGroupDescriptor { label: Some("material bind group"), layout, entries: &entries })
    }

    // ------------------------------------------------------------------ Materialien & Texturen

    /// Linien im Weltraum (tiefengetestet), z. B. Splines. `segments`: Paare von Endpunkten mit sRGB-Farbe
    /// (RGBA, wird gegen das Tonemapping kompensiert, damit sie wie angegeben erscheint). Leer = keine Linien.
    pub fn set_lines(&mut self, device: &wgpu::Device, segments: &[([f32; 3], [f32; 3], [f32; 4])]) {
        self.scene_lines = Self::line_buffer(device, segments);
    }

    /// Wie [`set_lines`](Self::set_lines) für Linien, die auf Flächen der Szene liegen dürfen (Kollisionen).
    pub fn set_overlay_lines(&mut self, device: &wgpu::Device, segments: &[([f32; 3], [f32; 3], [f32; 4])]) {
        self.overlay_lines = Self::line_buffer(device, segments);
    }

    fn line_buffer(device: &wgpu::Device, segments: &[([f32; 3], [f32; 3], [f32; 4])]) -> Option<(wgpu::Buffer, u32)> {
        if segments.is_empty() {
            return None;
        }
        let tone = |c: [f32; 4]| {
            let ch = |v: f32| srgb_to_linear(v.clamp(0.0, 1.0));
            inverse_aces(Vec3::new(ch(c[0]), ch(c[1]), ch(c[2]))).extend(c[3]).to_array()
        };
        let data: Vec<LineVertex> = segments
            .iter()
            .flat_map(|&(a, b, c)| {
                let color = tone(c);
                [LineVertex { position: a, color }, LineVertex { position: b, color }]
            })
            .collect();
        let buf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("scene lines"),
            contents: bytemuck::cast_slice(&data),
            usage: wgpu::BufferUsages::VERTEX,
        });
        Some((buf, data.len() as u32))
    }

    /// Fähigkeiten des Geräts für Materialtexturen.
    pub fn texture_caps(&self) -> TextureCaps {
        self.pool.caps()
    }

    /// Lädt eine Materialtextur hoch (`srgb` für Farb-, nicht für Daten-Texturen).
    pub fn upload_texture(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        data: &assets::TextureData,
        srgb: bool,
        label: &str,
    ) -> Result<TextureId, String> {
        self.pool.upload(device, queue, data, srgb, label)
    }

    /// Textur in anderer Auflösung einsetzen (Streaming), der Index bleibt.
    pub fn replace_texture(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, id: TextureId, data: &assets::TextureData, srgb: bool, label: &str) -> Result<(), String> {
        self.pool.replace(device, queue, id, data, srgb, label)
    }

    /// Oberste Mip-Stufen verwerfen (Streaming), siehe [`TexturePool::shrink`].
    pub fn shrink_textures(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, items: &[(TextureId, u32)]) -> Vec<Option<u64>> {
        self.pool.shrink(device, queue, items)
    }

    /// Texturbedarf berechnen (nur mit Texture Streaming). `wake` fordert weitere Frames an, solange gerechnet wird.
    pub fn set_texture_demand(&mut self, wake: Option<std::sync::Arc<dyn Fn() + Send + Sync>>) {
        self.demand_wake = wake;
        self.demand = Default::default();
        (self.viewport_need, self.icon_need_changed) = (None, false);
    }

    /// Fertiger Texturbedarf: Texel pro UV-Einheit je Material (0 = von hier nicht zu sehen).
    pub fn take_texture_demand(&mut self) -> Option<Vec<f32>> {
        let fresh = self.demand.take();
        if fresh.is_none() && !(self.icon_need_changed && self.viewport_need.is_some()) {
            return None;
        }
        self.icon_need_changed = false;
        self.viewport_need = fresh.or(self.viewport_need.take());
        let mut need = self.viewport_need.clone()?;
        need.iter_mut().zip(&self.icon_need).for_each(|(n, &i)| *n = n.max(i));
        Some(need)
    }

    pub fn release_texture(&mut self, id: TextureId) {
        self.pool.release(id);
    }

    /// Ersetzt die Materialtabelle (Index = [`SceneInstance::material`]). Ein leeres Slice behält das
    /// Standardmaterial an Index 0.
    pub fn set_materials(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, materials: &[MaterialDesc]) {
        let defaults = [MaterialDesc::default()];
        let src = if materials.is_empty() { &defaults[..] } else { materials };
        let mut wanted = Vec::new();
        self.material_programs = src.iter().map(|m| m.gsl_program.as_ref().map(|b| {
            if !wanted.contains(&b.program) {
                wanted.push(b.program.clone());
            }
            b.program.clone()
        })).collect();
        self.wanted_programs = wanted;
        self.materials = src.iter().map(|m| self.gpu_material(m)).collect();
        self.assign_gsl_indices();
        let passes: Vec<MaterialPass> = src.iter().map(MaterialDesc::pass).collect();
        let mf: Vec<(bool, bool)> = src.iter().map(|m| (!m.hidden && !m.waiting_for_alpha(), m.foliage_billboard)).collect();
        if mf != self.material_foliage {
            self.material_foliage = mf;
            self.foliage.dirty = true;
        }
        if passes != self.passes {
            self.passes = passes;
            self.cull_dirty = true;
        }
        if self.material_buf.write_all(device, queue, bytemuck::cast_slice(&self.materials)) {
            self.material_bind_dirty = true;
        }
        self.request_mesh_shaders(device, queue);
    }

    fn gpu_material(&self, m: &MaterialDesc) -> GpuMaterial {
        let mut gpu = m.gpu();
        if let Some(binding) = &m.gsl_program {
            gpu.gsl_params = binding.params;
            for (slot, (id, _)) in gpu.gsl_maps.iter_mut().flatten().zip(&binding.textures) {
                *slot = id.0;
            }
            let ids = gpu.textures.into_iter().chain(gpu.gsl_maps.into_iter().flatten());
            for (layers, id) in gpu.gsl_layers.iter_mut().flatten().zip(ids) {
                *layers = self.pool.layers(TextureId(id));
            }
        }
        gpu
    }

    /// Texture arrivals keep the program of existing slots. New references append
    /// slots. A table reorder or shader change requires a full material reset.
    pub fn update_materials(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, src: &[MaterialDesc], dirty: &[u32]) {
        let old = self.materials.len();
        if src.len() < old || self.material_programs.len() != old || dirty.iter().any(|&slot| {
            let i = slot as usize;
            i < old && self.material_programs[i].as_ref() != src[i].gsl_program.as_ref().map(|b| &b.program)
        }) {
            self.set_materials(device, queue, src);
            return;
        }
        let split = dirty.partition_point(|&i| (i as usize) < old);
        for i in dirty[..split].iter().map(|&i| i as usize).chain(old..src.len()) {
            let m = &src[i];
            let program = m.gsl_program.as_ref().map(|b| b.program.clone());
            let mut gpu = self.gpu_material(m);
            let slot = self.shaders.slot(program.as_ref(), self.terrain_available());
            gpu.gsl[0] = u32::from(slot != 0);
            let pass = m.pass();
            let foliage = (!m.hidden && !m.waiting_for_alpha(), m.foliage_billboard);
            if i < old {
                self.cull_dirty |= self.passes[i] != pass;
                self.foliage.dirty |= self.material_foliage[i] != foliage;
                self.passes[i] = pass;
                self.material_foliage[i] = foliage;
                self.materials[i] = gpu;
            } else {
                if let Some(p) = &program {
                    if !self.wanted_programs.contains(p) {
                        self.wanted_programs.push(p.clone());
                    }
                }
                self.material_slots.push(slot);
                self.material_programs.push(program);
                self.passes.push(pass);
                self.material_foliage.push(foliage);
                self.materials.push(gpu);
            }
        }
        self.shadow.valid = false;
        let stride = std::mem::size_of::<GpuMaterial>();
        if src.len() > old {
            self.cull_dirty = true;
            self.foliage.dirty = true;
            let bytes = bytemuck::cast_slice(&self.materials[old..]);
            let max = device.limits().max_buffer_size;
            if let Some((_, grew)) = self.material_buf.append(device, queue, bytes, max) {
                self.material_bind_dirty |= grew;
            } else {
                self.set_materials(device, queue, src);
                return;
            }
            self.request_mesh_shaders(device, queue);
        }
        for r in upload_ranges(&dirty[..split], old, stride) {
            queue.write_buffer(&self.material_buf.buffer, (r.start * stride) as u64, bytemuck::cast_slice(&self.materials[r]));
        }
    }

    fn terrain_available(&self) -> bool {
        self.terrain.is_some() && self.texture_caps().bindless
    }

    fn assign_gsl_indices(&mut self) {
        let terrain = self.terrain_available();
        self.material_slots.clear();
        for (gpu, program) in self.materials.iter_mut().zip(&self.material_programs) {
            let slot = self.shaders.slot(program.as_ref(), terrain);
            self.material_slots.push(slot);
            // Jedes Modul enthält genau ein Programm mit lokaler ID 1.
            gpu.gsl[0] = u32::from(slot != 0);
        }
        self.cull_dirty = true;
        self.shadow.valid = false;
    }

    fn shader_inputs(&self, device: &wgpu::Device) -> MeshShaderInputs {
        MeshShaderInputs {
            device: device.clone(),
            config: self.config,
            bindless: self.texture_caps().bindless,
            wire: self.wire_ok,
            mesh_layout: self.mesh_layout.clone(),
            frame_layout: self.frame_layout.clone(),
            material_layout: self.material_layout.clone(),
            terrain_layout: self.terrain_layout.clone(),
            scene_layout: self.water_input_layout.clone(),
            shadow_layout: self.shadow.layout.clone(),
        }
    }

    fn request_mesh_shaders(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.wanted_programs.is_empty() && !self.shaders.busy() && self.material_programs.is_empty() {
            return;
        }
        let inputs = self.shader_inputs(device);
        if self.shaders.request(&inputs, &self.wanted_programs, self.terrain_available()) {
            self.refresh_programs(device, queue);
        }
    }

    fn refresh_programs(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.assign_gsl_indices();
        if self.material_buf.write_all(device, queue, bytemuck::cast_slice(&self.materials)) {
            self.material_bind_dirty = true;
        }
    }

    /// Fertige Programme melden sich direkt bei der ereignisgesteuerten UI.
    pub fn set_shader_notify(&mut self, notify: std::sync::Arc<dyn Fn() + Send + Sync>) {
        self.shaders.set_notify(notify);
    }

    /// Basegame-Programme für kommende Dokumente, niedriger priorisiert als aktive Materialien.
    pub fn preload_shaders(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, programs: Vec<Program>) {
        self.shaders.enqueue(programs, self.texture_caps().bindless);
        self.request_mesh_shaders(device, queue);
    }

    pub fn clear_shader_preload(&mut self) {
        self.shaders.clear_queue();
    }

    fn collect_shaders(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, wait: bool) -> bool {
        let (finished, active) = self.shaders.collect(wait, &self.wanted_programs, self.terrain_available());
        if active { self.refresh_programs(device, queue); }
        if finished { self.request_mesh_shaders(device, queue); }
        finished
    }

    pub fn pump_mesh_shaders(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        if self.shaders.pending() { self.collect_shaders(device, queue, false); }
    }

    /// Nur sichtbare Dokumentanforderungen zählen für die Ladeanzeige.
    pub fn shaders_pending(&self) -> bool {
        self.shaders.busy() && self.shaders.interested(&self.wanted_programs, self.terrain_available())
    }

    pub fn shader_jobs_running(&self) -> bool {
        self.shaders.busy()
    }

    pub fn rejected_gsl_programs(&self) -> usize {
        self.shaders.rejected(&self.wanted_programs, self.terrain_available())
    }

    pub fn wait_for_shaders(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        while self.collect_shaders(device, queue, true) {}
    }

    /// Umgebungsbild für Streulicht und Spiegelungen; `None` = eingebauter Verlauf.
    pub fn set_environment(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, cube: Option<&assets::dds::CubeMap>) -> Result<(), String> {
        let (env, result) = match cube.map(|c| Environment::from_cube(device, queue, c).map(|e| crate::day::DaySky::standard(device, queue, e))).transpose() {
            Ok(e) => (e, Ok(())),
            Err(e) => (None, Err(e)),
        };
        self.environment = env.unwrap_or_else(|| Environment::gradient(device, queue));
        self.rebind_frame(device);
        result
    }

    pub fn has_day_probe(&self, key: u64) -> bool {
        self.day_sky.as_ref().is_some_and(|d| d.has(key))
    }

    /// Umgebungsbild einer Uhrzeit laden. `key` wählt der Aufrufer.
    pub fn add_day_probe(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, key: u64, cube: &assets::dds::CubeMap) -> Result<(), String> {
        let probe = Environment::from_cube(device, queue, cube)?;
        self.day_sky.get_or_insert_with(|| crate::day::DaySky::new(device)).add(key, probe);
        Ok(())
    }

    /// Geladene Umgebungsbilder mischen und statt des Standardbildes benutzen. Leer (oder nichts davon geladen) = Standardbild.
    pub fn blend_day_probes(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, mix: &[(u64, f32)]) {
        let used = !mix.is_empty() && self.day_sky.as_mut().is_some_and(|d| d.blend(device, queue, mix));
        if used != self.day_probes {
            self.day_probes = used;
            self.rebind_frame(device);
        }
    }

    fn frame_environment(&self) -> &Environment {
        self.day_sky.as_ref().filter(|_| self.day_probes).map_or(&self.environment, |d| &d.environment)
    }

    fn rebind_frame(&mut self, device: &wgpu::Device) {
        let max = device.limits().max_storage_buffer_binding_size;
        self.frame_bind_group = Self::make_frame_bind_group(
            device, &self.frame_layout, &self.camera_buf, storage_binding(&self.instances, max), &self.visible_buf.buffer, &self.shadow, &self.lights_buf, self.frame_environment(),
        );
        self.shadow.rebind(device, storage_binding(&self.instances, max), &self.visible_buf.buffer);
    }

    pub fn config(&self) -> RendererConfig {
        self.config
    }

    /// Drahtgitter-Darstellung verfügbar (Gerät unterstützt `POLYGON_MODE_LINE`).
    pub fn supports_wireframe(&self) -> bool {
        self.wire_ok
    }

    /// Ersetzt die gesamte Geometrie (und verwirft alle Instanzen).
    pub fn set_geometry(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, batch: &GeometryBatch) {
        self.set_geometry_sized(device, queue, batch, [0, 0]);
    }

    /// Vor dem ersten Upload passend reservieren. Keine Kopie der vorherigen Map.
    pub fn set_geometry_sized(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, batch: &GeometryBatch, hint: [u64; 2]) {
        let max = device.limits().max_buffer_size;
        let fit = |buf: &mut GrowBuffer, needed: usize, suggested: u64| {
            let needed = needed as u64;
            let target = if (needed..=max).contains(&suggested) { suggested } else { needed };
            let target = target + if target > GEOMETRY_RESERVE && target + GEOMETRY_RESERVE <= max { GEOMETRY_RESERVE } else { 0 };
            if target > buf.capacity || buf.capacity > target.saturating_mul(2).max(16 << 20) {
                *buf = GrowBuffer::new(device, buf.label, buf.usage, target);
            }
        };
        fit(&mut self.vertices, std::mem::size_of_val(batch.vertices.as_slice()), hint[0]);
        fit(&mut self.indices, std::mem::size_of_val(batch.indices.as_slice()), hint[1]);
        self.vertices.write_all(device, queue, bytemuck::cast_slice(&batch.vertices));
        self.indices.write_all(device, queue, bytemuck::cast_slice(&batch.indices));
        self.meshes = batch.meshes.clone();
        self.mesh_spheres = batch.meshes.iter().map(|m| m.sphere).collect();
        self.set.set(&[], &self.mesh_spheres);
        self.cull_dirty = true;
        tracing::debug!(meshes = self.meshes.len(), vertices = batch.vertices.len(), "Geometry uploaded");
    }

    /// Hängt Geometrie an die Arena an (bestehende Meshes und Instanzen bleiben gültig). Die Meshes des
    /// Batches bekommen die Ids `base..base + batch.meshes.len()`; Rückgabe `base`. Instanzen auf die neuen
    /// Meshes werden erst mit dem nächsten [`Self::set_scene_instances`] gezeichnet.
    /// Fehler, wenn das Puffer-Limit des Geräts überschritten würde.
    pub fn append_geometry(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, batch: &GeometryBatch) -> Result<u32, String> {
        let max = device.limits().max_buffer_size;
        let vsize = std::mem::size_of::<Vertex>() as u64;
        let vbytes = batch.vertices.len() as u64 * vsize;
        let ibytes = batch.indices.len() as u64 * 4;
        if self.vertices.len + vbytes > max || self.indices.len + ibytes > max {
            return Err(t!("Geometry buffer full ({} + {} MB > {} MB)",
                self.vertices.len.max(self.indices.len) >> 20,
                vbytes.max(ibytes) >> 20,
                max >> 20
            ));
        }
        let (voff, _) = self.vertices.append(device, queue, bytemuck::cast_slice(&batch.vertices), max).ok_or(t!("Vertex buffer full"))?;
        let (ioff, _) = self.indices.append(device, queue, bytemuck::cast_slice(&batch.indices), max).ok_or(t!("Index buffer full"))?;
        let (vbase, ibase) = ((voff / vsize) as i32, (ioff / 4) as u32);
        let base = self.meshes.len() as u32;
        for m in &batch.meshes {
            self.meshes.push(MeshRange { base_vertex: m.base_vertex + vbase, first_index: m.first_index + ibase, ..*m });
            self.mesh_spheres.push(m.sphere);
        }
        self.cull_dirty = true;
        Ok(base)
    }

    /// Erster Vertex eines Meshes in der Arena.
    pub fn mesh_base_vertex(&self, id: MeshId) -> Option<i32> {
        self.meshes.get(id.0 as usize).map(|m| m.base_vertex)
    }

    /// Überschreibt Vertices ab `first_vertex` (Arena) – CPU-Skinning. `meshes` bekommen die lokale
    /// Bounding-Sphere `sphere`; ihre Instanzen danach mit [`Self::update_instances`] neu schreiben.
    pub fn write_vertices(&mut self, queue: &wgpu::Queue, first_vertex: i32, vertices: &[Vertex], meshes: &[MeshId], sphere: Vec4) -> bool {
        let vsize = std::mem::size_of::<Vertex>() as u64;
        let (Ok(first), false) = (u64::try_from(first_vertex), vertices.is_empty()) else { return false };
        if (first + vertices.len() as u64) * vsize > self.vertices.len {
            return false;
        }
        queue.write_buffer(&self.vertices.buffer, first * vsize, bytemuck::cast_slice(vertices));
        for m in meshes {
            if let Some(r) = self.meshes.get_mut(m.0 as usize) {
                r.sphere = sphere;
                self.mesh_spheres[m.0 as usize] = sphere;
            }
        }
        self.cull_dirty = true;
        true
    }

    /// Belegter Grafikspeicher der Geometrie-Arena (Vertices + Indizes, Bytes) und der zuletzt hochgeladenen
    /// Instanzdaten.
    pub fn geometry_bytes(&self) -> (u64, u64) {
        (self.vertices.len + self.indices.len, self.instances.len)
    }

    pub fn geometry_lengths(&self) -> [u64; 2] {
        [self.vertices.len, self.indices.len]
    }

    /// Reservierte Bytes einschließlich noch ungenutzter Kapazität.
    pub fn geometry_capacity(&self) -> (u64, u64) {
        (self.vertices.capacity + self.indices.capacity, self.instances.capacity)
    }

    /// Ersetzt alle Instanzen (Slot = Index in `instances`).
    pub fn set_scene_instances(&mut self, instances: &[SceneInstance]) {
        self.set.set(instances, &self.mesh_spheres);
        self.cull_dirty = true;
    }

    /// Append without moving existing slots, including their selection and decal bindings.
    pub fn append_scene_instances(&mut self, first: usize, instances: &[SceneInstance]) -> bool {
        if first != self.set.slot_pos.len() { return false; }
        self.set.append(instances, &self.mesh_spheres);
        self.cull_dirty = true;
        true
    }

    /// Aktualisiert die Instanzen `slots` (Index in `instances`). `false`, wenn ein Slot unbekannt ist oder das Mesh
    /// wechselt (dann [`Self::set_scene_instances`] aufrufen).
    pub fn update_instances(&mut self, slots: &[u32], instances: &[SceneInstance]) -> bool {
        slots.is_empty() || self.set.update(slots, instances, &self.mesh_spheres, &self.shadow.drawn())
    }

    /// Wie [`Self::update_instances`], wenn sich nur `selected` und `highlight_hidden` geändert haben.
    pub fn update_selection(&mut self, slots: &[u32], instances: &[SceneInstance]) -> bool {
        slots.is_empty() || self.set.update_selection(slots, instances, &self.mesh_spheres, &self.shadow.drawn())
    }

    /// Setzt das Terrain (oder entfernt es mit `None`).
    pub fn set_terrain(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: Option<TerrainData>) {
        self.terrain = data.map(|data| {
            let size = wgpu::Extent3d { width: data.width, height: data.height, depth_or_array_layers: 1 };
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("terrain heightmap"),
                size,
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R16Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            queue.write_texture(
                wgpu::TexelCopyTextureInfo { texture: &texture, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
                bytemuck::cast_slice(&data.heights.read().unwrap().data),
                wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(data.width * 2), rows_per_image: Some(data.height) },
                size,
            );
            let texture_view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            let uniform = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("terrain uniform"),
                size: std::mem::size_of::<TerrainUniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let chunks = GrowBuffer::new(device, "terrain chunks", wgpu::BufferUsages::STORAGE, 16 * 1024);
            let bind_group = Self::terrain_bind_group(device, &self.terrain_layout, &uniform, &texture_view, &chunks.buffer, &self.terrain_tex);
            let t = TerrainGpu { data: std::sync::Arc::new(data), uniform, _texture: texture, texture_view, chunks, chunk_list: Vec::new(),
                shadow_ranges: Default::default(), bind_group, visible: true };
            self.write_terrain_uniform(queue, &t);
            t
        });
        if !self.material_programs.is_empty() { self.refresh_programs(device, queue); }
        self.request_mesh_shaders(device, queue);
        self.decals.set_terrain(device, self.terrain.as_ref().map(|t| (t.data.as_ref(), &t.uniform, &t.texture_view)));
        self.decals.set_decals(device, None, &[]);
        self.cull_dirty = true;
    }

    /// Andere Heightmap gleicher Größe anzeigen (Geländevorschau). Geänderte Bereiche danach mit
    /// [`Self::update_terrain_heights`] hochladen.
    pub fn set_terrain_heights(&mut self, heights: std::sync::Arc<std::sync::RwLock<::terrain::Grid<u16>>>) {
        if let Some(t) = &mut self.terrain {
            std::sync::Arc::make_mut(&mut t.data).heights = heights;
        }
    }

    /// Terrain-Pinsel: Höhen im Texel-Rechteck `[x, z, w, h]` ersetzen (GPU-Teilupload, LOD-Pyramide, betroffene
    /// Foliage-Zellen). Decal-Sichtbarkeit und Reihenfolge aktualisieren.
    pub fn update_terrain_heights(&mut self, queue: &wgpu::Queue, rect: [u32; 4]) {
        let Some(t) = &mut self.terrain else { return };
        let [x, z, w, h] = rect;
        if w == 0 || h == 0 || x + w > t.data.width || z + h > t.data.height {
            return;
        }
        queue.write_texture(
            wgpu::TexelCopyTextureInfo { texture: &t._texture, mip_level: 0, origin: wgpu::Origin3d { x, y: z, z: 0 }, aspect: wgpu::TextureAspect::All },
            bytemuck::cast_slice(&t.data.heights.read().unwrap().data[((z * t.data.width + x) as usize)..]),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(t.data.width * 2), rows_per_image: Some(h) },
            wgpu::Extent3d { width: w, height: h, depth_or_array_layers: 1 },
        );
        std::sync::Arc::make_mut(&mut t.data).refresh_rect(rect);
        self.decals.refresh_heights(&t.data, rect);
        let (ax, az) = t.data.texel_to_local(x as f32, z as f32);
        let (bx, bz) = t.data.texel_to_local((x + w) as f32, (z + h) as f32);
        self.foliage.invalidate_rect(glam::Vec2::new(ax, az), glam::Vec2::new(bx, bz));
        self.cull_dirty = true;
    }

    /// Terrain-Pinsel: gepackte Weights (Top-4 Index + Gewicht) im Texel-Rechteck ersetzen.
    pub fn update_terrain_weights(&mut self, queue: &wgpu::Queue, rect: [u32; 4], indices: &[[u8; 4]], weights: &[[u8; 4]]) -> bool {
        self.terrain_tex.update_weights(queue, rect, indices, weights)
    }

    /// Ersetzt die aufs Terrain projizierten terrainDecals (Geometrie aus [`crate::decal::drape`]). Ohne Terrain
    /// wird nichts gezeichnet.
    pub fn set_terrain_decals(&mut self, device: &wgpu::Device, decals: &[crate::decal::TerrainDecal]) {
        self.decals.set_decals(device, self.terrain.as_ref().map(|t| t.data.as_ref()), decals);
        self.cull_dirty = true;
    }

    pub fn patch_terrain_decals(&mut self, device: &wgpu::Device, queue: &wgpu::Queue,
                                decals: Vec<crate::decal::TerrainDecal>, order: impl Fn(u32) -> usize) -> bool {
        let Some(t) = &self.terrain else { return false };
        self.cull_dirty = true;
        self.decals.patch(device, queue, &t.data, decals, order)
    }

    fn terrain_bind_group(
        device: &wgpu::Device,
        layout: &wgpu::BindGroupLayout,
        uniform: &wgpu::Buffer,
        view: &wgpu::TextureView,
        chunks: &wgpu::Buffer,
        tex: &TerrainTextures,
    ) -> wgpu::BindGroup {
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain bind group"),
            layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(view) },
                wgpu::BindGroupEntry { binding: 2, resource: chunks.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 3, resource: wgpu::BindingResource::TextureView(&tex.index_view) },
                wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(&tex.weight_view) },
                wgpu::BindGroupEntry { binding: 5, resource: tex.layers.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&tex.color_view) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&tex.sampler) },
                wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Sampler(&tex.gather_sampler) },
                wgpu::BindGroupEntry { binding: 9, resource: wgpu::BindingResource::TextureView(&tex.ground_view) },
                wgpu::BindGroupEntry { binding: 10, resource: tex.ground_layers.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 11, resource: tex.ground_meta.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 12, resource: wgpu::BindingResource::TextureView(&tex.disp_view) },
                wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::Sampler(&tex.disp_sampler) },
                wgpu::BindGroupEntry { binding: 14, resource: wgpu::BindingResource::TextureView(&tex.overlay_view) },
                wgpu::BindGroupEntry { binding: 15, resource: wgpu::BindingResource::TextureView(&tex.overlay_palette_view) },
            ],
        })
    }

    fn ground_active(&self) -> bool {
        let (st, tt) = (&self.settings, &self.terrain_tex);
        st.ground_detail && st.terrain_textures && tt.ground_size.is_some() && tt.ground_layer_count > 0
    }

    /// Displacement-Faktor (0 = aus): Relief-Regler, mit Terrain-Texturen und geladenen Displacement-Maps.
    fn displacement_factor(&self) -> f32 {
        let tt = &self.terrain_tex;
        if self.settings.terrain_textures && tt.has_displacement && (tt.weights.is_some() || self.ground_active()) {
            self.settings.ground_parallax.max(0.0)
        } else {
            0.0
        }
    }

    fn write_terrain_uniform(&self, queue: &wgpu::Queue, t: &TerrainGpu) {
        let d = &t.data;
        let tt = &self.terrain_tex;
        let st = &self.settings;
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        let (ww, wh, slots) = tt.weights.unwrap_or((1, 1, 1));
        let active = st.terrain_textures && tt.layer_count > 0 && (tt.weights.is_some() || tt.has_color_map);
        let fallback = st.terrain_fallback_layer.min(tt.layer_count.saturating_sub(1));
        let (lod0, lod1) = self.terrain_lod_blend;
        let u = TerrainUniform {
            model: d.model.to_cols_array_2d(),
            dims: [d.width as f32, d.height as f32, d.height_scale, d.units_per_pixel],
            color: [0.085, 0.11, 0.055, 1.0],
            layer_params: [b(active), slots as f32, fallback as f32, tt.layer_count as f32],
            lod_params: [ww as f32, wh as f32, lod0, lod1.max(lod0 + 1.0)],
            detail_params: [b(tt.has_color_map), b(tt.weights.is_some() && st.textures), b(st.normal_maps), tt.noise.filter(|_| st.textures).map_or(0.0, |t| t.0 as f32)],
            ground_params: [
                b(self.ground_active()),
                tt.ground_size.unwrap_or(1) as f32,
                if st.textures { st.ground_parallax.max(0.0) } else { 0.0 },
                GROUND_PARALLAX_DISTANCE,
            ],
            // GIANTS: Distanz-/LOD-Texturen mit defaultTexCoords · 16 [V terrainShader.xml]
            ground_params2: [16.0, self.displacement_factor(), self.ground_displacement.0, self.ground_displacement.1.max(0.01)],
            ground_params3: [self.eye.x, self.eye.y, self.eye.z, b(st.plow_share)],
            overlay_params: tt.overlay_size.map_or([1.0, 1.0, 0.0, 0.0], |(w, h)| [w as f32, h as f32, 1.0, 0.0]),
        };
        queue.write_buffer(&t.uniform, 0, bytemuck::bytes_of(&u));
    }

    // ------------------------------------------------------------------ Terrain-Texturen

    /// Gepackte Weight-Maps des Terrains hochladen (Top-4 Index + Gewicht je Texel).
    pub fn set_terrain_weights(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, w: &TerrainWeightsRef<'_>) {
        self.terrain_tex.set_weights(device, queue, w);
    }

    /// Layer-Tabelle (Index = Layer-Index der Weights) und Fern-Überblendung (lodBlendStart/-End in m).
    pub fn set_terrain_layers(&mut self, queue: &wgpu::Queue, layers: &[TerrainLayerDesc], lod_blend: (f32, f32)) {
        self.terrain_tex.set_layers(queue, layers);
        self.terrain_lod_blend = lod_blend;
    }

    /// Feldboden-Density-Map (Kantenlänge, Werte zeilenweise) hochladen; `None` = kein Feldboden.
    pub fn set_terrain_ground_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, map: Option<(u32, &[u16])>) {
        self.terrain_tex.set_ground_map(device, queue, map);
    }

    /// Rechteck `[x, y, w, h]` der Feldboden-Map aktualisieren (nach dem Malen/Undo).
    pub fn update_terrain_ground_map(&mut self, queue: &wgpu::Queue, rect: [u32; 4], data: &[u16]) -> bool {
        self.terrain_tex.update_ground_map(queue, rect, data)
    }

    /// Displacement-Maps (Grund-Layer + Overlays) und Sichtweite/Ausblendstrecke des `DisplacementLayer` (m).
    pub fn set_terrain_displacement(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        d: Option<&crate::terrain_textures::TerrainDisplacementRef<'_>>,
        view: (f32, f32),
    ) {
        self.terrain_tex.set_displacement(device, queue, d);
        self.ground_displacement = view;
        self.cull_dirty = true;
    }

    /// Overlay-Layer und Wert-Tabellen des Feldbodens.
    pub fn set_terrain_ground_layers(&mut self, queue: &wgpu::Queue, layers: &[crate::terrain_textures::GroundLayerDesc], tables: &crate::terrain_textures::GroundTables) {
        self.terrain_tex.set_ground_layers(queue, layers, tables);
    }

    /// Färbt das ganze Terrain nach den Werten einer Data Plane ein (`None` = aus): Größe und ein Farbindex je Texel.
    pub fn set_terrain_overlay(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, map: Option<(u32, u32, &[u8])>) {
        self.terrain_tex.set_overlay(device, queue, map);
    }

    /// Größe der hochgeladenen Einfärbung.
    pub fn terrain_overlay_size(&self) -> Option<(u32, u32)> {
        self.terrain_tex.overlay_size
    }

    /// Geändertes Rechteck `[x, y, w, h]` der Einfärbung.
    pub fn update_terrain_overlay(&self, queue: &wgpu::Queue, rect: [u32; 4], data: &[u8]) -> bool {
        self.terrain_tex.update_overlay(queue, rect, data)
    }

    /// Farben der Einfärbung (sRGB, Alpha = Deckkraft) je Farbindex.
    pub fn set_terrain_overlay_palette(&self, queue: &wgpu::Queue, palette: &[[u8; 4]; 256]) {
        self.terrain_tex.set_overlay_palette(queue, palette);
    }

    /// Noise-Map des Terrains (GIANTS `noiseMap`, dirtValue); `None` = keine Variation.
    pub fn set_terrain_noise(&mut self, noise: Option<TextureId>) {
        self.terrain_tex.noise = noise;
    }

    /// Fern-Farbkarte (RGBA8, sRGB-Werte, mit Mips).
    pub fn patch_terrain_color(&self, queue: &wgpu::Queue, level: usize, rect: [usize; 4], bytes: &[u8]) {
        self.terrain_tex.patch_color(queue, level as u32, rect.map(|v| v as u32), bytes);
    }

    pub fn set_terrain_color_map(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, data: &assets::TextureData) {
        self.terrain_tex.set_color_map(device, queue, data);
    }

    /// Terrain-Texturen verwerfen (neue Map).
    pub fn clear_terrain_textures(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) {
        self.terrain_tex.clear(device, queue);
    }

    /// Weltmatrix/Sichtbarkeit des Terrains ändern (z. B. nach Verschieben des TerrainTransformGroup).
    pub fn set_terrain_transform(&mut self, queue: &wgpu::Queue, model: Mat4, visible: bool) {
        if let Some(t) = &mut self.terrain {
            if t.data.model != model { std::sync::Arc::make_mut(&mut t.data).model = model; }
            t.visible = visible;
            self.cull_dirty = true;
        }
        if let Some(t) = &self.terrain {
            self.write_terrain_uniform(queue, t);
        }
    }

    // ------------------------------------------------------------------ Foliage

    /// Foliage einer Map setzen (Density Maps + Typen; Gruppen ggf. noch ohne Meshes) oder entfernen.
    pub fn set_foliage(&mut self, desc: Option<crate::foliage::FoliageDesc>) {
        self.foliage.set_desc(desc);
    }

    /// Shape-Varianten (LOD-Meshes/Materialien) aktualisieren, z. B. wenn Foliage-i3ds nachgeladen sind.
    pub fn set_foliage_groups(&mut self, groups: Vec<crate::foliage::FoliageGroup>) {
        self.foliage.set_groups(groups);
    }

    /// Generierte Foliage (Tests/Diagnose).
    /// Geänderte Density Map (Field Toolkit): Pixel übernehmen, betroffene Foliage-Zellen neu erzeugen.
    pub fn update_foliage_density(&mut self, source: &std::path::Path, rect: [usize; 4], value: &dyn Fn(usize, usize) -> u16) -> bool {
        self.foliage.update_density(source, rect, value)
    }

    pub fn foliage(&self) -> Option<&crate::foliage::FoliageField> {
        self.foliage.field()
    }

    /// Terrain-Daten (Höhenabfrage, Picking).
    pub fn shared_terrain(&self) -> Option<std::sync::Arc<TerrainData>> {
        self.terrain.as_ref().map(|t| t.data.clone())
    }

    pub fn terrain(&self) -> Option<&TerrainData> {
        self.terrain.as_ref().map(|t| t.data.as_ref())
    }

    /// Kamera-Uniforms schreiben, geänderte Instanzdaten hochladen, Culling ausführen. Vor [`Self::render`].
    pub fn prepare(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, camera: &CameraParams, time: f32) {
        self.eye = camera.position;
        self.perspective = camera.proj.w_axis.w != 1.0;
        self.pump_mesh_shaders(device, queue);
        let wanted = PassKind::of(self.settings.debug_view, device).filter(|_| !self.settings.wireframe);
        if self.debug_passes.as_ref().map(|p| p.kind) != wanted {
            self.debug_passes = wanted.map(|kind| DebugPasses::new(device, self.config, self.pool.caps().bindless, kind, debug_passes::Layouts {
                frame: &self.frame_layout,
                material: &self.material_layout,
                terrain: &self.terrain_layout,
                foliage: self.foliage.layout(),
            }));
        }
        let mut u = CameraUniform::new(camera, self.settings.sun_direction, self.settings.sun_intensity);
        let st = &self.settings;
        let b = |v: bool| if v { 1.0 } else { 0.0 };
        u.material_options = [if st.normal_map_directx { 1.0 } else { -1.0 }, b(st.textures), b(st.normal_maps), st.ambient];
        u.weather = st.weather;
        u.sun_color = st.sun_color.extend(time).to_array();
        let day = st.active_day();
        if let Some(d) = day {
            u.day = crate::day::DayUniform::new(d, self.day_probes && self.day_sky.is_some());
        }
        u.set_sky(st.sky_visible(), day.map_or(u.sun_dir[1], |d| d.sun.0.y));
        if st.background == Background::Grey && !st.wireframe {
            // Dunst läuft in die Hintergrundfarbe.
            let c = inverse_aces(Vec3::splat(srgb_to_linear(st.viewport_grey)));
            u.sky = c.extend(1.0).to_array();
        }
        u.selection = st.selection_style.uniform(st.selection_color, self.wire_ok);
        if !st.show_selection {
            u.selection[3] = 0.0;
        }
        let height = self.viewport_height.max(1) as f32;
        let aspect = if camera.proj.x_axis.x > 0.0 { camera.proj.y_axis.y / camera.proj.x_axis.x } else { 1.0 };
        u.debug = [st.debug_view as u32 as f32, b(st.soft_shadows), (height * aspect).round(), height];
        queue.write_buffer(&self.camera_buf, 0, bytemuck::bytes_of(&u));
        let mut blit = blit_uniform(st);
        let contact = match st.debug_view {
            DebugView::Standard if !st.wireframe && st.shadows.enabled => 1.0,
            DebugView::AmbientOcclusion | DebugView::ScreenSpaceAmbientOcclusion => 2.0,
            _ => 0.0,
        };
        if contact > 0.0 {
            blit.inv_proj = camera.proj.inverse().to_cols_array_2d();
            blit.flags[2] = contact;
        }
        queue.write_buffer(&self.blit_params, 0, bytemuck::bytes_of(&blit));
        let local = if st.wireframe { &[][..] } else { self.lights.as_slice() };
        let mut lights = crate::lights::select(local, &Frustum::from_view_proj(camera.view_proj()), camera.position);
        if st.ge_lighting {
            lights.ge_preview();
        }
        let faces = lights.shadow_faces(st.shadows.enabled);
        let changed_faces = self.shadow.faces != faces;
        if changed_faces {
            self.shadow.faces = faces;
        }
        queue.write_buffer(&self.lights_buf, 0, bytemuck::bytes_of(&lights));

        // Sonnenschatten: Kaskaden je Frame (billig), Shadow Map bei Bedarf neu anlegen
        let demand_view = DemandView::new(&camera.proj, camera.position, self.viewport_height, st.use_view_distance);
        let instances_changed = self.set.dirty_all || !self.set.dirty.is_empty();
        if self.cull_dirty || instances_changed {
            self.demand.invalidate();
        }
        let mut rebind = false;
        let sh = st.shadows;
        let shadows_on = sh.enabled && st.sun_shadows && st.sun_intensity > 0.0 && !st.wireframe;
        rebind |= self.shadow.ensure_resolution(device, if shadows_on { sh.resolution.clamp(256, 8192) } else { 1 });
        self.shadow.foliage = sh.foliage && st.show_foliage;
        let sun = st.sun_direction.normalize_or(Vec3::Y);
        let wanted = shadows_on.then(|| {
            let proj = self.cascade_proj.unwrap_or(camera.proj);
            let near = (-proj.inverse().project_point3(glam::Vec3::Z).z).max(0.05);
            let s = ShadowSettings { resolution: self.shadow.resolution, ..sh };
            crate::shadow::cascades(&camera.view, &proj, near, sun, &s)
        });
        let shadow_key = shadows_on.then_some((sun, sh));
        if shadow_key != self.last_shadow || self.last_settings.is_some_and(|prev| prev.show_terrain != st.show_terrain) {
            self.cull_dirty = true;
        }
        // Shadow Map ungültig bei jeder Änderung von Einstellungen oder Materialien (auch neu geladene Texturen) und in den
        // Kaskaden, in deren Bereich sich Schattenwerfer geändert haben;
        // Kamerabewegungen prüft `ShadowGpu::select` je Kaskade. Andere Auflösungen aus dem Streaming ändern nichts.
        // Die Pixel-Lupe folgt der Maus und betrifft nur den Blit – sie darf die Shadow Map nicht ungültig machen.
        // Ebenso wenig die Umgebungsvorschau und die Sonnenfarbe, abgesehen von dem, was Vertices bewegt oder ausblendet.
        let shadow_settings = RenderSettings {
            magnifier: None,
            day: self.settings.day.map(|d| crate::day::DayPreview { season: d.season, wind_direction: d.wind_direction, ..Default::default() }),
            sun_color: Vec3::ONE,
            sun_intensity: if self.settings.sun_intensity > 0.0 { 1.0 } else { 0.0 },
            ..self.settings
        };
        let mut invalidate = self.last_settings != Some(shadow_settings) || self.cull_dirty || rebind;
        invalidate |= self.set.dirty_all || self.material_bind_dirty;
        invalidate |= self.last_cull.is_none_or(|c| c.2 != self.settings.use_view_distance);
        // BETTEREDITOR_SHADOW_ALWAYS: jedes Frame neu zeichnen (Benchmark „Kamera in Bewegung“)
        static ALWAYS: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
        if invalidate || *ALWAYS.get_or_init(|| std::env::var_os("BETTEREDITOR_SHADOW_ALWAYS").is_some()) {
            self.shadow.valid = false;
        }
        self.shadow.outdated |= std::mem::take(&mut self.set.shadow_change);
        self.last_settings = Some(shadow_settings);
        self.shadow.select(wanted);
        for k in sh.split_count.clamp(1, CASCADES)..CASCADES {
            self.shadow.redraw[k] = false;
        }
        match &self.shadow.cascades {
            Some(cs) => {
                let s = ShadowSettings { resolution: self.shadow.resolution, ..sh };
                queue.write_buffer(&self.shadow.uniform, 0, bytemuck::bytes_of(&ShadowUniform::new(cs, &s)));
                for (k, c) in cs.iter().enumerate() {
                    let mut cu = u;
                    cu.view_proj = c.view_proj.to_cols_array_2d();
                    cu.view = c.cull.rot.to_cols_array_2d();
                    cu.inv_view_proj = c.view_proj.inverse().to_cols_array_2d();
                    cu.position = c.light_pos.extend(1.0).to_array();
                    self.shadow.write_camera(queue, k, bytemuck::bytes_of(&cu));
                }
            }
            None => queue.write_buffer(&self.shadow.uniform, 0, bytemuck::bytes_of(&ShadowUniform::disabled())),
        }
        if self.pool.dirty || self.material_bind_dirty {
            self.material_bind_group = Self::make_material_bind_group(device, &self.material_layout, &self.material_buf.buffer, &self.sampler, &self.pool);
            self.pool.dirty = false;
            self.material_bind_dirty = false;
        }

        // Instanzdaten
        // (höchstens so viele, wie in ein Storage-Binding passen – darüber hinaus bleiben Instanzen unsichtbar)
        let max_instances = max_bound_instances(device.limits().max_storage_buffer_binding_size);
        let gpu = &self.set.gpu[..self.set.gpu.len().min(max_instances)];
        if gpu.len() < self.set.gpu.len() && !self.instance_limit_warned {
            self.instance_limit_warned = true;
            tracing::warn!(
                "{}", t!("{} instances, the GPU can only bind {} (limit {} MB) – the rest is not drawn",
                self.set.gpu.len(), max_instances, device.limits().max_storage_buffer_binding_size >> 20
            ));
        }
        if self.set.dirty_all {
            rebind |= self.instances.write_all(device, queue, bytemuck::cast_slice(gpu));
            self.set.dirty_all = false;
            self.set.dirty.clear();
        } else {
            let old = self.instances.len as usize / std::mem::size_of::<Instance>();
            if old < gpu.len() {
                let bytes = bytemuck::cast_slice(&gpu[old..]);
                let max = device.limits().max_storage_buffer_binding_size;
                rebind |= self.instances.append(device, queue, bytes, max)
                    .expect("instance slice is capped at the binding limit").1;
            }
        }
        let mut d = std::mem::take(&mut self.set.dirty);
        if !d.is_empty() {
            d.sort_unstable();
            d.dedup();
            d.retain(|&s| (s as usize) < gpu.len());
            let stride = std::mem::size_of::<Instance>();
            for range in upload_ranges(&d, gpu.len(), stride) {
                queue.write_buffer(&self.instances.buffer, (range.start * stride) as u64, bytemuck::cast_slice(&gpu[range]));
            }
        }

        // Culling nur bei Änderung von Kamera, Instanzen oder Einstellungen
        let vp = camera.view_proj();
        let key = (vp, camera.position, self.settings.use_view_distance);
        // Feinunterteilung fürs Feldboden-Displacement (Radius = Sichtweite des DisplacementLayer)
        let fine_radius = if self.displacement_factor() > 0.0 { self.ground_displacement.0 } else { 0.0 };
        // Casterlisten gibt es nur für die beim letzten Culling neu gezeichneten Kaskaden.
        let lists_missing = (0..CASCADES).any(|k| self.shadow.redraw[k] && !self.shadow.listed[k]);
        if self.cull_dirty || instances_changed || changed_faces || lists_missing || self.last_cull != Some(key) || self.last_fine != fine_radius
            || (invalidate && !self.shadow.faces.is_empty()) {
            let t = Instant::now();
            let frustum = Frustum::from_view_proj(vp);
            let mut visible = std::mem::take(&mut self.visible);
            let mut draws = std::mem::take(&mut self.draws);
            match self.shadow.cascades {
                Some(cs) => {
                    let redraw = self.shadow.redraw;
                    let boxes = std::array::from_fn(|k| if redraw[k] { cs[k].cull } else { LightBox { min: Vec3::INFINITY, max: Vec3::NEG_INFINITY, ..cs[k].cull } });
                    self.shadow.listed = redraw;
                    let mut sd = std::mem::take(&mut self.shadow.draws);
                    let sc = ShadowCull { boxes: &boxes, min_radius: cs.map(|c| c.min_caster_radius()), draws: &mut sd };
                    self.set.cull_with_shadows(&self.meshes, &self.passes, &frustum, camera.position, self.settings.use_view_distance, &mut visible, &mut draws, Some(sc));
                    self.shadow.draws = sd;
                    self.shadow.group_draws(&visible, |p| {
                        self.material_slots.get(self.set.cull[p as usize].material as usize).copied().unwrap_or(0)
                    });
                    self.shadow.upload_draws(device, queue);
                }
                None => {
                    self.set.cull(&self.meshes, &self.passes, &frustum, camera.position, self.settings.use_view_distance, &mut visible, &mut draws);
                    self.shadow.draws.iter_mut().flatten().for_each(Vec::clear);
                    self.shadow.listed = [false; CASCADES];
                }
            }
            let slot = |p: u32| self.material_slots.get(self.set.cull[p as usize].material as usize).copied().unwrap_or(0);
            for (k, list) in draws.iter_mut().enumerate() {
                let mp = MaterialPass::DRAWN.get(k / CullVariant::COUNT);
                let use_gsl = !matches!(mp, Some(MaterialPass::Water | MaterialPass::Impostor));
                let reorder = matches!(mp, Some(MaterialPass::Opaque | MaterialPass::Cutout));
                split_draws(list, &mut self.mesh_runs[k], &visible, |p| if use_gsl { slot(p) } else { 0 }, reorder);
            }
            self.stats.animated_shader = self.mesh_runs.iter().flatten().any(|run| self.shaders.animated(run.slot));
            self.shadow.local_draws.clear();
            let reset = invalidate || changed_faces;
            if reset {
                self.shadow.local_casters.reset();
            }
            let mut casters_changed = false;
            if !self.shadow.faces.is_empty() {
                for (i, face) in self.shadow.faces.iter().enumerate() {
                    let mut cu = u;
                    let vp = face.camera.view_proj();
                    cu.view_proj = vp.to_cols_array_2d();
                    cu.inv_view_proj = vp.inverse().to_cols_array_2d();
                    cu.view = face.camera.view.to_cols_array_2d();
                    cu.position = face.camera.position.extend(1.).to_array();
                    self.shadow.write_camera(queue, CASCADES+i, bytemuck::bytes_of(&cu));
                }
                casters_changed = self.set.local_casters(&self.meshes, &self.passes, &self.shadow.faces, camera.position,
                    st.use_view_distance, &self.material_slots, &mut self.shadow.local_casters, &d,
                    &mut visible, &mut self.shadow.local_draws);
            }
            self.shadow.local_dirty |= !self.shadow.faces.is_empty() && (reset || casters_changed);
            self.last_shadow = shadow_key;
            self.visible = visible;
            self.draws = draws;
            if !self.visible.is_empty() {
                rebind |= self.visible_buf.write_all(device, queue, bytemuck::cast_slice(&self.visible));
            }
            self.last_fine = fine_radius;
            if let Some(tg) = &mut self.terrain {
                let fine = fine_radius;
                tg.data.select_chunks_fine(camera.position, &frustum, self.settings.terrain_detail.max(0.5), fine, &mut tg.chunk_list);
                self.decals.update_lod(queue, &tg.data, &tg.chunk_list);
                let set = &self.set;
                self.decals.cull(&frustum, camera.position, self.settings.use_view_distance, |slot| set.slot_cull(slot, &self.passes));
                // Hinter die Hauptansicht kommen die Patches der Lichtkameras.
                // Auch Hügel außerhalb des Bildes können das sichtbare Tal abschatten.
                let main_count = tg.chunk_list.len();
                tg.shadow_ranges = Default::default();
                if let Some(cs) = self.shadow.cascades.filter(|_| tg.visible && st.show_terrain) {
                    for (k, cascade) in cs.iter().enumerate() {
                        if !self.shadow.redraw[k] {
                            continue;
                        }
                        let start = tg.chunk_list.len() as u32;
                        let light = Frustum::from_view_proj(cascade.view_proj);
                        tg.data.append_chunks(camera.position, &light, st.terrain_detail.max(0.5), 0.0, &mut tg.chunk_list);
                        tg.shadow_ranges[k] = start..tg.chunk_list.len() as u32;
                    }
                }
                if !tg.chunk_list.is_empty() && tg.chunks.write_all(device, queue, bytemuck::cast_slice(&tg.chunk_list)) {
                    self.terrain_tex.dirty = true;
                }
                tg.chunk_list.truncate(main_count);
            }
            self.cull_dirty = false;
            self.last_cull = Some(key);
            self.stats.cull_ms = t.elapsed().as_secs_f32() * 1e3;
        }
        d.clear();
        self.set.dirty = d;
        if rebind {
            self.rebind_frame(device);
        }
        if let Some(tg) = &mut self.terrain {
            if std::mem::take(&mut self.terrain_tex.dirty) {
                tg.bind_group = Self::terrain_bind_group(device, &self.terrain_layout, &tg.uniform, &tg.texture_view, &tg.chunks.buffer, &self.terrain_tex);
            }
        }
        if let Some(tg) = &self.terrain {
            // klein (≈ 0,1 KB): jedes Frame, damit Einstellungen (Fallback-Layer, an/aus) sofort wirken
            self.write_terrain_uniform(queue, tg);
        }
        let terrain_chunks = self.terrain.as_ref().filter(|t| t.visible && self.settings.show_terrain).map_or(0, |t| t.chunk_list.len() as u32);
        {
            let mf = &self.material_foliage;
            let foliage_on = self.settings.show_foliage && terrain_chunks > 0 && !self.settings.wireframe;
            self.foliage.prepare(
                device,
                queue,
                self.terrain.as_ref().map(|t| t.data.as_ref()),
                foliage_on,
                self.settings.foliage_distance,
                vp,
                camera.position,
                &|m| mf.get(m as usize).copied().unwrap_or((false, false)),
                &self.meshes,
            );
        }
        if let Some(wake) = &self.demand_wake {
            if std::mem::take(&mut self.foliage.need_changed) {
                self.demand.invalidate();
            }
            let (set, meshes, passes, foliage) = (&self.set, &self.meshes, &self.passes, &self.foliage);
            let foliage_factor = (self.settings.show_foliage && terrain_chunks > 0).then_some(self.settings.foliage_distance.max(0.05));
            let more = self.demand.step(demand_view, set.cull.len(), passes.len(), |v, r, need| set.texture_need(v, r, meshes, passes, need), |v, need| {
                if let (Some(f), Some(factor)) = (foliage.field(), foliage_factor) {
                    f.texture_need(v, factor, meshes, need);
                }
            });
            if more {
                wake();
            }
        }
        self.stats.shadows_outdated = self.shadow.outdated != 0;
        self.stats.meshes = self.meshes.len() as u32;
        self.stats.instances = self.set.len() as u32;
        let shadow_cmds = || self.shadow.draws.iter().flatten().flatten()
            .chain(self.shadow.local_draws.iter().flatten().map(|(_,_,d)| d));
        self.stats.shadow_instances = shadow_cmds().map(|d| d.instance_count).sum();
        self.stats.shadow_draws = shadow_cmds().count() as u32;
        self.stats.shadow_triangles = shadow_cmds().map(|d| d.index_count as u64 / 3 * d.instance_count as u64).sum();
        self.stats.visible_instances = self.visible.len() as u32 - self.stats.shadow_instances;
        let sky = self.settings.sky_visible() as u32;
        self.stats.draw_calls = self.draws.iter().map(|d| d.len() as u32).sum::<u32>() + (terrain_chunks > 0) as u32 + sky;
        self.stats.terrain_chunks = terrain_chunks;
        let decals_on = terrain_chunks > 0 && !self.settings.wireframe && self.settings.show_decals;
        let (_, decal_draws, decal_tris) = if decals_on { self.decals.stats() } else { (0, 0, 0) };
        self.stats.terrain_decals = decal_draws;
        self.stats.water_draws = if self.settings.wireframe && self.wire_ok { 0 } else {
            CullVariant::ALL.iter().map(|&v| self.draws[draw_list_index(MaterialPass::Water, v)].len() as u32).sum()
        };
        self.stats.draw_calls += decal_draws;
        self.stats.triangles = self.draws.iter().flatten().map(|d| d.index_count as u64 / 3 * d.instance_count as u64).sum::<u64>()
            + terrain_chunks as u64 * (self.patch_index_count / 3) as u64
            + decal_tris + sky as u64;
        self.stats.textures = self.pool.len() as u32;
        self.stats.texture_bytes = self.pool.bytes();
        self.stats.terrain_texture_bytes = self.terrain_tex.bytes();
        self.stats.foliage = self.foliage.stats;
        self.stats.draw_calls += self.foliage.stats.draws;
        self.stats.triangles += self.foliage.stats.triangles;
    }

    pub fn set_frame_ms(&mut self, ms: f32) {
        self.stats.frame_ms = ms;
    }

    pub fn stats(&self) -> RenderStats {
        self.stats
    }

    /// Shadow-Pässe (alle Kaskaden) in den Encoder schreiben – nach [`Self::prepare`], vor dem Hauptpass.
    pub fn render_shadows(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let terrain = self.terrain.as_ref().map(|t| crate::shadow_gpu::TerrainShadow {
            pipeline: &self.base_terrain.shadow,
            group: &t.bind_group,
            vertices: &self.patch_vertices,
            indices: &self.patch_indices,
            ranges: &t.shadow_ranges,
        });
        self.shadow.render(&self.shaders, encoder, &self.material_bind_group, &self.vertices.buffer, &self.indices.buffer, &self.foliage, &self.meshes, terrain);
    }

    /// Zeichnet die Szene, bei sichtbarem Wasser mit separatem Pass für die Brechung.
    pub fn render(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, target: &mut RenderTarget) {
        // Blit-Parameter (in prepare geschrieben) ins Ziel, das der Blitter bindet
        encoder.copy_buffer_to_buffer(&self.blit_params, 0, target.blit_params(), 0, std::mem::size_of::<crate::target::BlitUniform>() as u64);
        let counts = self.settings.debug_view.counts();
        target.keep_samples = self.settings.debug_view == DebugView::QuadOverdraw;
        let water = (self.stats.water_draws > 0 || self.refracts()) && !counts && self.debug_passes.is_none();
        if water {
            target.prepare_water_inputs(device, &self.water_input_layout);
        }
        {
            let mut pass = target.begin_opaque_pass(encoder, if counts { [0.0, 0.0, 0.0, 1.0] } else { self.settings.background_color() }, water);
            self.render_opaque(&mut pass);
            if !water {
                if self.settings.wireframe {
                    self.render_meshes(&mut pass, MaterialPass::Water, None);
                }
                self.render_transparent(&mut pass, None);
            }
        }
        if water {
            let inputs = target.water_inputs(encoder);
            let mut pass = target.begin_water_pass(encoder);
            pass.set_bind_group(0, &self.frame_bind_group, &[]);
            pass.set_bind_group(2, inputs, &[]);
            self.render_meshes(&mut pass, MaterialPass::Water, None);
            self.render_transparent(&mut pass, Some(inputs));
        }
    }

    /// Sichtbare durchsichtige Materialien, die die Szene dahinter verzerren.
    fn refracts(&self) -> bool {
        !(self.settings.wireframe && self.wire_ok)
            && CullVariant::ALL.iter().any(|&v| self.mesh_runs[draw_list_index(MaterialPass::Blend, v)].iter().any(|r| self.shaders.get(r.slot).is_some_and(|s| s.scene)))
    }

    fn render_opaque(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_bind_group(0, &self.frame_bind_group, &[]);
        let debug = self.debug_passes.as_ref();
        let counts = self.settings.debug_view.counts();
        if debug.is_none() {
            self.foliage.draw_depth(pass, &self.material_bind_group, &self.vertices.buffer, &self.indices.buffer, &self.meshes);
        }

        if let Some(t) = self.terrain.as_ref().filter(|t| t.visible && self.settings.show_terrain && !t.chunk_list.is_empty()) {
            let wire = self.base_terrain.wire.as_ref().filter(|_| self.settings.wireframe);
            pass.set_pipeline(debug.map(|d| &d.terrain).or(wire).unwrap_or(&self.base_terrain.fill));
            pass.set_bind_group(1, &t.bind_group, &[]);
            if self.pool.caps().bindless {
                pass.set_bind_group(2, &self.material_bind_group, &[]);
            }
            pass.set_vertex_buffer(0, self.patch_vertices.slice(..));
            pass.set_index_buffer(self.patch_indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..self.patch_index_count, 0, 0..t.chunk_list.len() as u32);
            if let Some(overlay) = self.base_terrain.wire_overlay.as_ref().filter(|_| self.settings.terrain_wireframe && !self.settings.wireframe) {
                pass.set_pipeline(overlay);
                pass.draw_indexed(0..self.patch_index_count, 0, 0..t.chunk_list.len() as u32);
            }
            if !self.settings.wireframe && self.settings.show_decals && debug.is_none() && self.settings.debug_view != DebugView::TerrainSlopes {
                self.decals.draw(pass, &self.material_bind_group);
            }
        }

        if let Some(c) = &self.icon_ground {
            c.draw_depth(pass);
        }
        for mp in [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Impostor] {
            self.render_meshes(pass, mp, None);
        }

        if let Some(d) = debug {
            self.foliage.draw_with(|| [&d.foliage[0], &d.foliage[1]], pass, &self.material_bind_group, &self.vertices.buffer, &self.indices.buffer, &self.meshes);
        } else {
            self.foliage.draw(pass, &self.material_bind_group, &self.vertices.buffer, &self.indices.buffer, &self.meshes);
        }
        if counts {
            return;
        }

        if self.settings.sky_visible() {
            pass.set_pipeline(&self.sky_pipeline);
            pass.draw(0..3, 0..1);
        }

        if self.settings.show_axes {
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, self.axis_lines.slice(..));
            pass.draw(0..self.axis_vertex_count, 0..1);
        }
        if let Some((buf, count)) = &self.scene_lines {
            pass.set_pipeline(&self.line_pipeline);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let Some((buf, count)) = &self.overlay_lines {
            pass.set_pipeline(&self.overlay_line_pipelines[self.overlay_lines_on_top as usize]);
            pass.set_vertex_buffer(0, buf.slice(..));
            pass.draw(0..*count, 0..1);
        }
        if let Some(c) = &self.icon_ground {
            c.draw_shadow(pass);
        }
    }

    /// `scene`: Farbe und Tiefe der deckenden Szene für Materialien mit Brechung.
    fn render_meshes(&self, pass: &mut wgpu::RenderPass<'_>, material_pass: MaterialPass, scene: Option<&wgpu::BindGroup>) {
        for v in CullVariant::ALL {
            let k = draw_list_index(material_pass, v);
            if let Some(d) = &self.debug_passes {
                if let Some(pipeline) = &d.meshes[k] {
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(1, &self.material_bind_group, &[]);
                    for run in &self.mesh_runs[k] {
                        self.draw_mesh_list(pass, k, run);
                    }
                }
                continue;
            }
            for run in &self.mesh_runs[k] {
                let wire = self.settings.wireframe && self.wire_ok;
                let refracts = |s: &MeshShaders| s.scene && material_pass == MaterialPass::Blend && !wire;
                let shaders = self.shaders.get(run.slot).filter(|s| scene.is_some() || !refracts(s));
                let pipeline = match shaders {
                    Some(s) if wire => s.wire.as_ref().unwrap(),
                    Some(s) => &s.pipelines[k],
                    None if wire => self.base_mesh.wire.as_ref().unwrap(),
                    None => &self.base_mesh.pipelines[k],
                };
                pass.set_pipeline(pipeline);
                pass.set_bind_group(1, &self.material_bind_group, &[]);
                if shaders.is_some_and(|s| s.terrain) {
                    pass.set_bind_group(2, &self.terrain.as_ref().unwrap().bind_group, &[]);
                } else if shaders.is_some_and(refracts) {
                    pass.set_bind_group(2, scene, &[]);
                }
                self.draw_mesh_list(pass, k, run);
            }
        }
    }

    fn draw_mesh_list(&self, pass: &mut wgpu::RenderPass<'_>, k: usize, run: &PipelineRun) {
        pass.set_vertex_buffer(0, self.vertices.buffer.slice(..));
        pass.set_index_buffer(self.indices.buffer.slice(..), wgpu::IndexFormat::Uint32);
        for d in &self.draws[k][run.range.clone()] {
            pass.draw_indexed(d.first_index..d.first_index + d.index_count, d.base_vertex, d.first_instance..d.first_instance + d.instance_count);
        }
    }

    fn render_transparent(&self, pass: &mut wgpu::RenderPass<'_>, scene: Option<&wgpu::BindGroup>) {
        self.render_meshes(pass, MaterialPass::Blend, scene);
        if self.settings.debug_view.counts() {
            return;
        }
        let overlays = if self.settings.show_selection { selection_overlays(self.settings.selection_style, self.wire_ok) } else { Vec::new() };
        for (overlay, k) in overlays {
            if self.draws[k].is_empty() {
                continue;
            }
            pass.set_bind_group(1, &self.material_bind_group, &[]);
            for run in &self.mesh_runs[k] {
                let shaders = self.shaders.get(run.slot);
                let wire = shaders.map_or_else(|| &self.base_mesh.selection_wire, |s| &s.selection_wire);
                let hidden = shaders.map_or_else(|| &self.base_mesh.hidden_highlight, |s| &s.hidden_highlight);
                match (overlay, wire) {
                    (SelectionOverlay::Wire, Some(p)) => pass.set_pipeline(p),
                    _ => pass.set_pipeline(hidden),
                }
                self.draw_mesh_list(pass, k, run);
            }
        }

        // Transparentes Gitter zuletzt (Depth-Test an, Depth-Write aus).
        if self.settings.show_grid {
            pass.set_pipeline(&self.grid_pipeline);
            pass.draw(0..3, 0..1);
        }
        let rain = self.settings.active_day().is_some_and(|d| d.rain.1 > 0.0);
        if rain && self.settings.sky_visible() && self.perspective {
            pass.set_pipeline(&self.rain_pipeline);
            pass.draw(0..3, 0..4);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::math::perspective_reverse_z;

    #[test]
    fn view_settings_defaults() {
        let s = RenderSettings::default();
        assert_eq!(s.debug_view, DebugView::Standard);
        assert!(s.soft_shadows && s.show_selection && s.show_decals);
        assert!(!s.terrain_wireframe);
        assert_eq!(s.magnifier, None);
        for (i, v) in DebugView::ALL.iter().enumerate() {
            assert_eq!(*v as usize, i);
        }
    }

    #[test]
    fn day_preview_only_reaches_tonemapped_views() {
        let mut s = RenderSettings { day: Some(crate::day::DayPreview { exposure: 2.0, ..Default::default() }), ..Default::default() };
        assert_eq!(blit_uniform(&s).env[..2], [1.0, 2.0]);
        s.debug_view = DebugView::Normals;
        assert_eq!(blit_uniform(&s).env, [0.0; 4]);
    }

    #[test]
    fn blit_uniform_follows_debug_view_and_magnifier() {
        let mut s = RenderSettings::default();
        assert_eq!(blit_uniform(&s), crate::target::BlitUniform::default());
        s.debug_view = DebugView::Normals;
        s.magnifier = Some(Magnifier { center: [10.0, 20.0], radius: 50.0, zoom: 0.5 });
        let u = blit_uniform(&s);
        assert_eq!(u.flags, [1.0, 1.0, 0.0, 0.0]);
        // Vergrößerung mindestens 1
        assert_eq!(u.magnifier, [10.0, 20.0, 50.0, 1.0]);
        assert_eq!(std::mem::size_of::<crate::target::BlitUniform>(), 96 + 13 * 16);
    }

    #[test]
    fn lod_levels_rank_ranges_within_a_group() {
        let c = Vec3::new(1.0, 2.0, 3.0);
        let with = |min: f32, max: f32, center: Vec3| {
            let mut i = at(0, 0.0);
            i.lod = Some(LodRange { center, min, max });
            i
        };
        let insts = [with(100.0, 500.0, c), with(0.0, 50.0, c), with(50.0, 100.0, c), at(0, 0.0), with(0.0, 30.0, Vec3::ZERO), with(30.0, 90.0, Vec3::ZERO)];
        assert_eq!(lod_codes(&insts), [3, 1, 2, 0, 1, 2]);
        // landet als Bits 2–7 in Instance.params.y (neben Impostor- und UV-Bits)
        let (_, s) = meshes();
        let mut set = InstanceSet::default();
        set.set(&insts, &s);
        let code = |set: &InstanceSet, slot: usize| set.gpu[set.slot_pos[slot] as usize].params[1] >> 2;
        assert_eq!((0..insts.len()).map(|slot| code(&set, slot)).collect::<Vec<_>>(), [3, 1, 2, 0, 1, 2]);
        // Update mit unverändertem LOD-Bereich behält die Stufe
        assert!(set.update(&[0], &insts, &s, &Default::default()));
        assert_eq!(code(&set, 0), 3);
    }

    #[test]
    fn draw_command_matches_wgpu_indirect_layout() {
        let d = DrawCommand { index_count: 1, instance_count: 2, first_index: 3, base_vertex: -4, first_instance: 5 };
        let w = wgpu::util::DrawIndexedIndirectArgs { index_count: 1, instance_count: 2, first_index: 3, base_vertex: -4, first_instance: 5 };
        assert_eq!(bytemuck::bytes_of(&d), w.as_bytes());
    }

    #[test]
    fn capacity_growth() {
        assert_eq!(grow_capacity(256, 100), 256);
        assert_eq!(grow_capacity(256, 257), 512);
        assert_eq!(grow_capacity(1024, 5000), 8192);
        assert_eq!(grow_capacity(512 << 20, (512 << 20) + 1), 640 << 20);
        assert_eq!(align_to(5, 4), 8);
        assert_eq!(align_to(8, 4), 8);
    }

    fn meshes() -> (Vec<MeshRange>, Vec<Vec4>) {
        let s = Vec4::new(0.0, 0.0, 0.0, 1.0);
        let m = vec![
            MeshRange { base_vertex: 0, first_index: 0, index_count: 36, sphere: s, bounds: [-Vec3::ONE, Vec3::ONE], uv_density: 1.0 },
            MeshRange { base_vertex: 24, first_index: 36, index_count: 6, sphere: s, bounds: [-Vec3::ONE, Vec3::ONE], uv_density: 1.0 },
        ];
        (m, vec![s, s])
    }

    fn at(mesh: u32, z: f32) -> SceneInstance {
        SceneInstance::new(MeshId(mesh), Mat4::from_translation(Vec3::new(0.0, 0.0, z)))
    }

    fn frustum() -> Frustum {
        let view = Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y);
        Frustum::from_view_proj(perspective_reverse_z(60f32.to_radians(), 1.0, 0.1) * view)
    }

    #[test]
    fn water_outside_view_does_not_schedule_a_water_pass() {
        let mut batch = GeometryBatch::default();
        let positions = [[-80.0, 0.0, -0.5], [80.0, 0.0, -0.5], [0.0, 0.0, 0.5]];
        let parts = [crate::geometry::MeshPart { first_index: 0, index_count: 3, base_vertex: 0 }];
        batch.push_mesh(&positions, None, None, None, &[0, 1, 2], &parts);
        let mut set = InstanceSet::default();
        set.set(&[at(0, 1.0), at(0, -2.0)], &[batch.meshes[0].sphere]);
        let frustum = frustum();
        assert!(frustum.intersects_sphere(Vec3::Z, batch.meshes[0].sphere.w));
        let (mut visible, mut draws) = (Vec::new(), Default::default());
        set.cull(&batch.meshes, &[MaterialPass::Water], &frustum, Vec3::ZERO, true, &mut visible, &mut draws);
        assert_eq!(visible, [1]);
    }

    #[test]
    fn streamed_slots_match_full_culling_and_keep_previous_gpu_indices() {
        let (meshes, spheres) = meshes();
        let mut set = InstanceSet::default();
        let mut insts = [at(1, -5.), at(0, -3.), at(1, -10.), at(0, -8.)];
        set.set(&insts[..1], &spheres);
        set.dirty_all = false;
        set.append(&insts[1..], &spheres);
        assert_eq!(set.slot_pos[0], 0);
        insts[1] = at(0, 5.);
        assert!(set.update(&[1], &insts, &spheres, &Default::default()));
        let mut full = InstanceSet::default();
        full.set(&insts, &spheres);
        let visible = |s: &InstanceSet| {
            let (mut vis, mut draws) = (Vec::new(), Default::default());
            s.cull(&meshes, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
            (vis.iter().map(|&i| s.sorted[i as usize]).collect::<Vec<_>>(), draws)
        };
        assert_eq!(visible(&set), visible(&full));
    }

    #[test]
    fn instances_are_sorted_by_mesh_and_culled() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        // Slots: 0 = Mesh 1 vorn, 1 = Mesh 0 hinter der Kamera, 2 = Mesh 0 vorn, 3 = unbekanntes Mesh
        let insts = [at(1, -10.0), at(0, 10.0), at(0, -20.0), at(7, -5.0)];
        set.set(&insts, &s);
        assert_eq!(set.len(), 3);
        assert_eq!(set.sorted, vec![1, 2, 0]);
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        assert_eq!(vis, vec![1, 2], "sortierte Positionen: Slot 2 (Mesh 0), Slot 0 (Mesh 1)");
        let draws = &draws[0];
        assert_eq!(draws.len(), 2);
        assert_eq!(draws[0], DrawCommand { index_count: 36, instance_count: 1, first_index: 0, base_vertex: 0, first_instance: 0 });
        assert_eq!(draws[1].first_instance, 1);
        assert_eq!(draws[1].base_vertex, 24);
    }

    /// Caster-Auswahl: castsShadows → Shadow-Pass; Schatten-Proxy nur im Shadow-Pass, nie im Bild; ohne
    /// castsShadows, ausgeblendet oder überblendetes Material → kein Schatten. Pipeline-Art nach Material-Pass.
    #[test]
    fn shadow_casters_follow_attributes_and_proxies() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        let mk = |z: f32, mat: u32, casts: bool, proxy: bool, visible: bool| {
            let mut i = at(0, z);
            i.material = mat;
            i.casts_shadows = casts;
            i.shadow_only = proxy;
            i.visible = visible;
            i
        };
        // Materialien: 0 deckend, 1 Ausschnitt, 2 Blending, 3 Impostor
        let passes = [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend, MaterialPass::Impostor];
        let insts = [
            mk(-10.0, 0, true, false, true),  // 0: Caster deckend
            mk(-11.0, 1, true, false, true),  // 1: Caster Alpha-Test
            mk(-12.0, 0, false, false, true), // 2: kein castsShadows
            mk(-13.0, 0, true, true, true),   // 3: Proxy (nur Schatten)
            mk(-14.0, 2, true, false, true),  // 4: Blending → kein Schatten
            mk(-15.0, 3, true, false, true),  // 5: Impostor
            mk(-16.0, 0, true, false, false), // 6: unsichtbar
        ];
        set.set(&insts, &s);
        let sun = Vec3::new(0.3, 0.8, 0.2).normalize();
        let (view, proj) = (Mat4::look_to_rh(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y), perspective_reverse_z(60f32.to_radians(), 1.0, 0.1));
        let cs = crate::shadow::cascades(&view, &proj, 0.1, sun, &ShadowSettings::default());
        let boxes = cs.map(|c| c.cull);
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        let mut sd: [[Vec<DrawCommand>; SHADOW_KINDS]; CASCADES] = Default::default();
        let sc = ShadowCull { boxes: &boxes, min_radius: [0.0; CASCADES], draws: &mut sd };
        set.cull_with_shadows(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis, &mut draws, Some(sc));
        let main_len: usize = draws.iter().flatten().map(|d| d.instance_count as usize).sum();
        let main: Vec<u32> = vis[..main_len].iter().map(|&p| set.sorted[p as usize]).collect();
        assert!(!main.contains(&3), "Proxy nicht im Bild: {main:?}");
        assert!(main.contains(&2) && main.contains(&0) && !main.contains(&6));
        // ohne Schatten: identisch zur Hauptliste
        let (mut vis0, mut draws0) = (Vec::new(), Default::default());
        set.cull(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis0, &mut draws0);
        assert_eq!((&vis0[..], &draws0), (&vis[..main_len], &draws));
        // Kaskade, die z = −10…−16 enthält: alle Caster; Slots je Art
        let slots = |k: usize, t: usize| -> Vec<u32> {
            let mut v: Vec<u32> = sd[k][t].iter().flat_map(|d| vis[d.first_instance as usize..(d.first_instance + d.instance_count) as usize].iter().map(|&p| set.sorted[p as usize])).collect();
            v.sort();
            v
        };
        let k = (0..CASCADES).find(|&k| !slots(k, 0).is_empty()).expect("eine Kaskade mit Castern");
        assert_eq!(slots(k, 0), vec![0, 3], "deckend: Caster + Proxy");
        assert_eq!(slots(k, 1), vec![1], "Alpha-Test");
        assert_eq!(slots(k, 2), vec![5], "Impostor");
        assert!(sd.iter().flatten().flatten().all(|d| d.first_instance as usize >= main_len), "Shadow-Listen hinter den Hauptlisten");
        // Mindestradius: zu kleine Caster entfallen
        let mut sd2: [[Vec<DrawCommand>; SHADOW_KINDS]; CASCADES] = Default::default();
        let (mut vis2, mut draws2) = (Vec::new(), Default::default());
        let sc = ShadowCull { boxes: &boxes, min_radius: [2.0; CASCADES], draws: &mut sd2 };
        set.cull_with_shadows(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis2, &mut draws2, Some(sc));
        assert_eq!(vis2.len(), main_len, "nur Hauptlisten");
        assert!(sd2.iter().flatten().all(Vec::is_empty));
    }

    /// Nach `append_geometry` gibt es mehr Meshes als beim letzten `set` – Culling darf nicht abstürzen
    /// (Absturz beim Nachladen der Referenzen) und zeichnet nur die bekannten Instanzen.
    #[test]
    fn culling_tolerates_meshes_appended_after_set() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        set.set(&[at(0, -10.0)], &s[..1]);
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        assert_eq!(vis, vec![0]);
        assert_eq!(draws[0].len(), 1);
    }

    #[test]
    fn update_hides_moves_and_marks_dirty() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        set.set(&[at(0, -10.0), at(0, -12.0)], &s);
        set.dirty_all = false;
        let mut hidden = at(0, -10.0);
        hidden.visible = false;
        let mut far = at(0, -500.0);
        far.clip_distance = 100.0;
        assert!(set.update(&[1, 0, 1], &[hidden, far], &s, &Default::default()));
        assert_eq!(set.dirty, vec![0, 1]);
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        assert!(vis.is_empty() && draws.iter().all(Vec::is_empty));
        set.cull(&m, &[], &frustum(), Vec3::ZERO, false, &mut vis, &mut draws);
        assert_eq!(vis, vec![1], "ohne Sichtweite: nur noch die ausgeblendete fehlt");
        // LOD gilt auch ohne Sichtweite
        let mut lod = at(0, -12.0);
        lod.lod = Some(LodRange { center: Vec3::new(0.0, 0.0, -12.0), min: 0.0, max: 5.0 });
        assert!(set.update(&[1], &[hidden, lod], &s, &Default::default()));
        set.cull(&m, &[], &frustum(), Vec3::ZERO, false, &mut vis, &mut draws);
        assert!(vis.is_empty());
        // anderes Mesh → Neuaufbau nötig
        assert!(!set.update(&[0], &[at(1, -10.0)], &s, &Default::default()));
        assert!(!set.update(&[9], &[at(0, -10.0)], &s, &Default::default()));
    }

    /// Viele Instanzen laufen über den parallelen Weg: gleiches Ergebnis wie ein Neuaufbau, Schattenbereich nur um
    /// die bewegten Schattenwerfer, Auswählen allein ändert keinen Schatten.
    #[test]
    fn bulk_updates_match_a_rebuild() {
        let (m, s) = meshes();
        let mut insts: Vec<_> = (0..40_000).map(|i| at(i % 2, -10.0 - i as f32 * 0.01)).collect();
        insts.iter_mut().for_each(|i| i.casts_shadows = true);
        let mut set = InstanceSet::default();
        set.set(&insts, &s);
        let slots: Vec<u32> = (0..40_000).filter(|i| i % 3 != 0).collect();
        for &i in &slots {
            insts[i as usize].selected = true;
        }
        let area = |z: f32| Some((LightBox { rot: Mat4::IDENTITY, min: Vec3::new(-9.0, -9.0, z - 5.0), max: Vec3::new(9.0, 9.0, z + 5.0) }, 0.0));
        let drawn = [area(-100.0), area(300.0), None, area(-400.0)];
        assert!(set.update_selection(&slots, &insts, &s, &drawn));
        assert_eq!(set.shadow_change, 0);
        for &i in &slots {
            insts[i as usize].model.w_axis.x += 0.5;
        }
        assert!(set.update(&slots, &insts, &s, &drawn));
        assert_eq!(set.shadow_change, 0b1001, "nur Kaskaden mit bewegten Schattenwerfern");
        let mut fresh = InstanceSet::default();
        fresh.set(&insts, &s);
        assert_eq!(bytemuck::cast_slice::<_, u8>(&set.gpu), bytemuck::cast_slice::<_, u8>(&fresh.gpu));
        let cull = |set: &InstanceSet| {
            let (mut vis, mut draws) = (Vec::new(), <[Vec<DrawCommand>; SCENE_DRAW_LISTS]>::default());
            set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
            (vis, draws)
        };
        let (a, b) = (cull(&set), cull(&fresh));
        assert!(!a.0.is_empty() && a.0 == b.0 && a.1 == b.1);
    }

    #[test]
    fn selected_flag_goes_to_alpha() {
        let mut i = at(0, 0.0);
        assert_eq!(i.gpu(0).color[3], 1.0);
        i.selected = true;
        assert_eq!(i.gpu(0).color[3], 2.0);
        i.material = 7;
        assert_eq!(i.gpu(0).params, [7, 0, 0, 0]);
        i.billboard = true;
        assert_eq!(i.gpu(0).params, [7, 1, 0, 0]);
    }

    #[test]
    fn culling_splits_instances_by_material_pass() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        // Material 0 deckend, 1 Ausschnitt, 2 Blending, 3 wetterbedingt unsichtbar; Material 9 → deckend.
        let mk = |mesh, z, mat| SceneInstance { material: mat, ..at(mesh, z) };
        set.set(&[mk(0, -10.0, 2), mk(0, -11.0, 0), mk(0, -12.0, 1), mk(1, -13.0, 1), mk(1, -14.0, 9), mk(1, -15.0, 3)], &s);
        let passes = [MaterialPass::Opaque, MaterialPass::Cutout, MaterialPass::Blend, MaterialPass::Hidden];
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        // deckend: Slot 1 (Mesh 0), Slot 4 (Mesh 1); Ausschnitt: Slot 2, Slot 3; Blending: Slot 0
        assert_eq!(vis, vec![1, 4, 2, 3, 0]);
        assert!(set.slot_cull(4, &passes).unwrap().visible);
        assert!(!set.slot_cull(5, &passes).unwrap().visible);
        assert_eq!(draws[0].iter().map(|d| (d.first_instance, d.instance_count)).collect::<Vec<_>>(), [(0, 1), (1, 1)]);
        assert_eq!(draws[4].iter().map(|d| (d.first_instance, d.base_vertex)).collect::<Vec<_>>(), [(2, 0), (3, 24)]);
        assert_eq!(draws[8], [DrawCommand { index_count: 36, instance_count: 1, first_index: 0, base_vertex: 0, first_instance: 4 }]);
        assert!(draws.iter().enumerate().all(|(k, d)| d.is_empty() || [0, 4, 8].contains(&k)), "nur einseitige, ungespiegelte Listen");
    }

    #[test]
    fn explicitly_selected_hidden_meshes_get_a_highlight_only() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        let selected = SceneInstance { selected: true, highlight_hidden: true, ..at(0, -10.0) };
        let hidden = SceneInstance { visible: false, ..selected };
        let shader_hidden = SceneInstance { material: 1, ..selected };
        let mesh_hidden = SceneInstance { hide_mesh: true, ..selected };
        let shadow_proxy = SceneInstance { shadow_only: true, ..selected };
        let distant = SceneInstance { clip_distance: 1.0, ..selected };
        let behind_camera = SceneInstance { model: Mat4::from_translation(Vec3::Z * 10.0), ..hidden };
        let invalid = SceneInstance { invalid_attributes: true, ..selected };
        set.set(&[selected, hidden, shader_hidden, mesh_hidden, shadow_proxy, distant, behind_camera, invalid], &s);
        let passes = [MaterialPass::Opaque, MaterialPass::Hidden];
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        // zuletzt: Auswahl-Drahtgitter, nur das sichtbare ausgewählte Mesh
        assert_eq!(vis, [0, 1, 2, 3, 4, 5, 0]);
        assert_eq!(draws[0][0].instance_count, 1);
        assert_eq!(draws[HIDDEN_HIGHLIGHT_LIST][0].first_instance, 1);
        assert_eq!(draws[HIDDEN_HIGHLIGHT_LIST][0].instance_count, 5);
        assert_eq!(draws[SELECTION_WIRE_LIST], [DrawCommand { first_instance: 6, ..draws[0][0] }]);

        assert!(set.update(&[1], &[hidden, SceneInstance { selected: false, highlight_hidden: false, ..hidden }], &s, &Default::default()));
        set.cull(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        assert_eq!(vis, [0, 2, 3, 4, 5, 0]);
    }

    #[test]
    fn selection_wireframe_lists_only_visible_selected_meshes() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        let plain = at(0, -10.0);
        let selected = SceneInstance { selected: true, ..plain };
        let selected_hidden = SceneInstance { visible: false, ..selected };
        let selected_impostor = SceneInstance { material: 1, ..selected };
        set.set(&[plain, selected, selected_hidden, selected_impostor], &s);
        let passes = [MaterialPass::Opaque, MaterialPass::Impostor];
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &passes, &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        let wire: Vec<u32> = draws[SELECTION_WIRE_LIST]
            .iter()
            .flat_map(|d| vis[d.first_instance as usize..(d.first_instance + d.instance_count) as usize].to_vec())
            .collect();
        assert_eq!(wire, [1], "nur das sichtbare, ausgewählte Standard-Mesh");
    }

    #[test]
    fn hidden_selected_meshes_follow_the_selection_style() {
        use SelectionOverlay::*;
        // Einfärben: ausgeblendete ausgewählte Meshes als halbtransparente Fläche
        assert_eq!(selection_overlays(SelectionStyle::Tint, true), [(HiddenFill, HIDDEN_HIGHLIGHT_LIST)]);
        // Drahtgitter: auch ausgeblendete ausgewählte Meshes nur als Kanten
        assert_eq!(selection_overlays(SelectionStyle::Wireframe, true), [(Wire, HIDDEN_HIGHLIGHT_LIST), (Wire, SELECTION_WIRE_LIST)]);
        // ohne Line-Rasterung: Fläche
        assert_eq!(selection_overlays(SelectionStyle::Wireframe, false), [(HiddenFill, HIDDEN_HIGHLIGHT_LIST)]);
    }

    #[test]
    fn selection_colour_uniform_per_style() {
        // Einfärben: lineare Farbe, w = 1; Standard entspricht der früheren festen Farbe
        let tint = SelectionStyle::Tint.uniform(DEFAULT_SELECTION_COLOR, true);
        assert_eq!(tint[3], 1.0);
        for (a, b) in tint[..3].iter().zip([1.0, 0.45, 0.05]) {
            assert!((a - b).abs() < 0.01, "{tint:?}");
        }
        // Drahtgitter: vor dem Tonemapping so gewählt, dass nach ACES die lineare Farbe herauskommt
        let wire = SelectionStyle::Wireframe.uniform(Vec3::new(0.0, 1.0, 0.5), true);
        assert_eq!(wire[3], 0.0);
        // `tonemap_aces` aus tonemap.wgsl nachgerechnet
        let c = Vec3::from_slice(&wire[..3]) * 1.5;
        let t = [[0.59719, 0.35458, 0.04823], [0.07600, 0.90834, 0.01566], [0.02840, 0.13383, 0.83777]].map(|m| {
            let v = c.dot(Vec3::from(m)).max(0.0);
            (v * (v + 0.0245786) - 0.000090537) / (v * (0.983729 * v + 0.432951) + 0.238081)
        });
        let out = [[1.60475, -0.53108, -0.07367], [-0.10208, 1.10813, -0.00605], [-0.00327, -0.07276, 1.07602]].map(|m| Vec3::from(t).dot(Vec3::from(m)));
        assert!(out[0].abs() < 1e-3, "{out:?}");
        assert!((out[1] - 0.95).abs() < 1e-3, "Weiß wird knapp unter 1 begrenzt: {out:?}");
        assert!((out[2] - srgb_to_linear(0.5)).abs() < 1e-3, "{out:?}");
        // ohne Line-Rasterung: zurück zum Einfärben
        assert_eq!(SelectionStyle::Wireframe.uniform(DEFAULT_SELECTION_COLOR, false), tint);
    }

    #[test]
    fn cull_variant_from_double_sided_and_mirroring() {
        let m = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        assert_eq!(CullVariant::of(false, &m), CullVariant { double_sided: false, mirrored: false });
        assert_eq!(CullVariant::of(true, &m), CullVariant { double_sided: true, mirrored: false });
        // negative Skalierung in einer Achse spiegelt, in zwei Achsen (= Drehung um 180°) nicht
        let mirror = Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0));
        assert!(CullVariant::of(false, &mirror).mirrored);
        assert!(CullVariant::of(true, &(m * mirror)).mirrored);
        assert!(!CullVariant::of(false, &Mat4::from_scale(Vec3::new(-1.0, -1.0, 1.0))).mirrored);
        assert!(CullVariant::of(false, &Mat4::from_scale(Vec3::new(-2.0, -0.5, -1.0))).mirrored);
    }

    #[test]
    fn pipeline_state_per_cull_variant() {
        let v = |d, m| CullVariant { double_sided: d, mirrored: m };
        // einseitig: Rückseiten weg; Meshes sind CCW modelliert (Test map_us_winding_convention)
        assert_eq!(v(false, false).cull_mode(), Some(wgpu::Face::Back));
        assert_eq!(v(false, false).front_face(), wgpu::FrontFace::Ccw);
        // gespiegelt: Windung dreht sich um
        assert_eq!(v(false, true).cull_mode(), Some(wgpu::Face::Back));
        assert_eq!(v(false, true).front_face(), wgpu::FrontFace::Cw);
        // doppelseitig: kein Culling; Windung nur für front_facing (Normale der Rückseite)
        assert_eq!(v(true, false).cull_mode(), None);
        assert_eq!(v(true, false).front_face(), wgpu::FrontFace::Ccw);
        assert_eq!(v(true, true).cull_mode(), None);
        assert_eq!(v(true, true).front_face(), wgpu::FrontFace::Cw);
        // Indizes eindeutig, passweise hintereinander
        let mut seen = std::collections::HashSet::new();
        for p in MaterialPass::DRAWN {
            for c in CullVariant::ALL {
                let i = draw_list_index(p, c);
                assert!(i < DRAW_LISTS && seen.insert(i));
                assert_eq!(i / CullVariant::COUNT, p.index());
            }
        }
    }

    #[test]
    fn culling_splits_single_and_double_sided_instances() {
        let (m, s) = meshes();
        let mut set = InstanceSet::default();
        let ds = |z, double_sided, mirror: bool| {
            let scale = if mirror { Vec3::new(-1.0, 1.0, 1.0) } else { Vec3::ONE };
            SceneInstance { double_sided, ..SceneInstance::new(MeshId(0), Mat4::from_translation(Vec3::new(0.0, 0.0, z)) * Mat4::from_scale(scale)) }
        };
        // Slots: 0 einseitig, 1 doppelseitig, 2 einseitig gespiegelt, 3 doppelseitig gespiegelt
        set.set(&[ds(-10.0, false, false), ds(-11.0, true, false), ds(-12.0, false, true), ds(-13.0, true, true)], &s);
        let (mut vis, mut draws) = (Vec::new(), Default::default());
        set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        let count = |draws: &[Vec<DrawCommand>; SCENE_DRAW_LISTS], d, mi| {
            draws[draw_list_index(MaterialPass::Opaque, CullVariant { double_sided: d, mirrored: mi })].iter().map(|c| c.instance_count).sum::<u32>()
        };
        assert_eq!([count(&draws, false, false), count(&draws, true, false), count(&draws, false, true), count(&draws, true, true)], [1, 1, 1, 1]);
        assert_eq!(vis, vec![0, 2, 1, 3], "Listen: einseitig, einseitig gespiegelt, doppelseitig, doppelseitig gespiegelt");
        // doubleSided live umschalten: Update des Slots genügt (kein Neuaufbau)
        set.dirty_all = false;
        assert!(set.update(&[0], &[ds(-10.0, true, false)], &s, &Default::default()));
        set.cull(&m, &[], &frustum(), Vec3::ZERO, true, &mut vis, &mut draws);
        assert_eq!(count(&draws, true, false), 2);
        assert_eq!(count(&draws, false, false), 0);
    }
}

