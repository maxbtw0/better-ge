//! Vorschaukugeln für Materialien (CPU, klein, zwischengespeichert): Farbe bzw. Diffuse-Vorschau, Detail-Textur,
//! Glätte und Metalligkeit. Nur zum Wiedererkennen in Listen, nicht das Bild des Viewports.

use std::collections::HashMap;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui;
use scene::math::parse_floats;
use scene::{MapDocument, Material};

use crate::textures::{TexState, TextureManager, DEFAULT_SPECULAR};

const SIZE: usize = 72;
/// Obergrenze des Zwischenspeichers (danach wird er geleert).
const MAX_CACHED: usize = 1500;

type Image = (u32, u32, Arc<Vec<u8>>);

/// Aussehen einer Kugel. Farben linear.
#[derive(Clone, Debug, Default)]
pub struct Look {
    pub color: [f32; 3],
    /// Diffuse Map (sRGB).
    pub diffuse: Option<Image>,
    /// Detail-Textur des vehicleShaders (sRGB).
    pub detail: Option<Image>,
    pub smoothness: f32,
    pub metal: f32,
    pub glass: bool,
}

impl Look {
    pub fn flat(color: [f32; 3], smoothness: f32) -> Look {
        Look { color, smoothness, ..Default::default() }
    }

    pub fn of(map: &MapDocument, m: &Material, textures: Option<&TextureManager>) -> Look {
        let image = |id: Option<u32>| {
            let f = map.file(id?)?;
            match textures?.get(&f.path, true)? {
                TexState::Loaded { info, .. } => info.thumbnail.clone(),
                _ => None,
            }
        };
        let param = |n: &str| m.custom_parameters.iter().find(|(k, _)| k == n).map(|(_, v)| parse_floats(v));
        let one = |n: &str| param(n).and_then(|v| v.first().copied());
        let custom = |n: &str| m.custom_maps.iter().find(|c| c.name == n);
        let detail = custom("detailDiffuse");
        let scale = param("colorScale").filter(|v| v.len() >= 3 && detail.is_some()).map(|v| [v[0], v[1], v[2]]);
        let diffuse = image(m.diffuse_file);
        let plain = m.diffuse_color.map_or([0.5, 0.5, 0.5], |c| [c[0], c[1], c[2]]);
        let base = if diffuse.is_some() || detail.is_some() { [1.0; 3] } else { plain };
        let spec = m.specular_color.unwrap_or(DEFAULT_SPECULAR);
        // ohne Auswertung der Gloss Map: die Vorlage verrät am ehesten, ob es blankes Metall ist
        let file = detail.and_then(|d| map.file(d.file_id)).map(|f| f.filename.to_lowercase()).unwrap_or_default();
        let metallic = file.contains("/metallic/");
        Look {
            color: scale.unwrap_or(base),
            diffuse,
            detail: image(detail.map(|d| d.file_id)),
            smoothness: if detail.is_some() {
                (0.5 * one("smoothnessScale").unwrap_or(1.0) + 0.5 * one("clearCoatIntensity").unwrap_or(0.0)).clamp(0.0, 1.0)
            } else if m.gloss_file.is_some() {
                0.35
            } else {
                spec[0]
            },
            metal: if detail.is_some() { one("metalnessScale").unwrap_or(1.0) * if metallic { 1.0 } else { 0.0 } } else if m.gloss_file.is_some() { 0.0 } else { spec[2] },
            glass: m.alpha_blending,
        }
    }

    fn key(&self) -> u64 {
        let mut h = std::collections::hash_map::DefaultHasher::new();
        for v in self.color.iter().chain([&self.smoothness, &self.metal]) {
            ((v * 512.0) as i32).hash(&mut h);
        }
        self.glass.hash(&mut h);
        for i in [&self.diffuse, &self.detail] {
            i.as_ref().map(|i| (i.0, i.1, Arc::as_ptr(&i.2) as usize)).hash(&mut h);
        }
        h.finish()
    }
}

fn to_linear(v: u8) -> f32 {
    (v as f32 / 255.0).powf(2.2)
}

fn sample(img: &Image, u: f32, v: f32) -> [f32; 3] {
    let (w, h) = (img.0 as usize, img.1 as usize);
    let x = ((u.rem_euclid(1.0) * w as f32) as usize).min(w - 1);
    let y = ((v.rem_euclid(1.0) * h as f32) as usize).min(h - 1);
    let i = (y * w + x) * 4;
    [0, 1, 2].map(|c| img.2.get(i + c).map_or(0.5, |&b| to_linear(b)))
}

/// RGBA8-Bild einer Kugel (nicht vormultipliziert).
pub fn render(look: &Look, size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size * size * 4];
    let r = size as f32 / 2.0;
    let light = {
        let l = [-0.45f32, 0.62, 0.64];
        let n = (l[0] * l[0] + l[1] * l[1] + l[2] * l[2]).sqrt();
        l.map(|v| v / n)
    };
    let smooth = look.smoothness.clamp(0.0, 1.0);
    for py in 0..size {
        for px in 0..size {
            let x = (px as f32 + 0.5 - r) / (r - 0.5);
            let y = -(py as f32 + 0.5 - r) / (r - 0.5);
            let d = (x * x + y * y).sqrt();
            let alpha = ((1.0 - d) * (r - 0.5) + 0.5).clamp(0.0, 1.0);
            if alpha <= 0.0 {
                continue;
            }
            let z = (1.0 - (d * d).min(1.0)).sqrt();
            let (u, v) = (x.atan2(z) / std::f32::consts::PI * 1.2, -y.asin_clamped() / std::f32::consts::PI * 1.2);
            let mut albedo = look.color;
            for (img, tile) in [(&look.diffuse, 1.0), (&look.detail, 1.6)] {
                if let Some(i) = img {
                    let s = sample(i, u * tile + 0.5, v * tile + 0.5);
                    albedo = [0, 1, 2].map(|c| albedo[c] * s[c]);
                }
            }
            let ndl = (x * light[0] + y * light[1] + z * light[2]).max(0.0);
            // Spiegelrichtung der Blickrichtung (0,0,1)
            let refl = [2.0 * z * x, 2.0 * z * y, 2.0 * z * z - 1.0];
            let rdl = (refl[0] * light[0] + refl[1] * light[1] + refl[2] * light[2]).max(0.0);
            let spec = rdl.powf(4.0 + 160.0 * smooth * smooth) * (0.08 + 0.9 * smooth);
            // schlichte Umgebung: heller Himmel, dunkler Boden
            let sky = {
                let t = ((refl[1] + 0.12 * (1.0 - smooth) + 0.08) / (0.16 + 0.8 * (1.0 - smooth))).clamp(0.0, 1.0);
                0.06 + 0.62 * t * t * (3.0 - 2.0 * t)
            };
            let fresnel = 0.04 + 0.5 * (1.0 - z).powi(4) * smooth;
            let i = (py * size + px) * 4;
            for c in 0..3 {
                let diffuse = albedo[c] * (1.0 - look.metal) * (0.22 + 0.95 * ndl);
                let f = fresnel * (1.0 - look.metal) + albedo[c] * look.metal;
                let v = diffuse + f * sky * (0.35 + 0.65 * smooth) + spec * (f.max(0.12));
                out[i + c] = (v.clamp(0.0, 1.0).powf(1.0 / 2.2) * 255.0).round() as u8;
            }
            let body = if look.glass { 0.45 + 0.5 * (spec.min(1.0)).max(1.0 - z) } else { 1.0 };
            out[i + 3] = (alpha * body * 255.0).round() as u8;
        }
    }
    out
}

trait AsinClamped {
    fn asin_clamped(self) -> f32;
}

impl AsinClamped for f32 {
    fn asin_clamped(self) -> f32 {
        self.clamp(-1.0, 1.0).asin()
    }
}

/// Zwischenspeicher der Kugeln und Vorlagen-Icons.
#[derive(Default)]
pub struct Previews {
    balls: HashMap<u64, egui::TextureHandle>,
    icons: HashMap<PathBuf, Option<egui::TextureHandle>>,
}

impl Previews {
    /// Textur-Id der Kugel (72 px).
    pub fn ball(&mut self, ctx: &egui::Context, look: &Look) -> egui::TextureId {
        if self.balls.len() > MAX_CACHED {
            self.balls.clear();
        }
        self.balls
            .entry(look.key())
            .or_insert_with(|| {
                let img = egui::ColorImage::from_rgba_unmultiplied([SIZE, SIZE], &render(look, SIZE));
                ctx.load_texture("material-ball", img, egui::TextureOptions::LINEAR)
            })
            .id()
    }

    /// Icon einer GIANTS-Vorlage (`None`: fehlt oder nicht lesbar).
    pub fn icon(&mut self, ctx: &egui::Context, path: &Path) -> Option<egui::TextureId> {
        self.icons
            .entry(path.to_path_buf())
            .or_insert_with(|| {
                let resolved = assets::resolve_texture_path(path)?;
                let data = assets::load_texture(&resolved, &assets::LoadOptions { max_size: 128 }).ok()?;
                let (w, h) = data.mip_size(0);
                let px = data.decode_level(0).ok()?;
                let img = egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], &px);
                Some(ctx.load_texture("material-icon", img, egui::TextureOptions::LINEAR))
            })
            .as_ref()
            .map(|t| t.id())
    }

    /// Kugel eines Materials zeichnen.
    pub fn show(&mut self, ui: &mut egui::Ui, map: &MapDocument, m: &Material, textures: Option<&TextureManager>, size: f32) -> egui::Response {
        let id = self.ball(ui.ctx(), &Look::of(map, m, textures));
        ui.add(egui::Image::new((id, egui::vec2(size, size))))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn balls_are_round_and_show_the_color() {
        let px = render(&Look::flat([0.6, 0.05, 0.05], 0.3), 32);
        let at = |x: usize, y: usize| &px[(y * 32 + x) * 4..][..4];
        assert_eq!(at(0, 0)[3], 0, "Ecken durchsichtig");
        assert_eq!(at(16, 16)[3], 255);
        let c = at(16, 16);
        assert!(c[0] > 2 * c[1], "rot: {c:?}");
        assert_ne!(Look::flat([0.6, 0.0, 0.0], 0.3).key(), Look::flat([0.5, 0.0, 0.0], 0.3).key());
    }
}
