//! Projektions-/Kamera-Mathematik und GPU-Datenlayouts.
//!
//! Konventionen (wie GIANTS/i3d): rechtshändig, **Y oben**, Kamera blickt entlang -Z.
//! Tiefe: **Reverse-Z** mit unendlicher Far-Plane (Near → 1.0, Unendlich → 0.0), Depth32Float,
//! Vergleich `Greater`. Damit bleibt die Tiefenauflösung über eine 4-km-Map stabil.

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec3, Vec4};

/// Perspektivische Projektion mit Reverse-Z und unendlicher Far-Plane (wgpu-Clipspace, z ∈ [0, 1]).
pub fn perspective_reverse_z(fov_y_radians: f32, aspect: f32, z_near: f32) -> Mat4 {
    Mat4::perspective_infinite_reverse_rh(fov_y_radians, aspect.max(1e-6), z_near)
}

/// Die 8 Ecken eines Quaders.
pub(crate) fn box_corners(a: Vec3, b: Vec3) -> [Vec3; 8] {
    std::array::from_fn(|i| Vec3::select(glam::BVec3::new(i & 1 != 0, i & 2 != 0, i & 4 != 0), b, a))
}

/// Kameradaten, die der Renderer pro Frame braucht (unabhängig von der UI).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CameraParams {
    pub view: Mat4,
    pub proj: Mat4,
    /// Kameraposition in Weltkoordinaten.
    pub position: Vec3,
}

impl CameraParams {
    pub fn view_proj(&self) -> Mat4 {
        self.proj * self.view
    }
}

impl Default for CameraParams {
    fn default() -> Self {
        Self {
            view: Mat4::look_at_rh(Vec3::new(0.0, 10.0, 20.0), Vec3::ZERO, Vec3::Y),
            proj: perspective_reverse_z(60f32.to_radians(), 16.0 / 9.0, 0.1),
            position: Vec3::new(0.0, 10.0, 20.0),
        }
    }
}

/// Uniform-Block der Kamera; Layout identisch zu `struct Camera` in den WGSL-Shadern.
/// glam-Matrizen sind spaltenweise (column-major) gespeichert, genau wie WGSL `mat4x4<f32>`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct CameraUniform {
    pub view_proj: [[f32; 4]; 4],
    pub view: [[f32; 4]; 4],
    pub inv_view_proj: [[f32; 4]; 4],
    /// xyz = Kameraposition, w = Near-Distanz (Reverse-Z-Perspektive).
    pub position: [f32; 4],
    /// xyz = Richtung *zur* Sonne (normalisiert), w = Sonnenintensität.
    pub sun_dir: [f32; 4],
    /// Material-Optionen: x = Vorzeichen des Normal-Map-Grünkanals bezogen auf dP/dv (−1 = OpenGL/„Y+“,
    /// +1 = DirectX/„Y−“), y = Texturen an (1/0), z = Normal Maps an (1/0), w = Umgebungslicht-Faktor.
    pub material_options: [f32; 4],
    /// Sonnenfarbe (linear), w = Zeit für die Wasseranimation in Sekunden.
    pub sun_color: [f32; 4],
    /// Position der Hauptkamera (für LOD/Ausblenden). w = prozeduraler Himmel für das aktuelle Bild aktiv.
    pub view_pos: [f32; 4],
    /// Horizontfarbe (linear, rgb), w = Tageslichtanteil.
    pub sky: [f32; 4],
    /// Auswahlfarbe (linear, rgb), w = 1: ausgewählte Meshes einfärben (0: nur Drahtgitter darüber).
    pub selection: [f32; 4],
    pub weather: [f32; 4],
    /// x = Debug-Ansicht ([`crate::DebugView`] als Zahl, 0 = Standard), y = weiche Schatten (1/0), zw = Viewport in Pixeln.
    pub debug: [f32; 4],
    /// Umgebungsvorschau, neutral ohne sie.
    pub day: crate::day::DayUniform,
}

impl CameraUniform {
    pub fn new(cam: &CameraParams, sun_dir: Vec3, sun_intensity: f32) -> Self {
        let vp = cam.view_proj();
        let mut uniform = Self {
            view_proj: vp.to_cols_array_2d(),
            view: cam.view.to_cols_array_2d(),
            inv_view_proj: vp.inverse().to_cols_array_2d(),
            position: cam.position.extend(cam.proj.w_axis.z).to_array(),
            sun_dir: sun_dir.normalize_or(Vec3::Y).extend(sun_intensity).to_array(),
            material_options: [-1.0, 1.0, 1.0, 1.0],
            sun_color: [1.0, 0.96, 0.9, 1.0],
            view_pos: cam.position.extend(1.0).to_array(),
            sky: [0.0; 4],
            weather: [0.0; 4],
            debug: [0.0, 1.0, 0.0, 0.0],
            day: Default::default(),
            selection: [1.0, 0.45, 0.05, 1.0],
        };
        uniform.set_sky(true, uniform.sun_dir[1]);
        uniform
    }

    /// `elevation`: Höhe der Sonne (y ihrer Richtung).
    pub fn set_sky(&mut self, enabled: bool, elevation: f32) {
        self.view_pos[3] = if enabled { 1.0 } else { 0.0 };
        if !enabled {
            self.sky = [0.047, 0.049, 0.056, 1.0];
            return;
        }
        let smooth = |lo: f32, hi: f32| {
            let t = ((elevation - lo) / (hi - lo)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let daylight = smooth(-0.15, 0.13);
        let twilight = smooth(-0.15, -0.02) * (1.0 - smooth(0.02, 0.36));
        let tint = Vec3::from_slice(&self.sun_color[..3]).clamp(Vec3::splat(0.05), Vec3::ONE);
        let horizon = Vec3::new(0.016, 0.025, 0.051)
            .lerp(Vec3::new(0.493, 0.72, 0.987), daylight)
            .lerp(Vec3::new(0.64, 0.267, 0.147) * tint, twilight * 0.75);
        self.sky = horizon.extend(daylight).to_array();
    }
}

/// Instanzdaten im GPU-Storage-Buffer; Layout identisch zu `struct Instance` in WGSL (192 Byte).
///
/// Erweiterungspunkt für GPU-driven Rendering: Bounding-Sphere, Mesh-/LOD-Index und Flags kommen
/// später hier hinzu, damit ein Compute-Shader pro Instanz cullen kann.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Instance {
    pub model: [[f32; 4]; 4],
    /// Linearer RGB-Grundfarbwert (ohne Material), a > 1,5 = ausgewählt.
    pub color: [f32; 4],
    /// x = Material-Index (0 = Standardmaterial), y = Impostor (1, nur informativ – der Shader nutzt die
    /// Material-Familie), zw reserviert.
    pub params: [u32; 4],
    pub overrides: [[f32; 4]; 6],
}

impl Instance {
    pub fn new(model: Mat4, color: Vec4) -> Self {
        Self { model: model.to_cols_array_2d(), color: color.to_array(), params: [0; 4], overrides: Default::default() }
    }
}

/// Vertex-Layout des Geometrie-Arenapuffers (interleaved, 72 Byte).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub struct Vertex {
    pub position: [f32; 3],
    pub normal: [f32; 3],
    /// Textur-Koordinate in wgpu-Konvention (`v = 0` = erste Texturzeile), siehe [`crate::geometry::gpu_uv`].
    pub uv: [f32; 2],
    /// Tangente (xyz = dP/du) und Vorzeichen w der Bitangente: `w · cross(N, T)` = dP/dv bezogen auf `uv`
    /// (Sampling-Koordinaten, siehe [`crate::geometry::gpu_tangent`]). `w = 0`: keine Tangente vorhanden →
    /// Shader rechnet über Bildschirm-Ableitungen.
    pub tangent: [f32; 4],
    pub uv1: [f32; 2],
    pub generic: f32,
    pub color: [u8; 4],
    /// UV2 und UV3 (GPU-Konvention wie `uv`) als f16, für Shader mit `texCoords2/3` (vehicleShader `normalUV3` usw.).
    pub uv23: [u16; 4],
}

impl Vertex {
    pub const ATTRIBUTES: [wgpu::VertexAttribute; 8] = wgpu::vertex_attr_array![
        0 => Float32x3, 1 => Float32x3, 2 => Float32x2, 3 => Float32x4,
        4 => Float32x2, 5 => Float32, 6 => Unorm8x4, 7 => Float16x4
    ];
}

/// f32 → IEEE-754-Halbgenauigkeit (gerundet; Überlauf → ±∞, sehr kleine Werte → 0).
pub fn f16_bits(x: f32) -> u16 {
    let b = x.to_bits();
    let sign = ((b >> 16) & 0x8000) as u16;
    let exp = ((b >> 23) & 0xff) as i32;
    let man = b & 0x7f_ffff;
    if exp == 0xff {
        return sign | 0x7c00 | if man != 0 { 0x200 } else { 0 };
    }
    let e = exp - 127 + 15;
    if e >= 0x1f {
        return sign | 0x7c00;
    }
    if e <= 0 {
        if e < -10 {
            return sign;
        }
        let m = (man | 0x80_0000) >> (1 - e);
        return sign | ((m + 0x1000) >> 13) as u16;
    }
    let half = sign as u32 | ((e as u32) << 10) | (man >> 13);
    // Rundung zur nächsten Zahl (Übertrag in den Exponenten ist korrekt)
    (half + ((man >> 12) & 1)) as u16
}

/// Ein indizierter Instanz-Draw. Layout identisch zu `wgpu::util::DrawIndexedIndirectArgs`,
/// damit dieselbe Liste später 1:1 in einen Indirect-Buffer geschrieben (bzw. von einem
/// Culling-Compute-Shader erzeugt) werden kann.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Pod, Zeroable)]
pub struct DrawCommand {
    pub index_count: u32,
    pub instance_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub first_instance: u32,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn project(m: Mat4, p: Vec3) -> Vec3 {
        let c = m * p.extend(1.0);
        c.truncate() / c.w
    }

    #[test]
    fn reverse_z_maps_near_to_one_and_far_towards_zero() {
        let p = perspective_reverse_z(60f32.to_radians(), 1.5, 0.1);
        // Kamera blickt entlang -Z.
        let near = project(p, Vec3::new(0.0, 0.0, -0.1));
        assert!((near.z - 1.0).abs() < 1e-5, "near z = {}", near.z);
        let far = project(p, Vec3::new(0.0, 0.0, -4000.0));
        assert!(far.z > 0.0 && far.z < 1e-4, "far z = {}", far.z);
        // Monoton fallend: weiter weg = kleinere Tiefe.
        let mid = project(p, Vec3::new(0.0, 0.0, -10.0));
        assert!(mid.z < near.z && mid.z > far.z);
    }

    #[test]
    fn reverse_z_keeps_precision_at_map_scale() {
        // Zwei Punkte 1 cm auseinander in 4 km Entfernung müssen in f32 noch unterscheidbar sein.
        let p = perspective_reverse_z(60f32.to_radians(), 1.0, 0.1);
        let a = project(p, Vec3::new(0.0, 0.0, -4000.0)).z;
        let b = project(p, Vec3::new(0.0, 0.0, -4000.01)).z;
        assert!(a > b, "a = {a}, b = {b}");
    }

    #[test]
    fn matrix_layout_is_column_major_like_wgsl() {
        let m = Mat4::from_translation(Vec3::new(1.0, 2.0, 3.0));
        let cols = m.to_cols_array_2d();
        // Translation steht in der 4. Spalte – in WGSL ist das m[3].
        assert_eq!(cols[3], [1.0, 2.0, 3.0, 1.0]);
        let inst = Instance::new(m, Vec4::ONE);
        let floats: &[f32] = bytemuck::cast_slice(std::slice::from_ref(&inst));
        assert_eq!(&floats[12..16], &[1.0, 2.0, 3.0, 1.0]);
    }

    #[test]
    fn half_floats() {
        let cases = [(1.0, 0x3c00), (0.5, 0x3800), (-2.0, 0xc000), (0.25, 0x3400), (65504.0, 0x7bff), (1e6, 0x7c00), (1e-9, 0), (0.0, 0)];
        for (x, bits) in cases {
            assert_eq!(f16_bits(x), bits, "{x}");
        }
        // UV in Kachel 7 (Lichter): 7,5 exakt
        assert_eq!(f16_bits(7.5), 0x4780);
    }

    #[test]
    fn gpu_struct_sizes_match_wgsl() {
        assert_eq!(std::mem::size_of::<Instance>(), 192);
        assert_eq!(std::mem::size_of::<Instance>() % 16, 0);
        assert_eq!(std::mem::size_of::<Vertex>(), 72);
        assert_eq!(std::mem::size_of::<CameraUniform>(), 3 * 64 + 16 * 16);
        assert_eq!(std::mem::size_of::<DrawCommand>(), 20);
    }

    #[test]
    fn camera_uniform_inverse_roundtrips() {
        let cam = CameraParams::default();
        let u = CameraUniform::new(&cam, Vec3::new(0.3, 1.0, 0.2), 3.0);
        let vp = Mat4::from_cols_array_2d(&u.view_proj);
        let inv = Mat4::from_cols_array_2d(&u.inv_view_proj);
        assert!((vp * inv).abs_diff_eq(Mat4::IDENTITY, 1e-3));
        assert!((Vec3::from_slice(&u.sun_dir[..3]).length() - 1.0).abs() < 1e-5);
        assert_eq!(u.sun_dir[3], 3.0);
    }

    #[test]
    fn sky_responds_to_sun_elevation() {
        let camera = CameraParams::default();
        let day = CameraUniform::new(&camera, Vec3::Y, 1.0);
        let dusk = CameraUniform::new(&camera, Vec3::X, 1.0);
        let night = CameraUniform::new(&camera, Vec3::NEG_Y, 1.0);
        assert_eq!(day.sky[3], 1.0);
        assert_eq!(night.sky[3], 0.0);
        assert!(day.sky[2] > day.sky[0]);
        assert!(dusk.sky[0] > dusk.sky[2]);
        assert!(day.sky[2] > night.sky[2]);
    }
}
