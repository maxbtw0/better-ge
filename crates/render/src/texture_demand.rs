//! Texturbedarf für das Streaming: Wie viele Texel pro UV-Einheit braucht jedes Material von der aktuellen Kamera
//! aus? Aus Entfernung, UV-Dichte des Meshes und Bildschirmauflösung; Ziel ist ein Texel pro Pixel (wie im GE).
//!
//! Die Blickrichtung zählt absichtlich nicht: Umsehen soll nichts nachladen müssen. Der Durchlauf über alle
//! Instanzen verteilt sich auf mehrere Frames ([`INSTANCES_PER_FRAME`]).

use glam::{Mat4, Vec3, Vec4};

use crate::culling::{within_view_distance, LodRange};

/// Instanzen pro Frame (mapUS: ~720k Instanzen → 8 Frames zu je unter 1 ms).
pub const INSTANCES_PER_FRAME: usize = 96 * 1024;
/// Kleinste angenommene Entfernung zur Oberfläche (m).
const MIN_DISTANCE: f32 = 0.3;
/// Ab dieser Kamerabewegung (m) neu rechnen.
const MOVE_THRESHOLD: f32 = 0.25;

/// Kamera aus Sicht des Texturbedarfs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DemandView {
    pub eye: Vec3,
    /// Pixel pro Meter in 1 m Entfernung (orthografisch: überall).
    pub focal: f32,
    pub orthographic: bool,
    pub use_view_distance: bool,
}

impl DemandView {
    pub fn new(proj: &Mat4, eye: Vec3, viewport_height: u32, use_view_distance: bool) -> Self {
        Self { eye, focal: proj.y_axis.y.abs() * viewport_height as f32 * 0.5, orthographic: proj.w_axis.w == 1.0, use_view_distance }
    }

    fn differs(&self, o: &Self) -> bool {
        self.eye.distance_squared(o.eye) > MOVE_THRESHOLD * MOVE_THRESHOLD
            || (self.focal - o.focal).abs() > 0.02 * o.focal
            || self.orthographic != o.orthographic
            || self.use_view_distance != o.use_view_distance
    }

    /// Texel pro UV-Einheit für eine Oberfläche in `distance` m mit `density` UV-Einheiten pro Meter.
    pub fn texels(&self, distance: f32, density: f32) -> f32 {
        let per_meter = if self.orthographic { self.focal } else { self.focal / distance.max(MIN_DISTANCE) };
        per_meter / density
    }

    /// Bedarf einer Instanz; 0, wenn sie von hier nicht gezeichnet wird. `local_radius`/`local_density` gehören
    /// zum Mesh, `sphere` ist die Kugel in Weltkoordinaten.
    pub fn instance(&self, sphere: Vec4, clip_distance: f32, lod: Option<&LodRange>, local_radius: f32, local_density: f32) -> f32 {
        let clip = if self.use_view_distance { clip_distance } else { f32::INFINITY };
        if !within_view_distance(sphere, clip, lod, self.eye) {
            return 0.0;
        }
        let scale = if local_radius > 0.0 { sphere.w / local_radius } else { 1.0 };
        // Ohne brauchbare UVs: Textur einmal über das ganze Objekt.
        let density = if local_density > 1e-6 { local_density / scale.max(1e-6) } else { 1.0 / (2.0 * sphere.w).max(0.1) };
        self.texels(sphere.truncate().distance(self.eye) - sphere.w, density)
    }
}

/// Laufender, über Frames verteilter Durchlauf.
#[derive(Default)]
pub(crate) struct DemandScan {
    last: Option<DemandView>,
    dirty: bool,
    /// Nächste Instanz und Zwischenstand.
    running: Option<(usize, Vec<f32>)>,
    ready: Option<Vec<f32>>,
}

impl DemandScan {
    pub fn invalidate(&mut self) {
        self.dirty = true;
    }

    /// Ein Schritt. `visit(view, Bereich, Bedarf)` trägt Instanzen ein, `finish` ergänzt den Rest (Foliage).
    /// Rückgabe: weiterer Frame nötig (Durchlauf läuft oder Ergebnis wartet auf Abholung).
    pub fn step(
        &mut self,
        view: DemandView,
        instances: usize,
        materials: usize,
        visit: impl FnOnce(&DemandView, std::ops::Range<usize>, &mut [f32]),
        finish: impl FnOnce(&DemandView, &mut [f32]),
    ) -> bool {
        if self.running.is_none() && (self.dirty || self.last.is_none_or(|l| view.differs(&l))) {
            self.dirty = false;
            self.last = Some(view);
            self.running = Some((0, vec![0.0; materials]));
        }
        if let (Some((pos, need)), Some(view)) = (&mut self.running, self.last) {
            let end = (*pos + INSTANCES_PER_FRAME).min(instances);
            visit(&view, (*pos).min(end)..end, need);
            *pos = end;
            if end == instances {
                finish(&view, need);
                self.ready = self.running.take().map(|(_, n)| n);
            }
        }
        self.running.is_some() || self.ready.is_some()
    }

    pub fn take(&mut self) -> Option<Vec<f32>> {
        self.ready.take()
    }
}

/// Mittlere UV-Dichte (UV-Einheiten pro Meter) eines Indexbereichs: √(UV-Fläche / Fläche); 0 ohne UVs.
pub fn uv_density(positions: &[[f32; 3]], uvs: Option<&[[f32; 2]]>, indices: impl Iterator<Item = [usize; 3]>) -> f32 {
    let Some(uvs) = uvs else { return 0.0 };
    let (mut area, mut uv_area) = (0.0f64, 0.0f64);
    for t in indices {
        let [a, b, c] = t.map(|i| Vec3::from(positions[i]));
        let [p, q, r] = t.map(|i| glam::Vec2::from(uvs[i]));
        area += (b - a).cross(c - a).length() as f64;
        uv_area += (q - p).perp_dot(r - p).abs() as f64;
    }
    if area > 0.0 { (uv_area / area).sqrt() as f32 } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn view(eye: Vec3) -> DemandView {
        DemandView { eye, focal: 1000.0, orthographic: false, use_view_distance: true }
    }

    #[test]
    fn density_is_uv_units_per_meter() {
        // 2 m × 2 m Quad, Textur viermal gekachelt (zweimal je Achse) → 1 UV-Einheit pro Meter
        let p = [[0.0, 0.0, 0.0], [2.0, 0.0, 0.0], [0.0, 0.0, 2.0], [2.0, 0.0, 2.0]];
        let uv = [[0.0, 0.0], [2.0, 0.0], [0.0, 2.0], [2.0, 2.0]];
        let d = uv_density(&p, Some(&uv), [[0, 1, 2], [2, 1, 3]].into_iter());
        assert!((d - 1.0).abs() < 1e-5, "{d}");
        assert_eq!(uv_density(&p, None, [[0, 1, 2]].into_iter()), 0.0);
    }

    #[test]
    fn need_falls_with_distance_and_grows_with_scale() {
        let v = view(Vec3::ZERO);
        let at = |z: f32, r: f32| v.instance(Vec4::new(0.0, 0.0, z, r), f32::INFINITY, None, 1.0, 0.5);
        // 1 m Kugel, Oberfläche in 10 m: 1000 / 10 / 0,5
        assert!((at(11.0, 1.0) - 200.0).abs() < 0.1);
        assert!((at(21.0, 1.0) - 100.0).abs() < 0.1, "doppelte Entfernung, halber Bedarf");
        // doppelt skaliert: halbe Dichte, doppelter Bedarf
        assert!((at(12.0, 2.0) - 400.0).abs() < 0.1);
        assert!(at(0.0, 5.0).is_finite(), "Kamera im Objekt");
    }

    #[test]
    fn instances_out_of_range_need_nothing() {
        let v = view(Vec3::ZERO);
        let s = Vec4::new(0.0, 0.0, 100.0, 1.0);
        assert_eq!(v.instance(s, 50.0, None, 1.0, 1.0), 0.0, "clipDistance");
        let lod = LodRange { center: s.truncate(), min: 0.0, max: 80.0 };
        assert_eq!(v.instance(s, f32::INFINITY, Some(&lod), 1.0, 1.0), 0.0, "anderes LOD aktiv");
        assert!(DemandView { use_view_distance: false, ..v }.instance(s, 50.0, None, 1.0, 1.0) > 0.0);
    }

    #[test]
    fn scan_spreads_over_frames_and_restarts_after_changes() {
        let mut s = DemandScan::default();
        let n = INSTANCES_PER_FRAME * 2 + 5;
        let mut seen = 0;
        let mut step = |s: &mut DemandScan, eye: Vec3| s.step(view(eye), n, 1, |_, r, need| { seen += r.len(); need[0] = 7.0; }, |_, _| {});
        assert!(step(&mut s, Vec3::ZERO));
        assert!(s.take().is_none());
        assert!(step(&mut s, Vec3::ZERO) && step(&mut s, Vec3::ZERO));
        assert_eq!(s.take(), Some(vec![7.0]));
        assert!(!step(&mut s, Vec3::X * 0.1), "Ruhe ohne nennenswerte Bewegung");
        assert!(step(&mut s, Vec3::X * 5.0), "Bewegung startet neu");
        for _ in 0..3 { step(&mut s, Vec3::X * 5.0); }
        s.take();
        s.invalidate();
        assert!(step(&mut s, Vec3::X * 5.0), "geänderte Szene startet neu");
        assert_eq!(seen, n * 2 + INSTANCES_PER_FRAME);
    }
}
