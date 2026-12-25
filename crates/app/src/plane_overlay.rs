//! Färbt das ganze Terrain nach den Werten einer Data Plane ein: Masken der prozeduralen Platzierung und Info-Layer
//! (Terrain Brushes) sowie Farmlands (Field Toolkit). Gezeichnet wird im Terrain-Shader aus einem Farbindex je Texel
//! und 256 Farben. So kostet eine andere Farbe keinen neuen Upload und Malen nur das geänderte Rechteck.

use render::{wgpu, SceneRenderer};
use scene::{MapDocument, PlaneImage};

/// Farbe (sRGB) und Deckkraft.
pub type Rgba = [u8; 4];

/// Was eingefärbt wird: `num` Bits ab Bit `first` der Plane `file_id`.
#[derive(Clone, PartialEq)]
pub struct PlaneOverlay {
    pub file_id: u32,
    pub first: u32,
    pub num: u32,
    pub palette: [Rgba; 256],
}

impl PlaneOverlay {
    /// `color` je Wert, `None` = nicht einfärben. Werte über 255 teilen sich die Farben 1 bis 255.
    pub fn new(file_id: u32, first: u32, num: u32, color: impl Fn(u32) -> Option<Rgba>) -> Self {
        Self { file_id, first, num, palette: std::array::from_fn(|v| color(v as u32).unwrap_or_default()) }
    }

    fn index(&self, v: u32) -> u8 {
        let v = (v >> self.first) & terrain::grid::bit_mask(self.num);
        if v > 255 { ((v - 1) % 255 + 1) as u8 } else { v as u8 }
    }

    fn read(&self, img: &PlaneImage, [x0, y0, w, h]: [usize; 4]) -> Vec<u8> {
        let mut out = Vec::with_capacity(w * h);
        for y in y0..y0 + h {
            out.extend((x0..x0 + w).map(|x| self.index(img.get(x, y))));
        }
        out
    }
}

/// Farbe mit Deckkraft 0..1.
pub fn rgba(c: eframe::egui::Color32, alpha: f32) -> Rgba {
    [c.r(), c.g(), c.b(), (alpha.clamp(0.0, 1.0) * 255.0).round() as u8]
}

/// Zuletzt hochgeladene Einfärbung.
#[derive(Default)]
pub struct Uploaded(Option<PlaneOverlay>);

impl Uploaded {
    /// Gleicht die Grafikkarte mit `want` ab; `changed`: seit dem letzten Aufruf geänderte Rechtecke je Plane.
    /// `true`: Das Bild ändert sich.
    pub fn sync(
        &mut self, scene: &mut SceneRenderer, device: &wgpu::Device, queue: &wgpu::Queue, map: &MapDocument,
        want: Option<PlaneOverlay>, changed: &[(u32, [usize; 4])],
    ) -> bool {
        let want = want.and_then(|w| map.plane(w.file_id).map(|img| (w, img)));
        let Some((want, img)) = want else {
            self.0 = None;
            let shown = scene.terrain_overlay_size().is_some();
            if shown {
                scene.set_terrain_overlay(device, queue, None);
            }
            return shown;
        };
        let size = (img.width() as u32, img.height() as u32);
        let known = self.0.as_ref().filter(|_| scene.terrain_overlay_size() == Some(size));
        let same = known.is_some_and(|k| (k.file_id, k.first, k.num) == (want.file_id, want.first, want.num));
        let mut redraw = !same;
        if !known.is_some_and(|k| k.palette == want.palette) {
            scene.set_terrain_overlay_palette(queue, &want.palette);
            redraw = true;
        }
        if same {
            for &(_, rect) in changed.iter().filter(|(id, _)| *id == want.file_id) {
                scene.update_terrain_overlay(queue, rect.map(|v| v as u32), &want.read(img, rect));
                redraw = true;
            }
        } else {
            let data = want.read(img, [0, 0, img.width(), img.height()]);
            scene.set_terrain_overlay(device, queue, Some((size.0, size.1, &data)));
        }
        self.0 = Some(want);
        redraw
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_chosen_channels_are_coloured() {
        let img = PlaneImage::Gray(terrain::grid::Grid { width: 3, height: 2, data: vec![0, 0b0110, 0b0001, 0b1000, 0b0010, 0xff] });
        let o = PlaneOverlay::new(1, 1, 2, |v| (v > 0).then_some([v as u8, 0, 0, 255]));
        assert_eq!(o.read(&img, [0, 0, 3, 2]), [0, 3, 0, 0, 1, 3]);
        assert_eq!(o.read(&img, [1, 1, 2, 1]), [1, 3]);
        assert_eq!((o.palette[0], o.palette[3]), ([0; 4], [3, 0, 0, 255]));
    }

    #[test]
    fn large_values_never_look_empty() {
        let o = PlaneOverlay::new(1, 0, 16, |_| None);
        assert!((1..=65535).all(|v| o.index(v) != 0));
    }
}
