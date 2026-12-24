//! Icons (Shop-Bild, Mod-Icon): Blick, Ausschnitt und Bildnachbearbeitung, ohne GPU (testbar). Gezeichnet wird in
//! [`crate::SceneRenderer::render_icon`].
//!
//! Alle Bilder sind bis zum Schluss linear und mit Alpha vormultipliziert. Nur so bleiben beim Verkleinern die Ränder
//! sauber: Durchsichtige Pixel haben keine Farbe, die sich als dunkler Saum einmischen könnte.

use glam::{Mat4, Vec2, Vec3};

use crate::{perspective_reverse_z, CameraParams};

/// Kamera, Licht und Lage im Bild.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct IconView {
    /// Winkel der Kamera um die Hochachse (rad): 0 = Blick von +Z (vor dem Fahrzeug), 90° = von +X.
    pub yaw: f32,
    /// Höhe der Kamera über dem Objekt (rad).
    pub elevation: f32,
    /// Öffnungswinkel, unter dem das ganze Objekt erscheint (rad); kleiner = weniger Perspektive.
    pub fov: f32,
    /// Lichtrichtung relativ zur Kamera (rad): positiv = von rechts. Dreht sich mit, damit die sichtbare Seite hell bleibt.
    pub light_yaw: f32,
    pub light_elevation: f32,
    pub sun_intensity: f32,
    pub ambient: f32,
    /// Deckkraft des Schattens am Boden; `None` = ganz ohne Schatten (auch auf dem Objekt).
    pub shadow: Option<f32>,
    /// Welthöhe des Bodens, `None` = tiefster sichtbarer Punkt.
    pub ground: Option<f32>,
    /// Freier Rand links, rechts und oben (Anteil der Bildbreite).
    pub margin: f32,
    /// In der Höhe zentrieren, sonst steht das Objekt am unteren Bildrand.
    pub center: bool,
    /// Verschiebung im Bild (Anteil der Bildbreite, rechts und oben positiv).
    pub offset: Vec2,
}

impl Default for IconView {
    fn default() -> Self {
        Self {
            yaw: 46f32.to_radians(),
            elevation: 4f32.to_radians(),
            fov: 30f32.to_radians(),
            light_yaw: 22f32.to_radians(),
            light_elevation: 35f32.to_radians(),
            sun_intensity: 1.2,
            ambient: 1.2,
            shadow: Some(0.2),
            ground: Some(0.0),
            margin: 0.07,
            center: false,
            offset: Vec2::ZERO,
        }
    }
}

/// Richtung mit Winkel um die Hochachse und Höhe über dem Horizont.
fn direction(yaw: f32, elevation: f32) -> Vec3 {
    Vec3::new(yaw.sin() * elevation.cos(), elevation.sin(), yaw.cos() * elevation.cos())
}

/// Rechteck im Bild (Clip-Koordinaten, −1…1 = ganzes Bild).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Window {
    pub min: Vec2,
    pub max: Vec2,
}

impl Window {
    /// Matrix, die genau dieses Rechteck bildfüllend macht. Die Perspektive bleibt gleich, anders als beim Drehen oder
    /// Verschieben der Kamera.
    pub fn crop(&self) -> Mat4 {
        let scale = 2.0 / (self.max - self.min);
        let shift = -(self.max + self.min) / (self.max - self.min);
        let mut m = Mat4::from_scale(Vec3::new(scale.x, scale.y, 1.0));
        m.w_axis.x = shift.x;
        m.w_axis.y = shift.y;
        m
    }

    /// Rechteck, das im Bild von `self` bei `inner` (Clip-Koordinaten dort) liegt.
    fn inner(&self, inner: Window) -> Window {
        let map = |p: Vec2| self.min + (p + 1.0) * 0.5 * (self.max - self.min);
        Window { min: map(inner.min), max: map(inner.max) }
    }
}

/// Kamera, die alle Punkte erfasst; der Ausschnitt folgt danach aus dem gezeichneten Bild.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Framing {
    pub view: Mat4,
    pub proj: Mat4,
    pub position: Vec3,
    /// Richtung zur Sonne (Welt).
    pub sun: Vec3,
    /// Abstand des fernsten Punkts entlang der Blickrichtung.
    pub far: f32,
}

impl Framing {
    /// `points`: Ecken der Hüllquader aller sichtbaren Teile, `ground` = Bodenhöhe des Schattens.
    pub fn new(v: &IconView, points: &[Vec3], ground: f32) -> Framing {
        let (lo, hi) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(l, h), &p| (l.min(p), h.max(p)));
        let center = (lo + hi) * 0.5;
        let radius = ((hi - lo).length() * 0.5).max(1e-3);
        let distance = radius / (v.fov.clamp(0.02, 2.5) * 0.5).sin();
        let toward = direction(v.yaw, v.elevation);
        let position = center + toward * distance;
        let view = Mat4::look_to_rh(position, -toward, Vec3::Y);
        let sun = direction(v.yaw + v.light_yaw, v.light_elevation.max(0.02));
        let nearest = (distance - radius).max(distance * 0.02);
        let (mut near, mut far, mut tan) = (nearest, distance + radius, 0.0f32);
        let mut cover = |p: Vec3, shadow: bool| {
            let c = view.transform_point3(p);
            // Schatten, die bis hinter die Kamera reichen, sind nicht zu fassen
            if -c.z < nearest * 0.5 && shadow {
                return;
            }
            near = near.min(-c.z);
            far = far.max(-c.z);
            tan = tan.max(c.x.abs().max(c.y.abs()) / (-c.z).max(1e-4));
        };
        for &p in points {
            cover(p, false);
            if v.shadow.is_some() && p.y > ground {
                cover(p - sun * ((p.y - ground) / sun.y), true);
            }
        }
        let fov = 2.0 * (tan * 1.03).atan();
        let near = near * 0.9;
        Framing { view, proj: perspective_reverse_z(fov, 1.0, near), position, sun, far: far * 1.05 }
    }

    pub fn camera(&self, w: &Window) -> CameraParams {
        CameraParams { view: self.view, proj: w.crop() * self.proj, position: self.position }
    }
}

/// Blick waagerecht von der Seite ohne Perspektive, um den tiefsten sichtbaren Punkt zu messen. Zurück kommen Kamera
/// und Welthöhe der unteren und oberen Bildkante.
pub(crate) fn side_view(points: &[Vec3], yaw: f32) -> (CameraParams, [f32; 2]) {
    let (lo, hi) = points.iter().fold((Vec3::INFINITY, Vec3::NEG_INFINITY), |(l, h), &p| (l.min(p), h.max(p)));
    let center = (lo + hi) * 0.5;
    let radius = ((hi - lo).length() * 0.5).max(1e-3) * 1.02;
    let toward = direction(yaw, 0.0);
    let position = center + toward * radius * 2.0;
    let half = (hi.y - lo.y) * 0.51 + 1e-3;
    let proj = Mat4::orthographic_rh(-radius, radius, -half, half, radius * 4.0, radius * 0.5);
    (CameraParams { view: Mat4::look_to_rh(position, -toward, Vec3::Y), proj, position }, [center.y - half, center.y + half])
}

/// Quadratisches Bild, linear und mit Alpha vormultipliziert.
#[derive(Clone, Debug, PartialEq)]
pub struct IconImage {
    pub size: usize,
    pub pixels: Vec<[f32; 4]>,
}

/// Unter dieser Deckkraft gilt ein Pixel als leer.
const EMPTY: f32 = 4.0 / 255.0;

impl IconImage {
    /// Umriss alles Sichtbaren in Pixeln `[x0, y0, x1, y1]` (Ende ausgeschlossen), `None` bei leerem Bild.
    pub fn bounds(&self) -> Option<[usize; 4]> {
        let mut b = [usize::MAX, usize::MAX, 0, 0];
        for (y, row) in self.pixels.chunks_exact(self.size).enumerate() {
            for (x, _) in row.iter().enumerate().filter(|(_, p)| p[3] > EMPTY) {
                b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
            }
        }
        (b[2] > 0).then_some(b)
    }

    /// Umriss in Clip-Koordinaten (y nach oben), auf Bruchteile eines Pixels genau: Die äußerste Zeile zählt nur so weit,
    /// wie sie gegenüber der nächsten gedeckt ist. Auf ganze Pixel gerundet spränge das Bild bei kleinsten Änderungen.
    fn window(&self) -> Option<Window> {
        let b = self.bounds()?;
        let column = |x: usize| (b[1]..b[3]).map(|y| self.pixels[y * self.size + x][3]).fold(0.0, f32::max);
        let row = |y: usize| self.pixels[y * self.size + b[0]..y * self.size + b[2]].iter().map(|p| p[3]).fold(0.0, f32::max);
        let free = |outer: f32, inner: f32| if inner > EMPTY { 1.0 - (outer / inner).min(1.0) } else { 0.0 };
        let (wide, high) = (b[2] - b[0] > 1, b[3] - b[1] > 1);
        let b = [
            b[0] as f32 + if wide { free(column(b[0]), column(b[0] + 1)) } else { 0.0 },
            b[1] as f32 + if high { free(row(b[1]), row(b[1] + 1)) } else { 0.0 },
            b[2] as f32 - if wide { free(column(b[2] - 1), column(b[2] - 2)) } else { 0.0 },
            b[3] as f32 - if high { free(row(b[3] - 1), row(b[3] - 2)) } else { 0.0 },
        ];
        let b = b.map(|v| v / self.size as f32 * 2.0 - 1.0);
        Some(Window { min: Vec2::new(b[0], -b[3]), max: Vec2::new(b[2], -b[1]) })
    }

    /// Verkleinert (oder vergrößert) auf `size`: Mittel über die Fläche jedes Zielpixels.
    pub fn resize(&self, size: usize) -> IconImage {
        let size = size.max(1);
        if size == self.size {
            return self.clone();
        }
        let ratio = self.size as f32 / size as f32;
        // Anteile der Quellpixel je Zielpixel, in beiden Richtungen gleich
        let spans: Vec<Vec<(usize, f32)>> = (0..size)
            .map(|i| {
                let (a, b) = (i as f32 * ratio, (i + 1) as f32 * ratio);
                let end = (b.ceil() as usize).min(self.size);
                (a.floor() as usize..end).map(|s| (s, ((s + 1) as f32).min(b) - (s as f32).max(a))).filter(|s| s.1 > 1e-5).collect()
            })
            .collect();
        let mut pixels = Vec::with_capacity(size * size);
        for rows in &spans {
            for cols in &spans {
                let (mut sum, mut area) = ([0.0f32; 4], 0.0);
                for &(y, wy) in rows {
                    for &(x, wx) in cols {
                        let (p, w) = (&self.pixels[y * self.size + x], wx * wy);
                        (0..4).for_each(|c| sum[c] += p[c] * w);
                        area += w;
                    }
                }
                pixels.push(sum.map(|v| v / area));
            }
        }
        IconImage { size, pixels }
    }

    /// Setzt das Bild vor einen Hintergrund (gleiche Größe).
    pub fn over(mut self, background: &IconImage) -> IconImage {
        assert_eq!(self.size, background.size);
        for (p, b) in self.pixels.iter_mut().zip(&background.pixels) {
            let rest = 1.0 - p[3];
            (0..4).for_each(|c| p[c] += b[c] * rest);
        }
        self
    }

    /// Einfarbiger Hintergrund (sRGB), zur Mitte hin etwas heller.
    pub fn backdrop(size: usize, color: [u8; 3]) -> IconImage {
        let linear = color.map(|c| to_linear(c as f32 / 255.0));
        let pixels = (0..size * size)
            .map(|i| {
                let at = |v: usize| (v as f32 + 0.5) / size as f32 * 2.0 - 1.0;
                let r = at(i % size).hypot(at(i / size)) / std::f32::consts::SQRT_2;
                let light = 1.35 - 0.75 * r * r * (3.0 - 2.0 * r);
                let [r, g, b] = linear.map(|c| (c * light).min(1.0));
                [r, g, b, 1.0]
            })
            .collect();
        IconImage { size, pixels }
    }

    /// RGBA8 (sRGB, Alpha getrennt) als lineares Bild. Nicht quadratische Bilder werden gestaucht.
    pub fn from_rgba8(width: usize, height: usize, rgba: &[u8]) -> IconImage {
        let size = width.max(height).max(1);
        let pixels = (0..size * size)
            .map(|i| {
                let (x, y) = (i % size * width / size, i / size * height / size);
                let p = &rgba[(y * width + x) * 4..][..4];
                let a = p[3] as f32 / 255.0;
                let c = |v: u8| to_linear(v as f32 / 255.0) * a;
                [c(p[0]), c(p[1]), c(p[2]), a]
            })
            .collect();
        IconImage { size, pixels }
    }

    /// RGBA8 (sRGB, Alpha getrennt). Leere Pixel neben sichtbaren bekommen deren Farbe (Alpha 0), damit die Filterung im
    /// Spiel keinen dunklen Saum einmischt; alle übrigen sind durchsichtiges Schwarz wie im Basegame.
    pub fn to_rgba8(&self) -> Vec<u8> {
        let n = self.size;
        let mut out: Vec<u8> = self
            .pixels
            .iter()
            .flat_map(|p| {
                let a = (p[3].clamp(0.0, 1.0) * 255.0).round();
                if a == 0.0 {
                    return [0; 4];
                }
                let c = |v: f32| (to_srgb((v / p[3]).clamp(0.0, 1.0)) * 255.0).round() as u8;
                [c(p[0]), c(p[1]), c(p[2]), a as u8]
            })
            .collect();
        for _ in 0..2 {
            let before = out.clone();
            let filled = |i: usize| before[i * 4 + 3] > 0 || before[i * 4..i * 4 + 3] != [0; 3];
            for i in (0..n * n).filter(|&i| !filled(i)) {
                let (x, y) = (i % n, i / n);
                let (mut sum, mut count) = ([0u32; 3], 0);
                for (nx, ny) in [(x.wrapping_sub(1), y), (x + 1, y), (x, y.wrapping_sub(1)), (x, y + 1)] {
                    if nx < n && ny < n && filled(ny * n + nx) {
                        let q = &before[(ny * n + nx) * 4..];
                        (0..3).for_each(|c| sum[c] += q[c] as u32);
                        count += 1;
                    }
                }
                if count > 0 {
                    (0..3).for_each(|c| out[i * 4 + c] = (sum[c] / count) as u8);
                }
            }
        }
        out
    }
}

/// Quadratischer Ausschnitt um den sichtbaren Inhalt. `image` wurde mit dem Ausschnitt `shown` gezeichnet.
pub(crate) fn fit(v: &IconView, shown: &Window, image: &IconImage) -> Option<Window> {
    let c = shown.inner(image.window()?);
    let size = c.max - c.min;
    let margin = v.margin.clamp(0.0, 0.45);
    let free = 1.0 - 2.0 * margin;
    let side = (size.x / free).max(size.y / if v.center { free } else { 1.0 - margin }).max(1e-6);
    let x = (c.min.x + c.max.x - side) * 0.5;
    let y = if v.center { (c.min.y + c.max.y - side) * 0.5 } else { c.min.y };
    let min = Vec2::new(x, y) - v.offset * side;
    Some(Window { min, max: min + side })
}

impl Window {
    pub(crate) const FULL: Window = Window { min: Vec2::NEG_ONE, max: Vec2::ONE };

    /// Etwas größeres Rechteck mit gleicher Mitte.
    pub(crate) fn grow(&self, factor: f32) -> Window {
        let (mid, half) = ((self.min + self.max) * 0.5, (self.max - self.min) * 0.5 * factor);
        Window { min: mid - half, max: mid + half }
    }
}

fn to_linear(v: f32) -> f32 {
    if v <= 0.04045 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Shader zum Zusammensetzen: Farbkurve und Kontaktverschattung aus dem Viewport, dazu `icon.wgsl`.
pub(crate) fn compose_shader(msaa: bool) -> String {
    let code = concat!(include_str!("shaders/tonemap.wgsl"), include_str!("shaders/blit.wgsl"), include_str!("shaders/icon.wgsl"));
    // Im Viewport ist der Suchradius in Pixeln begrenzt. Hier muss er mit der Bildgröße wachsen, sonst sähe das
    // fertige Bild anders aus als die kleinere Vorschau.
    let code = code.replace("min(0.55 / meters, 84.0)", "min(0.55 / meters, size.y * 0.08)");
    if msaa { code } else { code.replace("texture_depth_multisampled_2d", "texture_depth_2d").replace("texture_multisampled_2d", "texture_2d") }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn image(size: usize, f: impl Fn(usize, usize) -> [f32; 4]) -> IconImage {
        IconImage { size, pixels: (0..size * size).map(|i| f(i % size, i / size)).collect() }
    }

    #[test]
    fn shrinking_keeps_edge_colors_clean() {
        // rote Fläche, Kante mitten durch die Zielpixel
        let src = image(64, |x, _| if x < 30 { [0.8, 0.0, 0.0, 1.0] } else { [0.0; 4] });
        let small = src.resize(16);
        let px = small.to_rgba8();
        let at = |x: usize| &px[(5 * 16 + x) * 4..][..4];
        assert_eq!(at(3)[3], 255);
        assert_eq!(at(7)[3], 128, "halb bedeckt");
        assert_eq!(at(7)[..3], at(3)[..3], "Rand hat die volle Farbe, keinen dunklen Saum");
        assert_eq!((at(8)[3], &at(8)[..3]), (0, &at(3)[..3]), "Farbe reicht unter den durchsichtigen Rand");
        assert_eq!(at(15), [0; 4]);
        // krummes Verhältnis: Flächenmittel bleibt erhalten
        let odd = src.resize(23);
        let mean = |i: &IconImage| i.pixels.iter().map(|p| p[3]).sum::<f32>() / i.pixels.len() as f32;
        assert!((mean(&odd) - mean(&src)).abs() < 1e-3);
    }

    #[test]
    fn averaging_happens_in_linear_light() {
        let src = image(2, |x, _| if x == 0 { [1.0, 1.0, 1.0, 1.0] } else { [0.0, 0.0, 0.0, 1.0] });
        assert_eq!(src.resize(1).to_rgba8(), [188, 188, 188, 255]);
    }

    #[test]
    fn backdrop_and_conversion_are_reversible() {
        let src: Vec<u8> = (0..16u32).flat_map(|i| [i as u8 * 16, 255 - i as u8, 7, 255]).collect();
        assert_eq!(IconImage::from_rgba8(4, 4, &src).to_rgba8(), src);
        let half = image(8, |_, _| [0.5, 0.5, 0.5, 0.5]);
        let out = half.over(&IconImage::backdrop(8, [20, 40, 60]));
        assert!(out.pixels.iter().all(|p| (p[3] - 1.0).abs() < 1e-6 && p[0] > 0.5));
        let b = IconImage::backdrop(64, [28, 42, 54]).to_rgba8();
        assert!(b[(32 * 64 + 32) * 4] > b[0], "Mitte heller als die Ecke");
    }

    /// Kleinste Verschiebungen dürfen das Icon nicht um ein ganzes Pixel springen lassen.
    #[test]
    fn outline_is_measured_in_fractions_of_a_pixel() {
        let covered = |lo: f32, hi: f32, k: usize| ((k + 1) as f32).min(hi) - (k as f32).max(lo);
        for (lo, hi) in [(10.0, 20.0), (10.25, 20.75), (9.9, 20.1)] {
            let c = |k| covered(lo, hi, k).max(0.0);
            let img = IconImage { size: 32, pixels: (0..32 * 32).map(|i| [0.0, 0.0, 0.0, 0.2 * c(i % 32) * c(i / 32)]).collect() };
            let w = img.window().unwrap();
            let px = |v: f32| (v + 1.0) * 16.0;
            assert!((px(w.min.x) - lo).abs() < 1e-3 && (px(w.max.x) - hi).abs() < 1e-3, "{lo} {hi}: {w:?}");
            assert!((px(-w.max.y) - lo).abs() < 1e-3 && (px(-w.min.y) - hi).abs() < 1e-3, "{lo} {hi}: {w:?}");
        }
    }

    #[test]
    fn window_fits_content_with_margin() {
        // Inhalt 20×10 Pixel in einem Bild von 100
        let img = image(100, |x, y| if (30..50).contains(&x) && (60..70).contains(&y) { [0.0, 0.0, 0.0, 1.0] } else { [0.0; 4] });
        assert_eq!(img.bounds(), Some([30, 60, 50, 70]));
        let v = IconView { margin: 0.1, ..Default::default() };
        let w = fit(&v, &Window::FULL, &img).unwrap();
        // 20 Pixel = 80 % der Breite → 25 Pixel breit = 0.5 in Clip-Koordinaten
        assert!((w.max.x - w.min.x - 0.5).abs() < 1e-5 && (w.max.y - w.min.y - 0.5).abs() < 1e-5, "{w:?}");
        assert!(((w.min.x + w.max.x) * 0.5 - (-0.2)).abs() < 1e-5);
        assert!((w.min.y - (1.0 - 2.0 * 0.7)).abs() < 1e-5, "steht am unteren Rand");
        let c = fit(&IconView { center: true, ..v }, &Window::FULL, &img).unwrap();
        assert!(((c.min.y + c.max.y) * 0.5 - (1.0 - 2.0 * 0.65)).abs() < 1e-5, "{c:?}");
        // Ausschnitt eines Ausschnitts
        let part = Window { min: Vec2::ZERO, max: Vec2::ONE };
        let p = fit(&v, &part, &img).unwrap();
        assert!((p.max.x - p.min.x - 0.25).abs() < 1e-5 && p.min.x > 0.0);
        assert!(fit(&v, &Window::FULL, &image(8, |_, _| [0.0; 4])).is_none());
    }

    #[test]
    fn crop_fills_the_image_with_the_window() {
        let w = Window { min: Vec2::new(-0.2, 0.1), max: Vec2::new(0.4, 0.7) };
        let m = w.crop() * perspective_reverse_z(1.0, 1.0, 0.1);
        let full = perspective_reverse_z(1.0, 1.0, 0.1);
        let p = Vec3::new(0.7, 0.9, -7.0);
        let (a, b) = (full.project_point3(p), m.project_point3(p));
        let want = (Vec2::new(a.x, a.y) - w.min) / (w.max - w.min) * 2.0 - 1.0;
        assert!((Vec2::new(b.x, b.y) - want).length() < 1e-5 && (a.z - b.z).abs() < 1e-7);
    }

    #[test]
    fn everything_including_the_shadow_is_in_view() {
        let points: Vec<Vec3> = (0..8).map(|i| Vec3::new([-3.0, 1.0][i & 1], [0.0, 4.0][i >> 1 & 1], [10.0, 18.0][i >> 2])).collect();
        for yaw in [0.0, 0.8, 2.5, 4.0] {
            let v = IconView { yaw, ..Default::default() };
            let f = Framing::new(&v, &points, 0.0);
            let vp = f.camera(&Window::FULL).view_proj();
            for &p in &points {
                for q in [p, p - f.sun * (p.y / f.sun.y)] {
                    let c = vp.project_point3(q);
                    assert!(c.x.abs() < 1.0 && c.y.abs() < 1.0 && c.z > 0.0 && c.z < 1.0, "{yaw}: {q} → {c}");
                }
            }
        }
        let (cam, [lo, hi]) = side_view(&points, 0.8);
        assert!(lo < 0.0 && hi > 4.0 && lo > -0.2);
        let c = cam.view_proj().project_point3(Vec3::new(0.0, lo, 14.0));
        assert!((c.y + 1.0).abs() < 1e-4, "{c}");
    }

    #[test]
    fn compose_shader_is_valid() {
        for msaa in [false, true] {
            let src = compose_shader(msaa);
            assert!(src.contains("size.y * 0.08"));
            let module = naga::front::wgsl::parse_str(&src).unwrap_or_else(|e| panic!("{}", e.emit_to_string(&src)));
            naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::default()).validate(&module).unwrap();
        }
    }
}
